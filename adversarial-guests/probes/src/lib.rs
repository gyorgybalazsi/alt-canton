#![forbid(unsafe_code)]
#![cfg_attr(not(test), no_std)]

use altcanton_contract::prelude::*;

use altcanton_contract::bindings;
use bindings::Guest;
use bindings::alt::contract::ledger as imports;
use altcanton_contract::{self as ac, Choice, ContractId, Ledger, Party, Payload, Template};
use iface_probe_lib::{Badge, BadgeInstance, BadgeView, Probe, ProbeInstance, ProbeView};

altcanton_contract::module!("probes", "1.0.0");

// This guest hand-writes its dispatch table, so it never calls `guest!` and cannot
// reach the payload conversion that macro generates. `payload_bridge!` is the same
// conversion, exported for exactly this case.
altcanton_contract::payload_bridge!();
altcanton_contract::panic_handler!();

#[derive(Payload)]
pub struct Ticker { pub owner: Party, pub seq: Int }
#[altcanton_contract::template]
impl Template for Ticker {
    fn signatories(&self) -> Vec<Party> { vec![self.owner.clone()] }
}
/// A template whose signatories export computes nothing. The host MUST reject
/// a create of it: an unwitnessed contract would vanish from every projection.
#[derive(Payload)]
pub struct Silent { pub owner: Party }
#[altcanton_contract::template]
impl Template for Silent {
    fn signatories(&self) -> Vec<Party> { Vec::new() }
}

#[derive(Payload)]
pub struct Tick;
// A mutable global, without `unsafe`: the guest forbids it (B7). On `wasm32-unknown-unknown`
// without the threads feature an atomic is a plain load and store in linear memory.
static SEQ: core::sync::atomic::AtomicI64 = core::sync::atomic::AtomicI64::new(0);
#[altcanton_contract::choice]
impl Choice for Tick {
    type Tpl = Ticker;
    type Result = ContractId<Ticker>;
    const CONSUMING: bool = false;
    fn controllers(&self, t: &Ticker) -> Vec<Party> { vec![t.owner.clone()] }
    fn exercise(self, l: &dyn Ledger, t: Ticker) -> Result<ContractId<Ticker>, String> {
        let n = SEQ.fetch_add(1, core::sync::atomic::Ordering::Relaxed) + 1; // mutable global; Task 10 asserts no leak across calls
        l.create(&Ticker { owner: t.owner, seq: Int::new(n) })
    }
}

/// A choice wired into exercise_choice but NOT into the controllers export, so
/// that export falls through to `Ok(vec![])`. This is the hand-written dispatch
/// omission from #18. The host MUST reject the exercise.
///
/// `Ok`, not `Err`, matters. Every export carries an error channel now, so a
/// guest can name a key it does not know. This one answers an empty party set
/// instead, which is the fault the host must still defend against.
#[derive(Payload)]
pub struct Mute;
#[altcanton_contract::choice]
impl Choice for Mute {
    type Tpl = Ticker;
    type Result = ();
    const CONSUMING: bool = false;
    fn controllers(&self, t: &Ticker) -> Vec<Party> { vec![t.owner.clone()] }
    fn exercise(self, _l: &dyn Ledger, _t: Ticker) -> Result<(), String> { Ok(()) }
}

