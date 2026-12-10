//! A ledger for an author's unit tests (the contract boilerplate design, B8), behind the
//! `testing` feature.
//!
//! [`MockLedger`] runs a contract's Rust code natively, without building Wasm. A test submits a
//! command as some parties, and the mock runs the choice bodies it reaches, nested exercises
//! included, because the typed calls on `dyn Ledger` hand it the template and choice types. At
//! each create, exercise, fetch and archive it applies the rule the interpreter applies:
//!
//! - a create needs a non-empty signatory set, every signatory among the authorizers, and the
//!   precondition to hold;
//! - an exercise needs a contract of the choice's template, a non-empty controller set
//!   and every controller among the authorizers. A consuming choice archives the contract before
//!   its body runs;
//! - a fetch needs a contract with an authorizer among its stakeholders, and then a
//!   contract of the named template, in the interpreter's order;
//! - an archive is the implicit choice controlled by the signatories.
//!
//! The authorizers are Canton's one level: a command's submitters at the root, and inside a
//! choice body the target's signatories and the choice's controllers, nothing inherited from above.
//! A command that fails leaves the mock as it was, as a rejected transaction leaves the ledger.
//!
//! **Which failures a body can catch follows the interpreter** (`altcanton-execution`'s `host.rs`).
//! A failed create, an authorization failure anywhere (a controller, a fetch with no
//! stakeholder, an archive), and nesting past the interpreter's depth of 100 reject the whole
//! command even when a body catches the `Err` and carries on. So does a recorded use of an archived
//! contract, whether this command or an earlier one archived it, which Layer 1's consistency check
//! rejects: the interpreter resolves an archived contract like any other. Any other failed
//! `fetch` or `exercise` reaches the body as an `Err` it may handle, and a nested exercise that
//! fails leaves nothing behind: its consumption, its consequences and any reuse inside it are
//! undone, as the interpreter discards the failed sub-tree.
//!
//! A failed command or sub-tree also takes back the lines its bodies logged, where the
//! interpreter's log events, once emitted, stay emitted.
//!
//! **The mock is a convenience, not the authority.** It checks no package vetting, no privacy and
//! no resource limits beyond the exercise depth of 100. The execution crate's fixture tests run the same contracts through the real
//! interpreter, and `mock_parity.rs` there runs one scenario both ways and compares the outcome.

use crate::prelude::*;
use crate::{Choice, Ledger, Payload, PayloadRecord, Template, Value};
use crate::interface::{Iface, Implements, Interface, InterfaceChoice};
use core::cell::RefCell;

type ViewFn = fn(BTreeMap<String, Value>) -> Update<Value>;
type CallFn = fn(&dyn Ledger, BTreeMap<String, Value>, &str, Value) -> Update<Value>;

/// An instance a test registered with [`MockLedger::with_instance`]: a template, an interface, and
/// the template's view and methods for it.
#[derive(Clone)]
struct Instance {
    template: (&'static str, &'static str),
    iface: (&'static str, &'static str),
    view: ViewFn,
    call: CallFn,
    methods: &'static [(&'static str, bool)],
}

/// The mock's interface handles (#264): what an `Iface` names, as the host's table does. A
/// thread-local, because `this.view()` in a controllers function has no ledger to ask.
struct Handle {
    fields: BTreeMap<String, Value>,
    instance: Instance,
    /// Every instance the test registered for the contract's template, which a cast between
    /// interfaces (`to_required`, `from_requiring`) chooses from.
    siblings: Vec<Instance>,
}

std::thread_local! {
    static HANDLES: RefCell<Vec<Handle>> = const { RefCell::new(Vec::new()) };
}

fn new_handle(fields: BTreeMap<String, Value>, instance: Instance, siblings: Vec<Instance>) -> u32 {
    HANDLES.with(|h| {
        let mut h = h.borrow_mut();
        h.push(Handle { fields, instance, siblings });
        (h.len() - 1) as u32
    })
}

/// The view of the contract handle `h` names, when the mock issued it.
pub(crate) fn handle_view(h: u32) -> Option<Update<Value>> {
    let (fields, view) = HANDLES.with(|t| t.borrow().get(h as usize).map(|e| (e.fields.clone(), e.instance.view)))?;
    Some(view(fields))
}

