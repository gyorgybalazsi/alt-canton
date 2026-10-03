use crate::builder::PartialTx;
use crate::host::{fresh_store, ComponentRegistry, Contract, Mode};
use crate::reader::{ContractReader, InMemoryContracts, Layered, ReadError};
use crate::wire::{check_agreement, parse_ref, payload_to_wit, to_wit, Claim};
use altcanton_model::transaction::{Action, Transaction};
use altcanton_model::fieldmap::FieldMap;
use altcanton_model::{CodeRef, ContractId, NonEmpty, PartyId};
use altcanton_validation::view::InputContract;
use anyhow::anyhow;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub const MAX_DEPTH: u32 = 100;

#[derive(Debug)]
pub enum ExErr { Reject(String), Trap(anyhow::Error), NotFound(String), MissingModule(String) }

// wasmtime 45 made `wasmtime::Error` a distinct type from `anyhow::Error` (no longer a type
// alias), so bindgen-generated call results (`wasmtime::Result<T>`) need an explicit conversion
// before they fit into `ExErr::Trap(anyhow::Error)`. The "anyhow" feature (on by default) provides
// `From<wasmtime::Error> for anyhow::Error`.
fn trap(e: wasmtime::Error) -> ExErr { ExErr::Trap(e.into()) }

fn component<'a>(ctx: &'a InterpCtx, module: &str) -> Result<&'a wasmtime::component::Component, ExErr> {
    ctx.registry.get(module).map_err(|_| ExErr::MissingModule(module.to_string()))
}

#[derive(Clone)]
pub struct InterpCtx {
    pub registry: Rc<ComponentRegistry>,
    pub reader: Rc<dyn ContractReader>,
    pub builder: Rc<RefCell<PartialTx>>,
    pub depth: Rc<Cell<u32>>,
}

#[derive(Clone, Copy, Debug)]
pub enum PartyExport { Signatories, Observers, Controllers, ChoiceObservers }

/// A host payload for an export call. Fallible only on a host bug: a nested list has
/// no WIT shape, so `ExErr::Trap` is right and `Reject` would blame the author.
fn out(code_ref: &CodeRef, choice: Option<&str>, fm: &FieldMap)
    -> Result<crate::host::ledger::Payload, ExErr>
{
    payload_to_wit(code_ref, choice, fm).map_err(|e| ExErr::Trap(anyhow!(e)))
}

pub fn party_list_export(ctx: &InterpCtx, code_ref: &CodeRef, which: PartyExport,
    contract_arg: &FieldMap, choice: &str, choice_arg: &FieldMap) -> Result<Vec<PartyId>, ExErr> {
    let comp = component(ctx, &code_ref.module)?;
    let code = to_wit(code_ref);
    let ca = out(code_ref, None, contract_arg)?;
    let mut store = fresh_store(ctx, Mode::Pure, vec![]);
    let b = Contract::instantiate(&mut store, comp, ctx.registry.linker()).map_err(trap)?;
    // The choice payload is built only for the two exports that take one. `do_create`
    // calls the other two with no choice at all, and building a payload claiming
    // `choice: Some("")` for them would put a value on the wire that means nothing.
    let raw = match which {
        PartyExport::Signatories => b.call_signatories(&mut store, &code, &ca),
        PartyExport::Observers => b.call_observers(&mut store, &code, &ca),
        PartyExport::Controllers => {
            let a = out(code_ref, Some(choice), choice_arg)?;
            b.call_controllers(&mut store, &code, &ca, choice, &a)
        }
        PartyExport::ChoiceObservers => {
            let a = out(code_ref, Some(choice), choice_arg)?;
            b.call_choice_observers(&mut store, &code, &ca, choice, &a)
        }
    }.map_err(trap)?;
    // A guest that cannot answer names its own fault. That is a deterministic
    // contract logic error, like a failed precondition, so it rejects rather
    // than trapping.
    //
    // Only `Controllers` and `Signatories` reach this on a real guest, and
    // `Signatories` only through a hand-written table (`probes#Refuses`). The
    // other two are structurally unreachable, because each is preceded by an
    // export that shares its dispatch key and its bytes: `Observers` follows
    // `precond` and `Signatories` in `do_create`, and `ChoiceObservers` follows
    // `Controllers` on the identical triple in `run_exercise`. A derived table
    // answers all of them or none, so the earlier call fails first. Do not read
    // the absence of a test for those two wordings as an oversight.
    let raw = raw.map_err(|msg| ExErr::Reject(format!("{which:?} on {code_ref} failed: {msg}")))?;
    Ok(raw.into_iter().map(PartyId).collect())
}