/// Hands the host value arenas `#[derive(Payload)]` and `guest!`'s bridge cannot produce. The
/// bridge writes a well-formed arena from a `Value`, whose records are maps, so it can make none
/// of these. The arena is therefore built by hand, as WIT nodes, which is the whole point of the
/// probe.
///
/// `Ledger::create` traps on a rejection rather than answering `Err`, so this guest
/// cannot swallow the host's verdict. Each `which` from 0 to 3 and from 10 to 13 selects one
/// malformation, and `tests/hostile_payload.rs` asserts the message names it. Any other `which`,
/// such as 4, builds a well-formed `Ticker` owned by alice, which
/// `tests/authorization_as_it_goes.rs` uses.
#[derive(Payload)]
pub struct Malformed { pub which: Int }
#[altcanton_contract::choice]
impl Choice for Malformed {
    type Tpl = Ticker;
    type Result = ();
    const CONSUMING: bool = false;
    fn controllers(&self, t: &Ticker) -> Vec<Party> { vec![t.owner.clone()] }
    fn exercise(self, _l: &dyn Ledger, _t: Ticker) -> Result<(), String> {
        use imports::Node as N;
        // Each arena below is a valid `Ticker` (node 1 is its owner, node 2 its seq) apart
        // from one fault. Without that fault the create would succeed, so the host's
        // rejection can only come from the rule under test.
        let fields = |extra: Vec<(&str, u32)>| {
            let mut es: Vec<(String, u32)> = vec![("owner".into(), 1), ("seq".into(), 2)];
            es.extend(extra.into_iter().map(|(k, c)| (String::from(k), c)));
            N::Record(es)
        };
        let base = |root: N| vec![root, N::Party("alice".into()), N::Int64(0)];
        let mut nodes = match self.which.get() {
            // The same name twice.
            0 => { let mut n = base(fields(vec![("owner", 3)])); n.push(N::Party("bob".into())); n }
            1 => { let mut n = base(fields(vec![("", 3)])); n.push(N::Int64(1)); n }            // no name at all
            2 => { let mut n = base(fields(vec![("owner.inner", 3)])); n.push(N::Int64(1)); n } // not an identifier
            3 => { let mut n = base(fields(vec![("_lock", 3)])); n.push(N::Int64(1)); n }       // a structural store property
            10 => base(fields(vec![("me", 0)])),                                                 // a cycle through the root
            11 => base(fields(vec![("again", 2)])),                                              // a node named twice
            12 => {
                // A chain of optionals whose unit sits at depth 102, past the limit of 100.
                let mut n = base(fields(vec![("deep", 3)]));
                for i in 3..104u32 { n.push(N::Optional(Some(i + 1))); }
                n.push(N::Unit);
                n
            }
            13 => { let mut n = base(fields(vec![])); n.push(N::Unit); n }                         // an orphan
            // Well-formed, and the control for the faults above. It shares every line of
            // this hand-built path, so it is what says the host rejects one fault rather
            // than rejecting whatever this guest sends.
            _ => base(fields(vec![])),
        };
        nodes.shrink_to_fit();
        imports::create(&imports::Payload {
            code: imports::CodeRef { module: "probes".into(), name: "Ticker".into() },
            choice: None,
            args: imports::Value { nodes },
        });
        Ok(())
    }
}