/// Handle `h`'s contract as interface `module:name`, when the mock issued `h`: a new handle when
/// the test registered the template's instance of it, else `None`, as the host's `cast-interface`.
pub(crate) fn handle_cast(h: u32, module: &str, name: &str) -> Option<Update<Option<u32>>> {
    let (fields, siblings) = HANDLES.with(|t| t.borrow().get(h as usize).map(|e| (e.fields.clone(), e.siblings.clone())))?;
    let Some(inst) = siblings.iter().find(|i| i.iface == (module, name)).cloned() else { return Some(Ok(None)) };
    Some(Ok(Some(new_handle(fields, inst, siblings))))
}

/// Calls `method` through handle `h`, when the mock issued it. `l` is the calling body's ledger;
/// `None` is a party-set function, where an update method is refused as the host refuses it.
pub(crate) fn handle_call(l: Option<&MockLedger>, h: u32, method: &str, arg: Value) -> Option<Update<Value>> {
    let (fields, inst) = HANDLES.with(|t| t.borrow().get(h as usize).map(|e| (e.fields.clone(), e.instance.clone())))?;
    let update = inst.methods.iter().find(|(n, _)| *n == method).map(|(_, u)| *u);
    Some(match (update, l) {
        (None, _) => Err(format!("interface {}:{} has no method {method}", inst.iface.0, inst.iface.1)),
        (Some(true), None) => Err(format!("{method} is an update method, which a party-set function cannot call")),
        (Some(true), Some(l)) => (inst.call)(l, fields, method, arg),
        (Some(false), _) => (inst.call)(&NoLedger, fields, method, arg),
    })
}

/// The ledger a pure method gets: none. `#[interface]` never hands it to a pure method.
struct NoLedger;
impl Ledger for NoLedger {
    fn create_payload(&self, _: &Payload) -> String { panic!("a pure method reached the ledger") }
    fn fetch_payload(&self, _: &str) -> Result<Payload, String> { Err("a pure method reached the ledger".into()) }
    fn exercise_payload(&self, _: &str, _: &str, _: &Payload) -> Result<Value, String> {
        Err("a pure method reached the ledger".into())
    }
    fn log(&self, _: &str) {}
    fn time(&self) -> Timestamp { panic!("a pure method reached the ledger") }
    fn time_before(&self, _: Timestamp) -> bool { panic!("a pure method reached the ledger") }
}

fn view_of<T: Implements<I>, I: Interface + ?Sized>(f: BTreeMap<String, Value>) -> Update<Value> {
    Ok(T::from_fields(f)?.view_value())
}
fn call_of<T: Implements<I>, I: Interface + ?Sized>(l: &dyn Ledger, f: BTreeMap<String, Value>, m: &str, a: Value)
    -> Update<Value>
{
    T::from_fields(f)?.call_method(l, m, a)
}

/// One contract the mock holds.
#[derive(Clone, Debug)]
struct Stored {
    module: String,
    name: String,
    fields: BTreeMap<String, Value>,
    signatories: Vec<Party>,
    observers: Vec<Party>,
    active: bool,
}

#[derive(Clone, Debug)]
struct State {
    contracts: Vec<Stored>,
    /// The authorizers of the frame running now: the submitters, or the innermost body's.
    authorizers: Vec<BTreeSet<Party>>,
    time: Timestamp,
    log: Vec<String>,
    /// The contracts the running command has consumed, which only the message tells apart from
    /// one archived by an earlier command.
    consumed_now: BTreeSet<usize>,
    /// The first use of an inactive contract that the transaction records: a fetch, an archive,
    /// or an exercise whose body succeeded. The interpreter resolves an archived contract like any
    /// other and leaves it to Layer 1's consistency check, which rejects the whole transaction, so
    /// the command fails at its end. A use inside a sub-tree that failed is undone with that
    /// sub-tree, so it leaves nothing here.
    reused: Option<String>,
}

/// The interpreter's limit on nested exercises (`altcanton-execution`'s `MAX_DEPTH`).
const MAX_DEPTH: usize = 100;