/// `party_list_export` for a set that must not be empty. Signatories and
/// controllers are required authorizers; observers and choice observers are
/// not, so they keep using `party_list_export` directly.
///
/// An empty answer is a contract logic error: deterministic, reproducible, and
/// the author's to fix. So it rejects, like a failed precondition, rather than
/// trapping the guest.
pub fn required_parties(ctx: &InterpCtx, code_ref: &CodeRef, which: PartyExport,
    contract_arg: &FieldMap, choice: &str, choice_arg: &FieldMap) -> Result<NonEmpty<PartyId>, ExErr> {
    let parties = party_list_export(ctx, code_ref, which, contract_arg, choice, choice_arg)?;
    NonEmpty::new(parties).map_err(|_| {
        ExErr::Reject(format!("{which:?} on {code_ref} returned no parties"))
    })
}

pub fn consuming_of(ctx: &InterpCtx, code_ref: &CodeRef, choice: &str) -> Result<bool, ExErr> {
    let comp = component(ctx, &code_ref.module)?;
    let mut store = fresh_store(ctx, Mode::Pure, vec![]);
    let b = Contract::instantiate(&mut store, comp, ctx.registry.linker()).map_err(trap)?;
    b.call_consuming(&mut store, &to_wit(code_ref), choice)
        .map_err(trap)?
        .map_err(|msg| ExErr::Reject(format!("Consuming on {code_ref} failed: {msg}")))
}

pub fn precond(ctx: &InterpCtx, code_ref: &CodeRef, contract_arg: &FieldMap) -> Result<(), ExErr> {
    let comp = component(ctx, &code_ref.module)?;
    let ca = out(code_ref, None, contract_arg)?;
    let mut store = fresh_store(ctx, Mode::Pure, vec![]);
    let b = Contract::instantiate(&mut store, comp, ctx.registry.linker()).map_err(trap)?;
    match b.call_precond(&mut store, &to_wit(code_ref), &ca).map_err(trap)? {
        Ok(()) => Ok(()),
        Err(msg) => Err(ExErr::Reject(format!("Precondition on {code_ref} failed: {msg}"))),
    }
}

struct Resolved { target: ContractId, code_ref: CodeRef, arguments: FieldMap }

fn resolve(ctx: &InterpCtx, cid: &str) -> Result<Resolved, ExErr> {
    let target = parse_ref(cid);
    // First try the in-tx table (a contract created earlier in this transaction),
    // then fall back to the committed store via the reader.
    let in_tx = {
        let b = ctx.builder.borrow();
        b.local(&target).map(|lc| Resolved { target: target.clone(), code_ref: lc.code_ref.clone(), arguments: lc.arguments.clone() })
    };
    if let Some(r) = in_tx {
        return Ok(r);
    }
    match ctx.reader.resolve(&target) {
        Ok(rc) => Ok(Resolved { target, code_ref: rc.code_ref, arguments: rc.arguments }),
        Err(ReadError::NotFound) => Err(ExErr::NotFound(format!("contract {cid} not found"))),
        Err(ReadError::Backend(e)) => Err(ExErr::Trap(anyhow!("reader backend: {e}"))),
    }
}

pub fn do_create(ctx: &InterpCtx, code_ref: &CodeRef, args: FieldMap) -> Result<ContractId, ExErr> {
    let empty = FieldMap::default();
    precond(ctx, code_ref, &args)?;
    let sigs = required_parties(ctx, code_ref, PartyExport::Signatories, &args, "", &empty)?;
    let obs = party_list_export(ctx, code_ref, PartyExport::Observers, &args, "", &empty)?;
    Ok(ctx.builder.borrow_mut().record_create(code_ref.clone(), args, sigs, obs))
}