#[derive(Payload)]
pub struct Fanout { pub n: Int }
#[altcanton_contract::choice]
impl Choice for Fanout {
    type Tpl = Ticker;
    type Result = ();
    const CONSUMING: bool = false;
    fn controllers(&self, t: &Ticker) -> Vec<Party> { vec![t.owner.clone()] }
    fn exercise(self, l: &dyn Ledger, t: Ticker) -> Result<(), String> {
        for i in 0..self.n.get() { l.create(&Ticker { owner: t.owner.clone(), seq: Int::new(i) })?; }
        Ok(())
    }
}
/// Burns its whole fuel budget in precond, so every create of a `Burner` costs a full call budget.
#[derive(Payload)]
pub struct Burner { pub owner: Party, pub k: Int }
#[altcanton_contract::template]
impl Template for Burner {
    fn signatories(&self) -> Vec<Party> { vec![self.owner.clone()] }
    fn precond(&self) -> Result<(), String> {
        let mut x: u64 = self.k.get() as u64;
        for i in 0..(self.k.get() as u64) { x = core::hint::black_box(x.wrapping_mul(6364136223846793005).wrapping_add(i)); }
        if x == 42 { Err("unlikely".into()) } else { Ok(()) }
    }
}
#[derive(Payload)]
pub struct Burn { pub n: Int, pub k: Int }
#[altcanton_contract::choice]
impl Choice for Burn {
    type Tpl = Ticker;
    type Result = ();
    const CONSUMING: bool = false;
    fn controllers(&self, t: &Ticker) -> Vec<Party> { vec![t.owner.clone()] }
    fn exercise(self, l: &dyn Ledger, t: Ticker) -> Result<(), String> {
        for _ in 0..self.n.get() { l.create(&Burner { owner: t.owner.clone(), k: self.k })?; }
        Ok(())
    }
}
/// Burns `k` iterations in its own body, then dives one level deeper on a fresh
/// `Ticker`, `depth` times. Each level burns before the level below starts, so a
/// budget charged only when a store finishes hands every level a fresh call's fuel.
#[derive(Payload)]
pub struct Dive { pub depth: Int, pub k: Int }
#[altcanton_contract::choice]
impl Choice for Dive {
    type Tpl = Ticker;
    type Result = ();
    const CONSUMING: bool = false;
    fn controllers(&self, t: &Ticker) -> Vec<Party> { vec![t.owner.clone()] }
    fn exercise(self, l: &dyn Ledger, t: Ticker) -> Result<(), String> {
        let mut x: u64 = self.k.get() as u64;
        for i in 0..(self.k.get() as u64) { x = core::hint::black_box(x.wrapping_mul(6364136223846793005).wrapping_add(i)); }
        if x == 42 { return Err("unlikely".into()); }
        if self.depth > 0 {
            let next = l.create(&Ticker { owner: t.owner.clone(), seq: self.depth })?;
            l.exercise(&next, Dive { depth: self.depth - 1, k: self.k })?;
        }
        Ok(())
    }
}

/// The ledger time design (T2). Refuses once the ledger time reaches `deadline`, through
/// `require_before`, and otherwise creates a `Ticker` whose `seq` is the ledger time it
/// read, so a test sees both the time a guest reads and a deadline it enforces.
#[derive(Payload)]
pub struct Stamp { pub deadline: Int }
#[altcanton_contract::choice]
impl Choice for Stamp {
    type Tpl = Ticker;
    type Result = ContractId<Ticker>;
    const CONSUMING: bool = false;
    fn controllers(&self, t: &Ticker) -> Vec<Party> { vec![t.owner.clone()] }
    fn exercise(self, l: &dyn Ledger, t: Ticker) -> Result<ContractId<Ticker>, String> {
        l.require_before(altcanton_contract::Timestamp::from_micros(self.deadline.get()))?;
        l.create(&Ticker { owner: t.owner, seq: Int::new(l.time().micros()) })
    }
}

/// Calls `fetch` (`how` 0) or exercises `Tick` (`how` 1) on `other`, ignores the answer, and
/// succeeds. An authorization failure in either call must abort the whole transaction, as
/// Speedy's `FailedAuthorization` does, so the host traps rather than letting this body carry on.
/// `tests/authorization_as_it_goes.rs` drives it. `other` is typed `()`, "any template", because
/// this body goes through the raw payload calls on purpose: the fetch names a counter it cannot
/// import. The exercise names this package's own `Tick`, because a choice argument of a module
/// this package's schema does not record is refused before any authorization check, as a
/// dependency used only from a body has no view to translate from (#366, #350).
///
/// `how` 2 exercises a counter's `Increment` on `other`, and `how` 3 creates a counter: each a
/// call into a module this package's schema records nothing of, which the host refuses before it
/// runs, whatever this body makes of the answer. `tests/cross_package_upgrade.rs` drives them.
#[derive(Payload)]
pub struct Swallow { pub other: ContractId<()>, pub how: Int }
#[altcanton_contract::choice]
impl Choice for Swallow {
    type Tpl = Ticker;
    type Result = ();
    const CONSUMING: bool = false;
    fn controllers(&self, t: &Ticker) -> Vec<Party> { vec![t.owner.clone()] }
    fn exercise(self, l: &dyn Ledger, t: Ticker) -> Result<(), String> {
        let _ignored = match self.how.get() {
            0 => l.fetch_payload(self.other.as_str()).map(|_| ()),
            1 => {
                let arg = Payload { module: "probes".into(), name: "Ticker".into(),
                    choice: Some("Tick".into()), fields: BTreeMap::new() };
                l.exercise_payload(self.other.as_str(), "Tick", &arg).map(|_| ())
            }
            2 => {
                let arg = Payload { module: "counter".into(), name: "Counter".into(),
                    choice: Some("Increment".into()), fields: BTreeMap::new() };
                l.exercise_payload(self.other.as_str(), "Increment", &arg).map(|_| ())
            }
            _ => {
                let mut fields = BTreeMap::new();
                fields.insert("owner".into(), altcanton_contract::Value::Party(t.owner.0));
                fields.insert("count".into(), altcanton_contract::Value::Int64(0));
                let args = Payload { module: "counter".into(), name: "Counter".into(), choice: None, fields };
                l.create_payload(&args);
                Ok(())
            }
        };
        Ok(())
    }
}