/// A ledger in memory for testing a contract's Rust code. See the module documentation.
///
/// ```ignore
/// let l = MockLedger::new();
/// let alice: Party = "alice".into();
/// let c = l.create_as(&[alice.clone()], &Counter { owner: alice.clone(), count: Int::new(0) })?;
/// let next = l.exercise_as(&[alice.clone()], &c, Increment)?;
/// assert_eq!(l.get::<Counter>(&next).unwrap().count, Int::new(1));
/// ```
///
/// **Interfaces (#264) differ from the interpreter in three ways**, all where the interpreter is
/// stricter: the mock's handles live in one table per thread, usable by any call, where the
/// host scopes them to the call they were issued to; an update method called from a
/// controllers or observers function is a catchable error here and aborts there; and an update
/// method that fails after acting is a catchable error here and aborts there. `mock_parity.rs`
/// runs the rules the two share.
pub struct MockLedger {
    state: RefCell<State>,
    /// The first failure of the running command that no body may catch. It lives outside
    /// `State`, so undoing a failed nested exercise does not forget it.
    fatal: RefCell<Option<String>>,
    /// The instances a test registered (#264). The mock has no component's schema to read them
    /// from, so a test names them, as a `guest!`'s `instances:` list does.
    instances: Vec<Instance>,
}

impl Default for MockLedger {
    fn default() -> Self { MockLedger::new() }
}

impl MockLedger {
    /// An empty ledger whose ledger time is the epoch.
    pub fn new() -> Self {
        MockLedger {
            state: RefCell::new(State {
                contracts: Vec::new(),
                authorizers: Vec::new(),
                time: Timestamp::from_micros(0),
                log: Vec::new(),
                consumed_now: BTreeSet::new(),
                reused: None,
            }),
            fatal: RefCell::new(None),
            instances: Vec::new(),
        }
    }

    /// Registers `T`'s instance of interface `I`, so an exercise or a fetch through `I` reaches a
    /// `T` (#264).
    pub fn with_instance<T: Implements<I>, I: Interface + ?Sized>(mut self) -> Self {
        self.instances.push(Instance {
            template: (T::MODULE, T::NAME),
            iface: (I::MODULE, I::NAME),
            view: view_of::<T, I>,
            call: call_of::<T, I>,
            methods: I::METHODS,
        });
        self
    }

    /// Exercises interface choice `arg` on `cid` as a command submitted by `submitters`.
    pub fn exercise_interface_as<C: InterfaceChoice>(&self, submitters: &[Party], cid: &ContractId<C::Iface>, arg: C)
        -> Update<C::Result>
    {
        self.command(submitters, |l| l.exercise_interface(cid, arg))
    }

    /// Every instance registered for `c`'s template.
    fn instances_of(&self, c: &Stored) -> Vec<Instance> {
        self.instances.iter().filter(|i| i.template == (c.module.as_str(), c.name.as_str())).cloned().collect()
    }

    /// The instance of `iface` for the contract `c`, or the refusal the host gives, as Daml's
    /// `ContractDoesNotImplementInterface`.
    fn instance_for<T: ?Sized>(&self, cid: &ContractId<T>, c: &Stored, iface: (&str, &str)) -> Update<Instance> {
        self.instances.iter()
            .find(|i| i.template == (c.module.as_str(), c.name.as_str()) && i.iface == iface)
            .cloned()
            .ok_or_else(|| format!("contract {} is a {}#{}, which does not implement interface {}:{}",
                cid.0, c.module, c.name, iface.0, iface.1))
    }

    /// Sets the ledger time the next commands see.
    pub fn set_time(&self, t: Timestamp) { self.state.borrow_mut().time = t; }

    /// Creates `tpl` as a command submitted by `submitters`.
    pub fn create_as<T: Template>(&self, submitters: &[Party], tpl: &T) -> Update<ContractId<T>> {
        self.command(submitters, |l| l.create(tpl))
    }

    /// Exercises `arg` on `cid` as a command submitted by `submitters`.
    pub fn exercise_as<C: Choice>(&self, submitters: &[Party], cid: &ContractId<C::Tpl>, arg: C)
        -> Update<C::Result>
    {
        self.command(submitters, |l| l.exercise(cid, arg))
    }

    /// Archives `cid`, a `T`, as a command submitted by `submitters`.
    pub fn archive_as<T: Template>(&self, submitters: &[Party], cid: &ContractId<T>) -> Update<()> {
        self.command(submitters, |l| l.archive::<T>(cid))
    }

    /// The active contract `cid`, decoded as `T`, or `None` when it is archived, unknown or of
    /// another template.
    pub fn get<T: Template>(&self, cid: &ContractId<T>) -> Option<T> {
        let st = self.state.borrow();
        let c = st.contracts.get(index(cid)?)?;
        if !c.active || c.module != T::MODULE || c.name != T::NAME { return None; }
        T::from_fields(c.fields.clone()).ok()
    }

    /// Whether `cid` is a contract the mock holds and has not archived.
    pub fn is_active<T: ?Sized>(&self, cid: &ContractId<T>) -> bool {
        let st = self.state.borrow();
        index(cid).and_then(|i| st.contracts.get(i)).is_some_and(|c| c.active)
    }

