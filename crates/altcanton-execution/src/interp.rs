use crate::builder::PartialTx;
use crate::host::{fresh_store, ComponentRegistry, Contract, Mode};
use crate::reader::{ContractReader, ReadError};
use crate::wire::{parse_ref, to_wit};
use altcanton_model::transaction::Transaction;
use altcanton_model::{CodeRef, ContractId, NonEmpty, PartyId};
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

pub fn party_list_export(ctx: &InterpCtx, code_ref: &CodeRef, which: PartyExport,
    contract_arg: &[u8], choice: &str, choice_arg: &[u8]) -> Result<Vec<PartyId>, ExErr> {
    let comp = component(ctx, &code_ref.module)?;
    let code = to_wit(code_ref);
    let mut store = fresh_store(ctx, Mode::Pure, vec![]);
    let b = Contract::instantiate(&mut store, comp, ctx.registry.linker()).map_err(trap)?;
    let raw = match which {
        PartyExport::Signatories => b.call_signatories(&mut store, &code, contract_arg),
        PartyExport::Observers => b.call_observers(&mut store, &code, contract_arg),
        PartyExport::Controllers => b.call_controllers(&mut store, &code, contract_arg, choice, choice_arg),
        PartyExport::ChoiceObservers => b.call_choice_observers(&mut store, &code, contract_arg, choice, choice_arg),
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
    contract_arg: &[u8], choice: &str, choice_arg: &[u8]) -> Result<NonEmpty<PartyId>, ExErr> {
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

pub fn precond(ctx: &InterpCtx, code_ref: &CodeRef, contract_arg: &[u8]) -> Result<(), ExErr> {
    let comp = component(ctx, &code_ref.module)?;
    let mut store = fresh_store(ctx, Mode::Pure, vec![]);
    let b = Contract::instantiate(&mut store, comp, ctx.registry.linker()).map_err(trap)?;
    match b.call_precond(&mut store, &to_wit(code_ref), contract_arg).map_err(trap)? {
        Ok(()) => Ok(()),
        Err(msg) => Err(ExErr::Reject(format!("Precondition on {code_ref} failed: {msg}"))),
    }
}

struct Resolved { target: ContractId, code_ref: CodeRef, arguments: serde_json::Value }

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

pub fn do_create(ctx: &InterpCtx, code_ref: &CodeRef, args: &[u8]) -> Result<ContractId, ExErr> {
    let value: serde_json::Value = serde_json::from_slice(args)
        .map_err(|e| ExErr::Trap(anyhow!("bad create args json: {e}")))?;
    precond(ctx, code_ref, args)?;
    let sigs = required_parties(ctx, code_ref, PartyExport::Signatories, args, "", &[])?;
    let obs = party_list_export(ctx, code_ref, PartyExport::Observers, args, "", &[])?;
    ctx.builder.borrow_mut().record_create(code_ref.clone(), value, sigs, obs)
        .map_err(|e| ExErr::Reject(format!("bad create args: {e:?}")))
}

pub fn do_fetch(ctx: &InterpCtx, cid: &str, actors: Vec<PartyId>) -> Result<Vec<u8>, ExErr> {
    let r = resolve(ctx, cid)?;
    let bytes = serde_json::to_vec(&r.arguments).map_err(|e| ExErr::Trap(anyhow!("{e}")))?;
    let actors = NonEmpty::new(actors)
        .map_err(|_| ExErr::Reject(format!("Fetch on {cid} has no actors")))?;
    ctx.builder.borrow_mut().record_fetch(r.target, actors);
    Ok(bytes)
}

pub fn run_exercise(ctx: &InterpCtx, cid: &str, choice: &str, arg: serde_json::Value) -> Result<Vec<u8>, ExErr> {
    let d = ctx.depth.get();
    if d >= MAX_DEPTH { return Err(ExErr::Trap(anyhow!("max exercise depth {MAX_DEPTH} exceeded"))); }
    ctx.depth.set(d + 1);
    let out = (|| {
        let r = resolve(ctx, cid)?;
        let code_ref = r.code_ref.clone();
        let arg_bytes = serde_json::to_vec(&arg).map_err(|e| ExErr::Trap(anyhow!("{e}")))?;
        let contract_bytes = serde_json::to_vec(&r.arguments).map_err(|e| ExErr::Trap(anyhow!("{e}")))?;
        let consuming = consuming_of(ctx, &code_ref, choice)?;
        let actors = required_parties(ctx, &code_ref, PartyExport::Controllers, &contract_bytes, choice, &arg_bytes)?;
        let cobs = party_list_export(ctx, &code_ref, PartyExport::ChoiceObservers, &contract_bytes, choice, &arg_bytes)?;
        // Re-entrancy discipline: push a per-body frame, run the guest with NO builder borrow held
        // (the guest may re-enter create/fetch/exercise, each of which borrows the builder), then
        // pop the frame and record this exercise once the body has fully returned.
        ctx.builder.borrow_mut().push_frame();
        let body = run_choice_body(ctx, &code_ref, &contract_bytes, choice, &arg_bytes, actors.to_vec());
        let consequences = ctx.builder.borrow_mut().pop_frame();
        let result_bytes = body?;
        ctx.builder.borrow_mut().record_exercise(r.target, choice.to_string(), actors, cobs, arg, consuming, consequences);
        Ok(result_bytes)
    })();
    ctx.depth.set(d);
    out
}

fn run_choice_body(ctx: &InterpCtx, code_ref: &CodeRef, contract_arg: &[u8],
    choice: &str, choice_arg: &[u8], actors: Vec<PartyId>) -> Result<Vec<u8>, ExErr> {
    let comp = component(ctx, &code_ref.module)?;
    let mut store = fresh_store(ctx, Mode::Update, actors);
    let b = Contract::instantiate(&mut store, comp, ctx.registry.linker()).map_err(trap)?;
    match b.call_exercise_choice(&mut store, &to_wit(code_ref), contract_arg, choice, choice_arg).map_err(trap)? {
        Ok(bytes) => Ok(bytes),
        Err(msg) => Err(ExErr::Reject(format!("Exercise on {code_ref} failed: {msg}"))),
    }
}

struct EmptyReader;
impl ContractReader for EmptyReader {
    fn resolve(&self, _: &ContractId) -> Result<crate::reader::ResolvedContract, ReadError> { Err(ReadError::NotFound) }
}

pub enum Command {
    Create { code_ref: CodeRef, args: serde_json::Value },
    Exercise { target: String, choice: String, arg: serde_json::Value },
    Fetch { target: String, actors: Vec<PartyId> },
}

/// Typed constructors, so a submitter names a Rust type instead of writing a code ref beside an
/// untyped `serde_json::Value`.
///
/// Writing the pair by hand is the same hazard the guests carried before `guest!`: a typo in either
/// half compiles, and the host then rejects a command that names code nobody wrote. These derive
/// both halves from the type. The variants stay public, so a caller that needs the untyped form
/// still has it.
///
/// The type comes from the package's library crate, which is the crate a guest and a client share.
/// See `docs/contract-language.md`, "Importing another package". This closes §14 item 5 of the
/// dispatch-codegen spec.
impl Command {
    /// A create command for `tpl`, whose code ref comes from the template type itself.
    ///
    /// Fails when the author's type does not serialize to JSON. `run_commands` already reports that
    /// as `ExErr::Trap` for the untyped form, so this returns the error rather than aborting the
    /// process: a typed constructor a submitter is told to prefer should not be less robust than
    /// the pair it replaces.
    ///
    /// **Fewer values fail than you would expect.** Measured against `serde_json` 1: an out-of-range
    /// `i128` errors, but a non-finite `f64` silently becomes `null` and an integer map key silently
    /// becomes a string. No check here would help, because `Command::Create` built by hand carries
    /// the same `null`; the rule belongs with the payload rules in `altcanton-model`. Issue #36.
    pub fn create<T: altcanton_contract::Template>(tpl: &T) -> Result<Self, serde_json::Error> {
        Ok(Command::Create {
            code_ref: CodeRef::new(T::MODULE, T::NAME),
            args: serde_json::to_value(tpl)?,
        })
    }

    /// An exercise command for `arg` on `target`, whose choice name comes from the choice type.
    ///
    /// The choice's template never appears. The host resolves the target's own code ref and routes
    /// by that, which is why a client can exercise a choice on a contract of any package.
    pub fn exercise<C: altcanton_contract::Choice>(
        target: &str, arg: &C,
    ) -> Result<Self, serde_json::Error> {
        Ok(Command::Exercise {
            target: target.to_string(),
            choice: <C as altcanton_contract::Choice>::NAME.to_string(),
            arg: serde_json::to_value(arg)?,
        })
    }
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
    fn finish(ctx: InterpCtx, builder: Rc<RefCell<PartialTx>>) -> Result<Transaction, ExErr> {
        drop(ctx);
        Rc::try_unwrap(builder).map_err(|_| ExErr::Trap(anyhow!("builder still shared")))
            .map(|c| c.into_inner().finish())
    }

    pub fn run_commands(&self, submitters: Vec<PartyId>, seed: altcanton_model::Seed, commands: &[Command]) -> Result<Transaction, ExErr> {
        let (ctx, builder) = self.start(submitters, seed);
        for cmd in commands {
            match cmd {
                Command::Create { code_ref, args } => {
                    let bytes = serde_json::to_vec(args).map_err(|e| ExErr::Trap(anyhow!("{e}")))?;
                    do_create(&ctx, code_ref, &bytes)?;
                }
                Command::Exercise { target, choice, arg } => {
                    run_exercise(&ctx, target, choice, arg.clone())?;
                }
                Command::Fetch { target, actors } => {
                    do_fetch(&ctx, target, actors.clone())?;
                }
            }
        }
        Self::finish(ctx, builder)
    }

    pub fn run_create_command(&self, submitters: Vec<PartyId>, seed: altcanton_model::Seed, code_ref: &CodeRef, args: serde_json::Value) -> Result<Transaction, ExErr> {
        self.run_commands(submitters, seed, &[Command::Create { code_ref: code_ref.clone(), args }])
    }
    pub fn run_exercise_command(&self, submitters: Vec<PartyId>, seed: altcanton_model::Seed, target: &str, choice: &str, arg: serde_json::Value) -> Result<Transaction, ExErr> {
        self.run_commands(submitters, seed, &[Command::Exercise { target: target.to_string(), choice: choice.to_string(), arg }])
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
        use altcanton_model::transaction::Action;
        let cmds: Vec<Command> = tx.roots.iter().map(|a| match a {
            Action::Create(c) => Command::Create { code_ref: c.code_ref.clone(), args: c.arguments.clone() },
            Action::Exercise(ex) => Command::Exercise { target: ex.target.0.clone(), choice: ex.choice.clone(), arg: ex.argument.clone() },
            Action::Fetch(f) => Command::Fetch { target: f.target.0.clone(), actors: f.actors.to_vec() },
        }).collect();
        self.run_commands(tx.submitters.clone(), tx.seed, &cmds)
    }
}