/// Fetches the contract it is exercised on, through `self_id`, and answers that id. The fetch
/// puts the id the host passed into the tree, where `tests/choice_self.rs` reads it (#284).
#[derive(Payload)]
pub struct Peek;
#[altcanton_contract::choice(nonconsuming, controller(owner))]
impl Choice for Peek {
    fn exercise(self, l: &dyn Ledger, _t: Ticker, self_id: ContractId<Ticker>) -> Update<ContractId<Ticker>> {
        l.fetch(&self_id)?;
        Ok(self_id)
    }
}

/// A consuming choice that archives `self_id` as well. Daml's default is pre-consuming, so the
/// contract is already gone when the body runs, and the archive must be refused (#284, §5).
#[derive(Payload)]
pub struct Selfish;
#[altcanton_contract::choice(controller(owner))]
impl Choice for Selfish {
    fn exercise(self, l: &dyn Ledger, _t: Ticker, self_id: ContractId<Ticker>) -> Update<()> {
        l.archive(&self_id)
    }
}

/// #264: `Ticker` implements `iface_probe`'s `Probe`. `leak` is a pure method that reaches the
/// ledger anyway, through the raw import, which the host must trap.
#[altcanton_contract::implements(Probe)]
impl ProbeInstance for Ticker {
    fn view(&self) -> ProbeView { ProbeView { owner: self.owner.clone() } }
    fn peek(&self) -> Int { self.seq }
    fn leak(&self) -> Int {
        imports::log("leak reached the ledger");
        Int::new(imports::ledger_time())
    }
    fn poke(&self, l: &dyn Ledger) -> Update<Int> {
        l.create(&Ticker { owner: self.owner.clone(), seq: self.seq + Int::new(1) })?;
        Ok(self.seq)
    }
    fn spoil(&self, l: &dyn Ledger) -> Update<Int> {
        l.create(&Ticker { owner: self.owner.clone(), seq: self.seq + Int::new(100) })?;
        Err("spoiled after creating".into())
    }
    fn grab(&self, l: &dyn Ledger, who: Party) -> Update<Int> {
        l.create(&Ticker { owner: who, seq: self.seq })?;
        Ok(self.seq)
    }
    fn mark(&self, l: &dyn Ledger, n: Int) -> Update<Int> {
        l.create(&Ticker { owner: self.owner.clone(), seq: n })?;
        Ok(n)
    }
}

/// #264, I10: `Ticker` is a `Badge` too, which requires its `Probe` instance above.
#[altcanton_contract::implements(Badge)]
impl BadgeInstance for Ticker {
    fn view(&self) -> BadgeView { BadgeView { owner: self.owner.clone(), label: format!("ticker {}", self.seq.get()) } }
    fn shout(&self) -> String { format!("TICKER {}", self.seq.get()) }
}