    /// Every active `T`, in creation order.
    pub fn active<T: Template>(&self) -> Vec<(ContractId<T>, T)> {
        let st = self.state.borrow();
        st.contracts.iter().enumerate()
            .filter(|(_, c)| c.active && c.module == T::MODULE && c.name == T::NAME)
            .filter_map(|(i, c)| Some((id(i), T::from_fields(c.fields.clone()).ok()?)))
            .collect()
    }

    /// What the contracts logged, in order.
    pub fn logs(&self) -> Vec<String> { self.state.borrow().log.clone() }

    /// Runs one command with `submitters` as the root authorizers, and restores the state the
    /// command found when it fails.
    fn command<R>(&self, submitters: &[Party], run: impl FnOnce(&dyn Ledger) -> Update<R>) -> Update<R> {
        let before = self.state.borrow().clone();
        {
            let mut st = self.state.borrow_mut();
            st.authorizers = vec![submitters.iter().cloned().collect()];
            st.consumed_now.clear();
            st.reused = None;
        }
        *self.fatal.borrow_mut() = None;
        let mut out = run(self);
        if let Some(e) = self.fatal.borrow_mut().take() { out = Err(e); }
        let mut st = self.state.borrow_mut();
        if let (Ok(_), Some(e)) = (&out, st.reused.take()) { out = Err(e); }
        if out.is_err() { *st = before; }
        st.authorizers.clear();
        out
    }

    /// Records `e` as a failure no body may catch, and returns it.
    fn fatal<R>(&self, e: String) -> Update<R> {
        self.fatal.borrow_mut().get_or_insert_with(|| e.clone());
        Err(e)
    }

    fn authorizers(&self) -> Update<BTreeSet<Party>> {
        self.state.borrow().authorizers.last().cloned()
            .ok_or_else(|| "a MockLedger call ran outside a command; use create_as or exercise_as".to_string())
    }

    /// The contract `cid`, of any template, active or not. The third value is `None` for an active
    /// contract, and for an inactive one says whether this command consumed it, read before the
    /// call consumes anything itself.
    fn stored<T: ?Sized>(&self, cid: &ContractId<T>) -> Update<(usize, Stored, Option<bool>)> {
        let st = self.state.borrow();
        let i = index(cid).filter(|i| *i < st.contracts.len())
            .ok_or_else(|| format!("contract {} does not exist", cid.0))?;
        let c = st.contracts[i].clone();
        let inactive = (!c.active).then(|| st.consumed_now.contains(&i));
        Ok((i, c, inactive))
    }

    /// The contract `cid`, as [`stored`](Self::stored) finds it, checked to be a `T`.
    fn target<T: Template>(&self, cid: &ContractId<T>) -> Update<(usize, Stored, Option<bool>)> {
        let found = self.stored(cid)?;
        Self::of_template::<T>(cid, &found.1)?;
        Ok(found)
    }

    /// Records that the transaction now holds a use of `cid`, which is inactive: consumed by this
    /// command when `now`, archived by an earlier one otherwise.
    fn note_reuse<T: ?Sized>(&self, cid: &ContractId<T>, now: bool) {
        let mut st = self.state.borrow_mut();
        st.reused.get_or_insert_with(|| if now {
            format!("contract {} was consumed earlier in this command", cid.0)
        } else {
            format!("contract {} is archived", cid.0)
        });
    }

    fn of_template<T: Template>(cid: &ContractId<T>, c: &Stored) -> Update<()> {
        if c.module != T::MODULE || c.name != T::NAME {
            return Err(format!("contract {} is a {}#{}, but it was used as a {}#{}",
                cid.0, c.module, c.name, T::MODULE, T::NAME));
        }
        Ok(())
    }

    /// Every failure here is fatal: the interpreter traps on a rejected create.
    pub(crate) fn create_typed<T: Template>(&self, tpl: &T) -> Update<ContractId<T>> {
        self.create_checked(tpl).or_else(|e| self.fatal(e))
    }