/// The fetched contract's own code ref travels with its arguments, because the guest
/// now receives a payload that names the template it is decoding.
pub fn do_fetch(ctx: &InterpCtx, cid: &str, actors: Vec<PartyId>) -> Result<(CodeRef, FieldMap), ExErr> {
    let r = resolve(ctx, cid)?;
    let actors = NonEmpty::new(actors)
        .map_err(|_| ExErr::Reject(format!("Fetch on {cid} has no actors")))?;
    ctx.builder.borrow_mut().record_fetch(r.target, actors);
    Ok((r.code_ref, r.arguments))
}

/// `claim` is what the caller said the target is. A client command carries the
/// choice's template, from `exercise_args`; a guest's nested exercise carries a
/// payload naming both the template and the choice. The host resolves the target
/// independently, so the comparison has two real sources. That is what closes #40.
pub fn run_exercise(ctx: &InterpCtx, cid: &str, claim: &Claim, choice: &str, arg: FieldMap)
    -> Result<FieldMap, ExErr>
{
    let d = ctx.depth.get();
    if d >= MAX_DEPTH { return Err(ExErr::Trap(anyhow!("max exercise depth {MAX_DEPTH} exceeded"))); }
    ctx.depth.set(d + 1);
    let out = (|| {
        let r = resolve(ctx, cid)?;
        let code_ref = r.code_ref.clone();
        // Before any wasm call, so a wrong-target command never reaches contract code.
        check_agreement(&code_ref, claim.code_ref.as_ref(), choice, claim.choice.as_deref())
            .map_err(ExErr::Reject)?;
        let contract_args = r.arguments.clone();
        let consuming = consuming_of(ctx, &code_ref, choice)?;
        let actors = required_parties(ctx, &code_ref, PartyExport::Controllers, &contract_args, choice, &arg)?;
        let cobs = party_list_export(ctx, &code_ref, PartyExport::ChoiceObservers, &contract_args, choice, &arg)?;
        // Re-entrancy discipline: push a per-body frame, run the guest with NO builder borrow held
        // (the guest may re-enter create/fetch/exercise, each of which borrows the builder), then
        // pop the frame and record this exercise once the body has fully returned.
        ctx.builder.borrow_mut().push_frame();
        let body = run_choice_body(ctx, &code_ref, &contract_args, choice, &arg, actors.to_vec());
        let (consequences, derived_at) = ctx.builder.borrow_mut().pop_frame();
        let result = body?;
        ctx.builder.borrow_mut().record_exercise(r.target, choice.to_string(), actors, cobs, arg, consuming, consequences, derived_at);
        Ok(result)
    })();
    ctx.depth.set(d);
    out
}

fn run_choice_body(ctx: &InterpCtx, code_ref: &CodeRef, contract_arg: &FieldMap,
    choice: &str, choice_arg: &FieldMap, actors: Vec<PartyId>) -> Result<FieldMap, ExErr> {
    let comp = component(ctx, &code_ref.module)?;
    let ca = out(code_ref, None, contract_arg)?;
    let a = out(code_ref, Some(choice), choice_arg)?;
    let mut store = fresh_store(ctx, Mode::Update, actors);
    let b = Contract::instantiate(&mut store, comp, ctx.registry.linker()).map_err(trap)?;
    match b.call_exercise_choice(&mut store, &to_wit(code_ref), &ca, choice, &a).map_err(trap)? {
        // A result comes from the same untrusted guest a payload does, so its leaf
        // names get the same four checks. The reserved-name rule reaches a result that
        // never becomes a node property, which the uniform rule accepts on purpose.
        Ok(leaves) => crate::wire::fieldmap_from_leaves(leaves)
            .map_err(|e| ExErr::Reject(format!("Exercise on {code_ref} returned a bad result: {e}"))),
        Err(msg) => Err(ExErr::Reject(format!("Exercise on {code_ref} failed: {msg}"))),
    }
}