struct HostLedger;
impl Ledger for HostLedger {
    // No macro generates this one, so it converts by hand, through the bridge.
    // `create` takes no code ref now: the payload names its own template.
    fn create_payload(&self, args: &Payload) -> String {
        imports::create(&__altcanton_bridge::payload_out(args))
    }
    fn fetch_payload(&self, cid: &str) -> Result<Payload, String> {
        imports::fetch(cid).and_then(__altcanton_bridge::payload_in)
    }
    fn exercise_payload(&self, cid: &str, choice: &str, arg: &Payload) -> Result<altcanton_contract::Value, String> {
        imports::exercise(cid, choice, &__altcanton_bridge::payload_out(arg))
            .and_then(__altcanton_bridge::value_in)
    }
    fn log(&self, msg: &str) { imports::log(msg) }
    fn time(&self) -> altcanton_contract::Timestamp {
        altcanton_contract::Timestamp::from_micros(imports::ledger_time())
    }
    fn time_before(&self, t: altcanton_contract::Timestamp) -> bool { imports::ledger_time_before(t.micros()) }
    fn call_method_value(&self, h: u32, m: &str, a: &altcanton_contract::Value) -> Result<altcanton_contract::Value, String> {
        imports::call_method(h, m, &__altcanton_bridge::value_out(a)).and_then(__altcanton_bridge::value_in)
    }
}