    fn create_checked<T: Template>(&self, tpl: &T) -> Update<ContractId<T>> {
        let auth = self.authorizers()?;
        tpl.precond()?;
        // The interpreter evaluates the agreement on every create, so one that panics fails here too.
        let _ = tpl.agreement();
        let signatories = tpl.signatories();
        if signatories.is_empty() {
            return Err(format!("create {}#{}: no signatories", T::MODULE, T::NAME));
        }
        if let Some(p) = signatories.iter().find(|p| !auth.contains(*p)) {
            return Err(format!("create {}#{}: signatory {} not authorized", T::MODULE, T::NAME, p.0));
        }
        let mut st = self.state.borrow_mut();
        st.contracts.push(Stored {
            module: T::MODULE.into(), name: T::NAME.into(), fields: tpl.to_fields(),
            signatories, observers: tpl.observers(), active: true,
        });
        Ok(id(st.contracts.len() - 1))
    }

    pub(crate) fn fetch_typed<T: Template>(&self, cid: &ContractId<T>) -> Update<T> {
        let auth = self.authorizers()?;
        // The stakeholder rule before the template check, as the interpreter's `do_fetch` runs them:
        // a non-stakeholder's fetch of the wrong template is an authorization failure, not a
        // type error a body could catch.
        let (_, c, reused) = self.stored(cid)?;
        let stakeholder = c.signatories.iter().chain(&c.observers).any(|p| auth.contains(p));
        if !stakeholder {
            return self.fatal(format!("fetch {}: no authorizer is a stakeholder of it", cid.0));
        }
        // The interpreter records the fetch here, before the guest decodes it as a `T`.
        if let Some(now) = reused { self.note_reuse(cid, now); }
        Self::of_template::<T>(cid, &c)?;
        T::from_fields(c.fields)
    }

    pub(crate) fn exercise_typed<C: Choice>(&self, cid: &ContractId<C::Tpl>, arg: C) -> Update<C::Result> {
        let auth = self.authorizers()?;
        if self.state.borrow().authorizers.len() > MAX_DEPTH {
            return self.fatal(format!("max exercise depth {MAX_DEPTH} exceeded"));
        }
        let (i, c, reused) = self.target::<C::Tpl>(cid)?;
        let tpl = <C::Tpl as PayloadRecord>::from_fields(c.fields.clone())?;
        let controllers = arg.controllers(&tpl);
        let name = <C as Choice>::NAME;
        if controllers.is_empty() {
            return Err(format!("exercise {name} on {}: no controllers", cid.0));
        }
        if let Some(p) = controllers.iter().find(|p| !auth.contains(*p)) {
            return self.fatal(format!("exercise {name} on {}: controller {} not authorized", cid.0, p.0));
        }
        let mut body: BTreeSet<Party> = c.signatories.iter().cloned().collect();
        body.extend(controllers);
        // A failed body leaves nothing: the interpreter pops the sub-tree before it records the
        // exercise, so neither the consumption nor the consequences survive a caught failure.
        let before = self.state.borrow().clone();
        {
            let mut st = self.state.borrow_mut();
            if C::CONSUMING { st.contracts[i].active = false; st.consumed_now.insert(i); }
            st.authorizers.push(body);
        }
        let out = arg.exercise(self, tpl, cid.clone());
        let mut st = self.state.borrow_mut();
        if out.is_err() { *st = before; } else { st.authorizers.pop(); }
        drop(st);
        // The interpreter records an exercise only once its body returns.
        if let (Some(now), true) = (reused, out.is_ok()) { self.note_reuse(cid, now); }
        out
    }

    pub(crate) fn exercise_interface_typed<C: InterfaceChoice>(&self, cid: &ContractId<C::Iface>, arg: C)
        -> Update<C::Result>
    {
        let auth = self.authorizers()?;
        if self.state.borrow().authorizers.len() > MAX_DEPTH {
            return self.fatal(format!("max exercise depth {MAX_DEPTH} exceeded"));
        }
        let (i, c, reused) = self.stored(cid)?;
        let inst = self.instance_for(cid, &c, (<C::Iface as Interface>::MODULE, <C::Iface as Interface>::NAME))?;
        let h = new_handle(c.fields.clone(), inst, self.instances_of(&c));
        let controllers = arg.controllers(&Iface::from_handle(h))?;
        arg.choice_observers(&Iface::from_handle(h))?;
        let name = <C as InterfaceChoice>::NAME;
        if controllers.is_empty() {
            return Err(format!("exercise {name} on {}: no controllers", cid.0));
        }
        if let Some(p) = controllers.iter().find(|p| !auth.contains(*p)) {
            return self.fatal(format!("exercise {name} on {}: controller {} not authorized", cid.0, p.0));
        }
        let mut body: BTreeSet<Party> = c.signatories.iter().cloned().collect();
        body.extend(controllers);
        let before = self.state.borrow().clone();
        {
            let mut st = self.state.borrow_mut();
            if C::CONSUMING { st.contracts[i].active = false; st.consumed_now.insert(i); }
            st.authorizers.push(body);
        }
        let out = arg.exercise(self, Iface::from_handle(h), cid.clone());
        let mut st = self.state.borrow_mut();
        if out.is_err() { *st = before; } else { st.authorizers.pop(); }
        drop(st);
        if let (Some(now), true) = (reused, out.is_ok()) { self.note_reuse(cid, now); }
        out
    }

