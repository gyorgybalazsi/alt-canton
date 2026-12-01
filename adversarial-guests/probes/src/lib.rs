#[allow(warnings)]
mod bindings;
use bindings::Guest;
use bindings::alt::contract::ledger as imports;
use altcanton_contract::{self as ac, Choice, ContractId, Ledger, Party, Payload, Template};

altcanton_contract::module!("probes");

// This guest hand-writes its dispatch table, so it never calls `guest!` and cannot
// reach the payload conversion that macro generates. `payload_bridge!` is the same
// conversion, exported for exactly this case.
altcanton_contract::payload_bridge!();

#[derive(Payload)]
pub struct Ticker { pub owner: Party, pub seq: i64 }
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
static mut SEQ: i64 = 0;
#[altcanton_contract::choice]
impl Choice for Tick {
    type Tpl = Ticker;
    type Result = ContractId;
    const CONSUMING: bool = false;
    fn controllers(&self, t: &Ticker) -> Vec<Party> { vec![t.owner.clone()] }
    fn exercise(self, l: &dyn Ledger, t: Ticker) -> Result<ContractId, String> {
        let n = unsafe { SEQ += 1; SEQ };                        // mutable global; Task 10 asserts no leak across calls
        Ok(ContractId(ac::create(l, &Ticker { owner: t.owner, seq: n })))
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

/// Hands the host leaves `#[derive(Payload)]` cannot produce. The derive emits one
/// leaf per field, named after the field, so it can make none of these four. The
/// payload is therefore built by hand, which is the whole point of the probe.
///
/// `Ledger::create` traps on a rejection rather than answering `Err`, so this guest
/// cannot swallow the host's verdict. Each `which` selects one malformation, and
/// `tests/hostile_payload.rs` asserts the message names the offending leaf.
#[derive(Payload)]
pub struct Malformed { pub which: i64 }
#[altcanton_contract::choice]
impl Choice for Malformed {
    type Tpl = Ticker;
    type Result = ();
    const CONSUMING: bool = false;
    fn controllers(&self, t: &Ticker) -> Vec<Party> { vec![t.owner.clone()] }
    fn exercise(self, l: &dyn Ledger, _t: Ticker) -> Result<(), String> {
        // Each payload below is a valid `Ticker` apart from one leaf name. Without
        // that single fault the create would succeed, so the host's rejection can
        // only come from the name rule under test.
        let num = |p: &str| ac::Leaf { path: p.into(), val: ac::Scalar::Num(1) };
        let owner = ac::Leaf { path: "owner".into(), val: ac::Scalar::Text("alice".into()) };
        let seq = ac::Leaf { path: "seq".into(), val: ac::Scalar::Num(0) };
        let leaves = match self.which {
            // The same name twice. `seq` is present, so nothing else is missing.
            0 => vec![owner.clone(), owner, seq],
            1 => vec![owner, seq, num("")],             // no name at all
            2 => vec![owner, seq, num("owner.inner")],  // a dot, so not flat
            3 => vec![owner, seq, num("_lock")],        // a structural store property
            // Well-formed, and the control for the four above. It shares every line of
            // this hand-built path, so it is what says the host rejects one leaf name
            // rather than rejecting whatever this guest sends.
            _ => vec![owner, seq],
        };
        l.create(&Payload {
            module: "probes".into(), name: "Ticker".into(), choice: None, leaves,
        });
        Ok(())
    }
}


#[derive(Payload)]
pub struct Clock;
#[altcanton_contract::choice]
impl Choice for Clock {
    type Tpl = Ticker;
    type Result = ContractId;
    const CONSUMING: bool = false;
    fn controllers(&self, t: &Ticker) -> Vec<Party> { vec![t.owner.clone()] }
    fn exercise(self, l: &dyn Ledger, t: Ticker) -> Result<ContractId, String> {
        let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos() as i64;
        Ok(ContractId(ac::create(l, &Ticker { owner: t.owner, seq: n })))
    }
}
#[derive(Payload)]
pub struct HashOrder;
#[altcanton_contract::choice]
impl Choice for HashOrder {
    type Tpl = Ticker;
    type Result = ContractId;
    const CONSUMING: bool = false;
    fn controllers(&self, t: &Ticker) -> Vec<Party> { vec![t.owner.clone()] }
    fn exercise(self, l: &dyn Ledger, t: Ticker) -> Result<ContractId, String> {
        let mut m = std::collections::HashMap::new();
        for i in 0..16i64 { m.insert(i, ()); }
        let first = *m.keys().next().unwrap();
        Ok(ContractId(ac::create(l, &Ticker { owner: t.owner, seq: first })))
    }
}
#[derive(Payload)]
pub struct Sleep { pub ms: i64 }
#[altcanton_contract::choice]
impl Choice for Sleep {
    type Tpl = Ticker;
    type Result = ();
    const CONSUMING: bool = false;
    fn controllers(&self, t: &Ticker) -> Vec<Party> { vec![t.owner.clone()] }
    fn exercise(self, _l: &dyn Ledger, _t: Ticker) -> Result<(), String> {
        std::thread::sleep(std::time::Duration::from_millis(self.ms as u64));
        Ok(())
    }
}
#[derive(Payload)]
pub struct Fanout { pub n: i64 }
#[altcanton_contract::choice]
impl Choice for Fanout {
    type Tpl = Ticker;
    type Result = ();
    const CONSUMING: bool = false;
    fn controllers(&self, t: &Ticker) -> Vec<Party> { vec![t.owner.clone()] }
    fn exercise(self, l: &dyn Ledger, t: Ticker) -> Result<(), String> {
        for i in 0..self.n { ac::create(l, &Ticker { owner: t.owner.clone(), seq: i }); }
        Ok(())
    }
}
/// Burns its whole fuel budget in precond, so every create of a `Burner` costs a full call budget.
#[derive(Payload)]
pub struct Burner { pub owner: Party, pub k: i64 }
#[altcanton_contract::template]
impl Template for Burner {
    fn signatories(&self) -> Vec<Party> { vec![self.owner.clone()] }
    fn precond(&self) -> Result<(), String> {
        let mut x: u64 = self.k as u64;
        for i in 0..(self.k as u64) { x = std::hint::black_box(x.wrapping_mul(6364136223846793005).wrapping_add(i)); }
        if x == 42 { Err("unlikely".into()) } else { Ok(()) }
    }
}
#[derive(Payload)]
pub struct Burn { pub n: i64, pub k: i64 }
#[altcanton_contract::choice]
impl Choice for Burn {
    type Tpl = Ticker;
    type Result = ();
    const CONSUMING: bool = false;
    fn controllers(&self, t: &Ticker) -> Vec<Party> { vec![t.owner.clone()] }
    fn exercise(self, l: &dyn Ledger, t: Ticker) -> Result<(), String> {
        for _ in 0..self.n { ac::create(l, &Burner { owner: t.owner.clone(), k: self.k }); }
        Ok(())
    }
}
/// Burns `k` iterations in its own body, then dives one level deeper on a fresh
/// `Ticker`, `depth` times. Each level burns before the level below starts, so a
/// budget charged only when a store finishes hands every level a fresh call's fuel.
#[derive(Payload)]
pub struct Dive { pub depth: i64, pub k: i64 }
#[altcanton_contract::choice]
impl Choice for Dive {
    type Tpl = Ticker;
    type Result = ();
    const CONSUMING: bool = false;
    fn controllers(&self, t: &Ticker) -> Vec<Party> { vec![t.owner.clone()] }
    fn exercise(self, l: &dyn Ledger, t: Ticker) -> Result<(), String> {
        let mut x: u64 = self.k as u64;
        for i in 0..(self.k as u64) { x = std::hint::black_box(x.wrapping_mul(6364136223846793005).wrapping_add(i)); }
        if x == 42 { return Err("unlikely".into()); }
        if self.depth > 0 {
            let next = ac::create(l, &Ticker { owner: t.owner.clone(), seq: self.depth });
            ac::exercise(l, &next, &Dive { depth: self.depth - 1, k: self.k })?;
        }
        Ok(())
    }
}

struct HostLedger;
impl Ledger for HostLedger {
    // No macro generates this one, so it converts by hand, through the bridge.
    // `create` takes no code ref now: the payload names its own template.
    fn create(&self, args: &Payload) -> String {
        imports::create(&__altcanton_bridge::payload_out(args))
    }
    fn fetch(&self, cid: &str) -> Result<Payload, String> {
        imports::fetch(cid).map(__altcanton_bridge::payload_in)
    }
    fn exercise(&self, cid: &str, choice: &str, arg: &Payload)
        -> Result<Vec<altcanton_contract::Leaf>, String>
    {
        imports::exercise(cid, choice, &__altcanton_bridge::payload_out(arg))
            .map(__altcanton_bridge::leaves_in)
    }
    fn log(&self, msg: &str) { imports::log(msg) }
}

struct Component;
impl Guest for Component {
    fn exercise_choice(code: bindings::CodeRef, ca: bindings::Payload, c: String, a: bindings::Payload)
        -> Result<Vec<bindings::Leaf>, String>
    {
        let (ca, a) = (__altcanton_bridge::payload_in(ca), __altcanton_bridge::payload_in(a));
        match (code.module.as_str(), code.name.as_str(), c.as_str()) {
            ("probes", "Ticker", "Tick") =>
                ac::run_choice::<Tick>(&HostLedger, &ca, &a).map(__altcanton_bridge::leaves_out),
            ("probes", "Ticker", "Mute") =>
                ac::run_choice::<Mute>(&HostLedger, &ca, &a).map(__altcanton_bridge::leaves_out),
            ("probes", "Ticker", "Clock") =>
                ac::run_choice::<Clock>(&HostLedger, &ca, &a).map(__altcanton_bridge::leaves_out),
            ("probes", "Ticker", "HashOrder") =>
                ac::run_choice::<HashOrder>(&HostLedger, &ca, &a).map(__altcanton_bridge::leaves_out),
            ("probes", "Ticker", "Sleep") =>
                ac::run_choice::<Sleep>(&HostLedger, &ca, &a).map(__altcanton_bridge::leaves_out),
            ("probes", "Ticker", "Fanout") =>
                ac::run_choice::<Fanout>(&HostLedger, &ca, &a).map(__altcanton_bridge::leaves_out),
            ("probes", "Ticker", "Burn") =>
                ac::run_choice::<Burn>(&HostLedger, &ca, &a).map(__altcanton_bridge::leaves_out),
            ("probes", "Ticker", "Dive") =>
                ac::run_choice::<Dive>(&HostLedger, &ca, &a).map(__altcanton_bridge::leaves_out),
            ("probes", "Ticker", "Malformed") =>
                ac::run_choice::<Malformed>(&HostLedger, &ca, &a).map(__altcanton_bridge::leaves_out),
            _ => Err(format!("no choice {c}")),
        }
    }
    fn signatories(code: bindings::CodeRef, ca: bindings::Payload) -> Result<Vec<String>, String> {
        let ca = __altcanton_bridge::payload_in(ca);
        match (code.module.as_str(), code.name.as_str()) {
            ("probes", "Ticker") => ac::tpl_signatories::<Ticker>(&ca).map(ac::party_strings),
            ("probes", "Silent") => ac::tpl_signatories::<Silent>(&ca).map(ac::party_strings),
            ("probes", "Burner") => ac::tpl_signatories::<Burner>(&ca).map(ac::party_strings),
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
        let (ca, a) = (__altcanton_bridge::payload_in(ca), __altcanton_bridge::payload_in(a));
        match (code.module.as_str(), code.name.as_str(), c.as_str()) {
            ("probes", "Ticker", "Tick") =>
                ac::choice_controllers::<Tick>(&ca, &a).map(ac::party_strings),
            ("probes", "Ticker", "Clock") =>
                ac::choice_controllers::<Clock>(&ca, &a).map(ac::party_strings),
            ("probes", "Ticker", "HashOrder") =>
                ac::choice_controllers::<HashOrder>(&ca, &a).map(ac::party_strings),
            ("probes", "Ticker", "Sleep") =>
                ac::choice_controllers::<Sleep>(&ca, &a).map(ac::party_strings),
            ("probes", "Ticker", "Fanout") =>
                ac::choice_controllers::<Fanout>(&ca, &a).map(ac::party_strings),
            ("probes", "Ticker", "Burn") =>
                ac::choice_controllers::<Burn>(&ca, &a).map(ac::party_strings),
            ("probes", "Ticker", "Dive") =>
                ac::choice_controllers::<Dive>(&ca, &a).map(ac::party_strings),
            ("probes", "Ticker", "Malformed") =>
                ac::choice_controllers::<Malformed>(&ca, &a).map(ac::party_strings),
            // `Ok(vec![])`, never `Err`. `Mute` must keep reaching the host as an
            // empty party set, because that is the fault this rig measures. An
            // error here would measure the new channel instead.
            _ => Ok(vec![]),
        }
    }
    fn choice_observers(_code: bindings::CodeRef, _ca: bindings::Payload, _c: String, _a: bindings::Payload) -> Result<Vec<String>, String> { Ok(vec![]) }
    fn consuming(code: bindings::CodeRef, c: String) -> Result<bool, String> {
        match (code.module.as_str(), code.name.as_str(), c.as_str()) {
            ("probes", "Ticker", "Tick") => Ok(ac::choice_consuming::<Tick>()),
            ("probes", "Ticker", "Mute") => Ok(ac::choice_consuming::<Mute>()),
            ("probes", "Ticker", "Clock") => Ok(ac::choice_consuming::<Clock>()),
            ("probes", "Ticker", "HashOrder") => Ok(ac::choice_consuming::<HashOrder>()),
            ("probes", "Ticker", "Sleep") => Ok(ac::choice_consuming::<Sleep>()),
            ("probes", "Ticker", "Fanout") => Ok(ac::choice_consuming::<Fanout>()),
            ("probes", "Ticker", "Burn") => Ok(ac::choice_consuming::<Burn>()),
            ("probes", "Ticker", "Dive") => Ok(ac::choice_consuming::<Dive>()),
            ("probes", "Ticker", "Malformed") => Ok(ac::choice_consuming::<Malformed>()),
            _ => Ok(false),
        }
    }
    fn precond(code: bindings::CodeRef, ca: bindings::Payload) -> Result<(), String> {
        let ca = __altcanton_bridge::payload_in(ca);
        match (code.module.as_str(), code.name.as_str()) {
            ("probes", "Ticker") => ac::tpl_precond::<Ticker>(&ca),
            ("probes", "Silent") => ac::tpl_precond::<Silent>(&ca),
            ("probes", "Burner") => ac::tpl_precond::<Burner>(&ca),
            _ => Ok(()),
        }
    }
}
bindings::export!(Component with_types_in bindings);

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