/// One command against an open root frame. `run_commands` loops it; `run_core`
/// calls it once. Sharing it is what gives a view core the same leaf-name rules
/// a submitted command gets — and on the wire a core's arguments come from a
/// submitter this participant does not trust.
fn run_one(ctx: &InterpCtx, cmd: &Command) -> Result<(), ExErr> {
    // A command's arguments never become leaves, so they miss the leaf path's
    // rules entirely. Without this a client submitting a field named `offset`
    // or `_lock` builds a transaction that only fails at commit, which is the
    // store error those rules exist to prevent.
    match cmd {
        Command::Create { args, .. } | Command::Exercise { arg: args, .. } => {
            crate::wire::check_field_map(args).map_err(ExErr::Reject)?;
        }
        Command::Fetch { .. } => {}
    }
    match cmd {
        Command::Create { code_ref, args } => { do_create(ctx, code_ref, args.clone())?; }
        Command::Exercise { target, code_ref, choice, arg } => {
            let claim = Claim { code_ref: code_ref.clone(), choice: None };
            run_exercise(ctx, target, &claim, choice, arg.clone())?;
        }
        Command::Fetch { target, actors } => { do_fetch(ctx, target, actors.clone())?; }
    }
    Ok(())
}

struct EmptyReader;
impl ContractReader for EmptyReader {
    fn resolve(&self, _: &ContractId) -> Result<crate::reader::ResolvedContract, ReadError> { Err(ReadError::NotFound) }
}

#[derive(Debug)]
pub enum Command {
    Create { code_ref: CodeRef, args: FieldMap },
    /// `code_ref` names the choice's **template**, which `exercise_args` supplies. It
    /// is optional because `reinterpret` rebuilds commands from a recorded tree, and
    /// an `Exercise` action does not record one. `None` asserts nothing.
    Exercise { target: String, code_ref: Option<CodeRef>, choice: String, arg: FieldMap },
    Fetch { target: String, actors: Vec<PartyId> },
}

pub struct Interpreter { registry: Rc<ComponentRegistry>, reader: Rc<dyn ContractReader> }

impl Interpreter {
    pub fn new(components: Vec<(String, std::path::PathBuf)>) -> anyhow::Result<Self> {
        Ok(Self { registry: Rc::new(ComponentRegistry::new(components)?), reader: Rc::new(EmptyReader) })
    }
    pub fn with_reader(mut self, reader: Rc<dyn ContractReader>) -> Self { self.reader = reader; self }

    fn start(&self, submitters: Vec<PartyId>, seed: altcanton_model::Seed) -> (InterpCtx, Rc<RefCell<PartialTx>>) {
        let builder = Rc::new(RefCell::new(PartialTx::new(submitters, seed)));
        builder.borrow_mut().push_frame(); // root frame
        let ctx = InterpCtx { registry: self.registry.clone(), reader: self.reader.clone(),
            builder: builder.clone(), depth: Rc::new(Cell::new(0)) };
        (ctx, builder)
    }
    fn unwrap_builder(ctx: InterpCtx, builder: Rc<RefCell<PartialTx>>) -> Result<PartialTx, ExErr> {
        drop(ctx);
        Rc::try_unwrap(builder).map_err(|_| ExErr::Trap(anyhow!("builder still shared")))
            .map(|c| c.into_inner())
    }
    fn finish(ctx: InterpCtx, builder: Rc<RefCell<PartialTx>>) -> Result<Transaction, ExErr> {
        Self::unwrap_builder(ctx, builder).map(|b| b.finish())
    }

    pub fn run_commands(&self, submitters: Vec<PartyId>, seed: altcanton_model::Seed, commands: &[Command]) -> Result<Transaction, ExErr> {
        let (ctx, builder) = self.start(submitters, seed);
        for cmd in commands {
            run_one(&ctx, cmd)?;
        }
        Self::finish(ctx, builder)
    }

    pub fn run_create_command(&self, submitters: Vec<PartyId>, seed: altcanton_model::Seed, code_ref: &CodeRef, args: FieldMap) -> Result<Transaction, ExErr> {
        self.run_commands(submitters, seed, &[Command::Create { code_ref: code_ref.clone(), args }])
    }
    /// Names no template, so the target's own code ref stands. A caller that knows
    /// the choice's template builds a `Command::Exercise` and gets the check.
    pub fn run_exercise_command(&self, submitters: Vec<PartyId>, seed: altcanton_model::Seed, target: &str, choice: &str, arg: FieldMap) -> Result<Transaction, ExErr> {
        self.run_commands(submitters, seed, &[Command::Exercise { target: target.to_string(), code_ref: None, choice: choice.to_string(), arg }])
    }