    pub(crate) fn fetch_interface_typed<I: Interface + ?Sized>(&self, cid: &ContractId<I>) -> Update<Iface<I>> {
        let auth = self.authorizers()?;
        let (_, c, reused) = self.stored(cid)?;
        let stakeholder = c.signatories.iter().chain(&c.observers).any(|p| auth.contains(p));
        if !stakeholder {
            return self.fatal(format!("fetch {}: no authorizer is a stakeholder of it", cid.0));
        }
        let inst = self.instance_for(cid, &c, (I::MODULE, I::NAME))?;
        if let Some(now) = reused { self.note_reuse(cid, now); }
        let siblings = self.instances_of(&c);
        Ok(Iface::from_handle(new_handle(c.fields, inst, siblings)))
    }

    pub(crate) fn fetch_from_interface_typed<T: Implements<I>, I: Interface + ?Sized>(&self, cid: &ContractId<I>)
        -> Update<Option<T>>
    {
        let auth = self.authorizers()?;
        let (_, c, reused) = self.stored(cid)?;
        let stakeholder = c.signatories.iter().chain(&c.observers).any(|p| auth.contains(p));
        if !stakeholder {
            return self.fatal(format!("fetch {}: no authorizer is a stakeholder of it", cid.0));
        }
        if let Some(now) = reused { self.note_reuse(cid, now); }
        if c.module != T::MODULE || c.name != T::NAME {
            return Ok(None);
        }
        T::from_fields(c.fields).map(Some)
    }

    pub(crate) fn archive_typed<T: Template>(&self, cid: &ContractId<T>) -> Update<()> {
        let auth = self.authorizers()?;
        // The interpreter runs `Archive` as an exercise, so it meets the same depth limit.
        if self.state.borrow().authorizers.len() > MAX_DEPTH {
            return self.fatal(format!("max exercise depth {MAX_DEPTH} exceeded"));
        }
        let (i, c, reused) = self.target::<T>(cid)?;
        if let Some(p) = c.signatories.iter().find(|p| !auth.contains(*p)) {
            return self.fatal(format!("archive {}: signatory {} not authorized", cid.0, p.0));
        }
        if let Some(now) = reused { self.note_reuse(cid, now); }
        let mut st = self.state.borrow_mut();
        st.contracts[i].active = false;
        st.consumed_now.insert(i);
        Ok(())
    }
}

fn id<T>(i: usize) -> ContractId<T> { ContractId::new(format!("mock:{i}")) }
fn index<T: ?Sized>(cid: &ContractId<T>) -> Option<usize> { cid.0.strip_prefix("mock:")?.parse().ok() }

/// The payload calls stay unreachable: every typed call on `dyn Ledger` reaches the mock
/// through `__mock` first, so these answer only a caller that bypassed the typed surface.
impl Ledger for MockLedger {
    fn create_payload(&self, _args: &Payload) -> String {
        panic!("MockLedger serves the typed calls (l.create, l.fetch, l.exercise, l.archive) only")
    }
    fn fetch_payload(&self, _cid: &str) -> Result<Payload, String> {
        Err("MockLedger serves the typed calls only".into())
    }
    fn exercise_payload(&self, _cid: &str, _choice: &str, _arg: &Payload) -> Result<Value, String> {
        Err("MockLedger serves the typed calls only".into())
    }
    fn log(&self, msg: &str) { self.state.borrow_mut().log.push(msg.into()); }
    fn time(&self) -> Timestamp { self.state.borrow().time }
    fn time_before(&self, t: Timestamp) -> bool { self.state.borrow().time < t }
    fn __mock(&self) -> Option<&MockLedger> { Some(self) }
    fn call_method_value(&self, handle: u32, method: &str, arg: &Value) -> Result<Value, String> {
        handle_call(Some(self), handle, method, arg.clone())
            .unwrap_or_else(|| Err(format!("handle {handle} was never issued")))
    }
}