struct Component;
impl Guest for Component {
    fn exercise_choice(code: bindings::CodeRef, cid: String, ca: bindings::Payload, c: String, a: bindings::Payload)
        -> Result<bindings::Value, String>
    {
        let (ca, a) = (__altcanton_bridge::payload_in(ca)?, __altcanton_bridge::payload_in(a)?);
        match (code.module.as_str(), code.name.as_str(), c.as_str()) {
            ("probes", "Ticker", "Tick") =>
                ac::run_choice::<Tick>(&HostLedger, cid, ca, a).map(|v| __altcanton_bridge::value_out(&v)),
            ("probes", "Ticker", "Mute") =>
                ac::run_choice::<Mute>(&HostLedger, cid, ca, a).map(|v| __altcanton_bridge::value_out(&v)),
            ("probes", "Ticker", "Fanout") =>
                ac::run_choice::<Fanout>(&HostLedger, cid, ca, a).map(|v| __altcanton_bridge::value_out(&v)),
            ("probes", "Ticker", "Burn") =>
                ac::run_choice::<Burn>(&HostLedger, cid, ca, a).map(|v| __altcanton_bridge::value_out(&v)),
            ("probes", "Ticker", "Dive") =>
                ac::run_choice::<Dive>(&HostLedger, cid, ca, a).map(|v| __altcanton_bridge::value_out(&v)),
            ("probes", "Ticker", "Stamp") =>
                ac::run_choice::<Stamp>(&HostLedger, cid, ca, a).map(|v| __altcanton_bridge::value_out(&v)),
            ("probes", "Ticker", "Malformed") =>
                ac::run_choice::<Malformed>(&HostLedger, cid, ca, a).map(|v| __altcanton_bridge::value_out(&v)),
            ("probes", "Ticker", "Swallow") =>
                ac::run_choice::<Swallow>(&HostLedger, cid, ca, a).map(|v| __altcanton_bridge::value_out(&v)),
            ("probes", "Ticker", "Peek") =>
                ac::run_choice::<Peek>(&HostLedger, cid, ca, a).map(|v| __altcanton_bridge::value_out(&v)),
            ("probes", "Ticker", "Selfish") =>
                ac::run_choice::<Selfish>(&HostLedger, cid, ca, a).map(|v| __altcanton_bridge::value_out(&v)),
            // `Ticker`'s implicit `Archive`, which `guest!` would generate. `Selfish` reaches it.
            ("probes", "Ticker", ac::ARCHIVE) =>
                ac::run_archive::<Ticker>(ca, a).map(|v| __altcanton_bridge::value_out(&v)),
            _ => Err(format!("no choice {c}")),
        }
    }
    fn signatories(code: bindings::CodeRef, ca: bindings::Payload) -> Result<Vec<String>, String> {
        let ca = __altcanton_bridge::payload_in(ca)?;
        match (code.module.as_str(), code.name.as_str()) {
            ("probes", "Ticker") => ac::tpl_signatories::<Ticker>(ca).map(ac::party_strings),
            ("probes", "Silent") => ac::tpl_signatories::<Silent>(ca).map(ac::party_strings),
            ("probes", "Burner") => ac::tpl_signatories::<Burner>(ca).map(ac::party_strings),
            // Adversarial: bypass the trait and cause a ledger effect from a pure export. The host MUST trap this.
            // The module stays `probes`, because purity.rs reaches this arm as
            // `probes#Naughty` and the trap must fire before any registry lookup.
            ("probes", "Naughty") => {
                // The payload is the only thing naming the template now, so the
                // effect is aimed by rewriting `ca`'s own code ref rather than by a
                // second parameter. The host must trap before any registry lookup.
                let mut naughty = ca.clone();
                naughty.module = "probes".into();
                naughty.name = "Naughty".into();
                let _ = imports::create(&__altcanton_bridge::payload_out(&naughty));
                Ok(vec!["alice".into()])
            }
            // Accepts in `precond` and refuses here. A derived table cannot do
            // that: `do_create` calls `precond` first, on the same code ref and
            // the same bytes, so a key this export would reject fails there
            // first. Only a hand-written table separates the two, which is what
            // gives the `Signatories on … failed:` wording its one live path.
            ("probes", "Refuses") => Err("this guest declines to answer".into()),
            // Panics in a pure export. `tests/panic_message.rs` asserts the host's trap carries
            // this text, which only `panic_handler!`'s call to `abort` can put there.
            ("probes", "Panics") => panic!("probe panics on purpose"),
            // Still silent, deliberately. The error channel lets a guest name its
            // own fault, and this rig proves the host defends itself against one
            // that does not.
            _ => Ok(vec![]),
        }
    }
    // Deliberate, in the same way as the missing `Mute` row noted just below: this export
    // ignores its template argument entirely. It is currently harmless only because `Ticker`
    // and `Silent` declare no observer. Adding an observer to either without wiring this
    // export would hide it from every projection.
    fn observers(_code: bindings::CodeRef, _ca: bindings::Payload) -> Result<Vec<String>, String> { Ok(vec![]) }
    // `Mute` deliberately has no arm here, even though exercise_choice and
    // consuming both know it. See `Mute` for why the fall-through answers `Ok`.
    fn controllers(code: bindings::CodeRef, ca: bindings::Payload, c: String, a: bindings::Payload)
        -> Result<Vec<String>, String>
    {
        let (ca, a) = (__altcanton_bridge::payload_in(ca)?, __altcanton_bridge::payload_in(a)?);
        match (code.module.as_str(), code.name.as_str(), c.as_str()) {
            ("probes", "Ticker", "Tick") =>
                ac::choice_controllers::<Tick>(ca, a).map(ac::party_strings),
            ("probes", "Ticker", "Fanout") =>
                ac::choice_controllers::<Fanout>(ca, a).map(ac::party_strings),
            ("probes", "Ticker", "Burn") =>
                ac::choice_controllers::<Burn>(ca, a).map(ac::party_strings),
            ("probes", "Ticker", "Dive") =>
                ac::choice_controllers::<Dive>(ca, a).map(ac::party_strings),
            ("probes", "Ticker", "Stamp") =>
                ac::choice_controllers::<Stamp>(ca, a).map(ac::party_strings),
            ("probes", "Ticker", "Malformed") =>
                ac::choice_controllers::<Malformed>(ca, a).map(ac::party_strings),
            ("probes", "Ticker", "Swallow") =>
                ac::choice_controllers::<Swallow>(ca, a).map(ac::party_strings),
            ("probes", "Ticker", "Peek") =>
                ac::choice_controllers::<Peek>(ca, a).map(ac::party_strings),
            ("probes", "Ticker", "Selfish") =>
                ac::choice_controllers::<Selfish>(ca, a).map(ac::party_strings),
            ("probes", "Ticker", ac::ARCHIVE) =>
                ac::archive_controllers::<Ticker>(ca, a).map(ac::party_strings),
            // `Ok(vec![])`, never `Err`. `Mute` must keep reaching the host as an
            // empty party set, because that is the fault this rig measures. An
            // error here would measure the new channel instead.
            _ => Ok(vec![]),
        }
    }
    fn choice_observers(_code: bindings::CodeRef, _ca: bindings::Payload, _c: String, _a: bindings::Payload) -> Result<Vec<String>, String> { Ok(vec![]) }
    fn module() -> String { crate::__ALTCANTON_MODULE.into() }
    fn version() -> String { crate::__ALTCANTON_VERSION.into() }
    fn schema() -> Vec<u8> {
        let mut a = ac::schema::Assembly::new();
        a.template::<Ticker>();
        a.template::<Silent>();
        a.template::<Burner>();
        a.choice::<Tick>();
        a.choice::<Mute>();
        a.choice::<Fanout>();
        a.choice::<Burn>();
        a.choice::<Dive>();
        a.choice::<Stamp>();
        a.choice::<Malformed>();
        a.choice::<Swallow>();
        a.choice::<Peek>();
        a.choice::<Selfish>();
        a.instance::<Ticker, dyn Probe>();
        a.instance::<Ticker, dyn Badge>();
        a.encode(crate::__ALTCANTON_MODULE, crate::__ALTCANTON_VERSION)
    }
    // #264: `Ticker`'s instance of `Probe`, by hand, like the rest of this table.
    fn instance_view(code: bindings::CodeRef, i: bindings::CodeRef, ca: bindings::Payload) -> Result<bindings::Value, String> {
        let ca = __altcanton_bridge::payload_in(ca)?;
        match (code.module.as_str(), code.name.as_str(), i.module.as_str(), i.name.as_str()) {
            ("probes", "Ticker", "iface_probe", "Probe") =>
                ac::interface::instance_view::<Ticker, dyn Probe>(ca).map(|v| __altcanton_bridge::value_out(&v)),
            ("probes", "Ticker", "iface_probe", "Badge") =>
                ac::interface::instance_view::<Ticker, dyn Badge>(ca).map(|v| __altcanton_bridge::value_out(&v)),
            _ => Err("no instance".into()),
        }
    }
    fn instance_method(code: bindings::CodeRef, i: bindings::CodeRef, m: String, ca: bindings::Payload, a: bindings::Value)
        -> Result<bindings::Value, String>
    {
        let (ca, a) = (__altcanton_bridge::payload_in(ca)?, __altcanton_bridge::value_in(a)?);
        match (code.module.as_str(), code.name.as_str(), i.module.as_str(), i.name.as_str()) {
            ("probes", "Ticker", "iface_probe", "Probe") =>
                ac::interface::instance_method::<Ticker, dyn Probe>(&HostLedger, ca, &m, a)
                    .map(|v| __altcanton_bridge::value_out(&v)),
            ("probes", "Ticker", "iface_probe", "Badge") =>
                ac::interface::instance_method::<Ticker, dyn Badge>(&HostLedger, ca, &m, a)
                    .map(|v| __altcanton_bridge::value_out(&v)),
            _ => Err("no instance".into()),
        }
    }
    fn interface_consuming(_: bindings::CodeRef, _: String) -> Result<bool, String> { Err("no interface".into()) }
    fn interface_controllers(_: bindings::CodeRef, _: u32, _: String, _: bindings::Value) -> Result<Vec<String>, String> {
        Err("no interface".into())
    }
    fn interface_choice_observers(_: bindings::CodeRef, _: u32, _: String, _: bindings::Value) -> Result<Vec<String>, String> {
        Err("no interface".into())
    }
    fn interface_exercise(_: bindings::CodeRef, _: String, _: u32, _: String, _: bindings::Value) -> Result<bindings::Value, String> {
        Err("no interface".into())
    }
    fn consuming(code: bindings::CodeRef, c: String) -> Result<bool, String> {
        match (code.module.as_str(), code.name.as_str(), c.as_str()) {
            ("probes", "Ticker", "Tick") => Ok(ac::choice_consuming::<Tick>()),
            ("probes", "Ticker", "Mute") => Ok(ac::choice_consuming::<Mute>()),
            ("probes", "Ticker", "Fanout") => Ok(ac::choice_consuming::<Fanout>()),
            ("probes", "Ticker", "Burn") => Ok(ac::choice_consuming::<Burn>()),
            ("probes", "Ticker", "Dive") => Ok(ac::choice_consuming::<Dive>()),
            ("probes", "Ticker", "Stamp") => Ok(ac::choice_consuming::<Stamp>()),
            ("probes", "Ticker", "Malformed") => Ok(ac::choice_consuming::<Malformed>()),
            ("probes", "Ticker", "Swallow") => Ok(ac::choice_consuming::<Swallow>()),
            ("probes", "Ticker", "Peek") => Ok(ac::choice_consuming::<Peek>()),
            ("probes", "Ticker", "Selfish") => Ok(ac::choice_consuming::<Selfish>()),
            ("probes", "Ticker", ac::ARCHIVE) => Ok(true),
            _ => Ok(false),
        }
    }
    fn precond(code: bindings::CodeRef, ca: bindings::Payload) -> Result<(), String> {
        let ca = __altcanton_bridge::payload_in(ca)?;
        match (code.module.as_str(), code.name.as_str()) {
            ("probes", "Ticker") => ac::tpl_precond::<Ticker>(ca),
            ("probes", "Silent") => ac::tpl_precond::<Silent>(ca),
            ("probes", "Burner") => ac::tpl_precond::<Burner>(ca),
            _ => Ok(()),
        }
    }
    fn agreement(code: bindings::CodeRef, ca: bindings::Payload) -> Result<Option<String>, String> {
        let ca = __altcanton_bridge::payload_in(ca)?;
        match (code.module.as_str(), code.name.as_str()) {
            ("probes", "Ticker") => ac::tpl_agreement::<Ticker>(ca),
            ("probes", "Silent") => ac::tpl_agreement::<Silent>(ca),
            // Adversarial, like `signatories`' arm of the same name: a ledger effect from a
            // pure export. `do_create` calls `precond` first, which accepts this key, so a
            // create of `probes#Naughty` reaches this arm before `signatories`. The host must
            // trap it here.
            ("probes", "Naughty") => {
                let mut naughty = ca.clone();
                naughty.module = "probes".into();
                naughty.name = "Naughty".into();
                let _ = imports::create(&__altcanton_bridge::payload_out(&naughty));
                Ok(Some("unreachable".into()))
            }
            // Declines to answer. A derived table cannot reach this with a listed template,
            // because `Template::agreement` is infallible and `precond` has already decoded the
            // same bytes. So this is the one live path for the `Agreement on … failed:` wording,
            // and for a create that an agreement rejects.
            ("probes", "Disagrees") => Err("this guest will not state an agreement".into()),
            // `None`, never `Err`, so `probes#Refuses` still reaches `signatories`, the one
            // live path for that export's wording.
            _ => Ok(None),
        }
    }
}
bindings::export!(Component with_types_in altcanton_contract::bindings);

#[cfg(test)]
mod tests {
    use super::*;

    /// The protocol identity this package answers for. This guest keeps a hand-written dispatch
    /// table, so no `guest!` guard ties its `module!` declaration to the `"probes"` literals in
    /// its own match arms. The assertion below is that tie.
    #[test]
    fn code_refs_are_the_ones_the_host_registers() {
        assert_eq!((Ticker::MODULE, Ticker::NAME), ("probes", "Ticker"));
        assert_eq!((Silent::MODULE, Silent::NAME), ("probes", "Silent"));
        assert_eq!(<Tick as Choice>::NAME, "Tick");
        assert_eq!(<Mute as Choice>::NAME, "Mute");
    }
}