    /// The consuming flag `choice` on `code_ref` reports, outside any transaction. The ledger
    /// explorer checks its choice catalog against the components with it: a component that does
    /// not define the choice answers `Reject`.
    pub fn consuming(&self, code_ref: &CodeRef, choice: &str) -> Result<bool, ExErr> {
        let (ctx, _builder) = self.start(Vec::new(), altcanton_model::Seed([0; 32]));
        consuming_of(&ctx, code_ref, choice)
    }

    /// The parties who control `choice` on a contract of `code_ref` with `contract_arg`, given
    /// `choice_arg`, outside any transaction. A payload missing a field the guest decodes answers
    /// `Reject`, so the explorer also checks a catalog's field names with it.
    pub fn controllers(&self, code_ref: &CodeRef, contract_arg: &FieldMap, choice: &str,
        choice_arg: &FieldMap) -> Result<Vec<PartyId>, ExErr>
    {
        let (ctx, _builder) = self.start(Vec::new(), altcanton_model::Seed([0; 32]));
        party_list_export(&ctx, code_ref, PartyExport::Controllers, contract_arg, choice, choice_arg)
    }

    /// Re-runs `tx`'s root actions from their **command inputs only** — `code_ref`/`args` for
    /// `Create`, `target`/`choice`/`argument` for `Exercise`, `target`/`actors` for `Fetch` —
    /// through `run_commands`. The recorded consequences, party sets (signatories/observers/
    /// controllers/choice-observers), ids, and consuming flag are **re-derived** by re-running the
    /// contract code; none of them are reused from `tx`.
    ///
    /// `tx.submitters` and `tx.seed` are **trusted inputs copied through, not re-validated**:
    /// submitter authorization is Layer 1's concern, not this function's; a self-consistent change
    /// to `seed` just produces a legitimately different (re-derived) transaction, and `seed` is
    /// otherwise bound into the result via the content-addressed ids it feeds.
    pub fn reinterpret(&self, tx: &Transaction) -> Result<Transaction, ExErr> {
        let cmds: Vec<Command> = tx.roots.iter().map(|a| match a {
            Action::Create(c) => Command::Create { code_ref: c.code_ref.clone(), args: c.arguments.clone() },
            // No code ref: an `Exercise` action does not record the target's template,
            // so replay has no independent source to claim one from. The original
            // command already passed that check when it ran.
            Action::Exercise(ex) => Command::Exercise { target: ex.target.0.clone(), code_ref: None, choice: ex.choice.clone(), arg: ex.argument.clone() },
            Action::Fetch(f) => Command::Fetch { target: f.target.0.clone(), actors: f.actors.to_vec() },
        }).collect();
        self.run_commands(tx.submitters.clone(), tx.seed, &cmds)
    }

    /// Runs one view core: its topmost action as a command, under the node seed
    /// the view carries for that action, against the contracts the view carries.
    ///
    /// `reinterpret` cannot serve this. It runs a transaction's roots, and it
    /// derives every node seed from the transaction seed. A view carries no
    /// transaction seed (§6.3), and its topmost action sits at a position under
    /// a parent the recipient may not hold, so that action's seed arrives as a
    /// given. Everything below it derives from that seed exactly as it did when
    /// the submitter built the transaction.
    ///
    /// `inputs` stand in front of the interpreter's own reader, and they are the
    /// whole subtree's inputs rather than one core's: running a core runs every
    /// subview below it.
    pub fn run_core(&self, node_seed: altcanton_model::Seed, command: &Command,
        inputs: &[InputContract]) -> Result<Action, ExErr>
    {
        let builder = Rc::new(RefCell::new(PartialTx::for_core(node_seed)));
        builder.borrow_mut().push_frame();
        let reader: Rc<dyn ContractReader> = Rc::new(Layered {
            front: Rc::new(InMemoryContracts::from_inputs(inputs)),
            back: self.reader.clone(),
        });
        let ctx = InterpCtx { registry: self.registry.clone(), reader,
            builder: builder.clone(), depth: Rc::new(Cell::new(0)) };
        run_one(&ctx, command)?;
        let mut actions = Self::unwrap_builder(ctx, builder)?.finish_actions();
        match actions.len() {
            1 => Ok(actions.pop().expect("length checked")),
            n => Err(ExErr::Trap(anyhow!("a core run produced {n} root actions"))),
        }
    }
}
