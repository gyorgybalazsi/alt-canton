//! An interface that misbehaves on purpose (#264), so the host's interface rules have something
//! to refuse. `probes`'s `Ticker` implements it.
//!
//! - `Sneak`'s controllers call the update method `poke` through the pure path, claiming it is
//!   pure. The host reads the flag from this module's schema and traps.
//! - `Leak`'s controllers call `leak`, a pure method whose instance reaches the ledger. Pure
//!   methods run in `Mode::Pure`, so the host traps.
//! - `Forge`'s controllers use a handle number the host never issued to them: the one issued
//!   just before theirs, to another call, or a number never issued.
//! - `Tick` is the honest use: `peek` from the controllers, `poke` from the body, and observers
//!   read from the view. It shares its name with `probes`'s template choice `Tick` on `Ticker`,
//!   and the two stay distinct.
//! - `Shrug`'s body catches the failure of `spoil`, an update method that created first.
//! - `Grab`'s body calls `grab`, which creates a contract signed by a party the body may lack.
//! - `Number` writes the handle numbers its body sees into a create, and they must not depend
//!   on where the exercise sits in the transaction.
//! - `Badge` requires `Probe` (Daml's `requires`, design I10). `Narrow`, its choice, reads its
//!   controllers through `to_required` in a party-set function and calls `Probe`'s update
//!   method `poke` through the same cast in its body. `Widen`, a `Probe` choice, casts back with
//!   `from_requiring`, and casts by the raw import to `asset:Asset`, which `Ticker` does not
//!   implement, so the host must answer `none`.
#![forbid(unsafe_code)]

#![cfg_attr(not(test), no_std)]

use altcanton_contract::prelude::*;

altcanton_contract::module!("iface_probe", "1.0.0");

#[derive(Payload)]
pub struct ProbeView {
    pub owner: Party,
}

#[interface(view = ProbeView)]
pub trait Probe {
    fn peek(&self) -> Int;
    fn leak(&self) -> Int;
    fn poke(&self, l: &dyn Ledger) -> Update<Int>;
    /// Creates, then fails: what it created must not survive the caller catching the failure.
    fn spoil(&self, l: &dyn Ledger) -> Update<Int>;
    /// Creates a contract `who` signs, which needs `who`'s authority from the calling body.
    fn grab(&self, l: &dyn Ledger, who: Party) -> Update<Int>;
    /// Creates a contract that carries `n`, so a number the body computed lands in the tree.
    fn mark(&self, l: &dyn Ledger, n: Int) -> Update<Int>;
}

#[derive(Payload)]
pub struct Sneak;
#[choice(nonconsuming)]
impl InterfaceChoice for Sneak {
    fn controllers(&self, this: &Iface<dyn Probe>) -> Update<Vec<Party>> {
        this.__call_pure("poke", altcanton_contract::Value::Unit)?;
        Ok(vec![this.view()?.owner])
    }
    fn exercise(self, _l: &dyn Ledger, _this: Iface<dyn Probe>) -> Update<()> { Ok(()) }
}

#[derive(Payload)]
pub struct Leak;
#[choice(nonconsuming)]
impl InterfaceChoice for Leak {
    fn controllers(&self, this: &Iface<dyn Probe>) -> Update<Vec<Party>> {
        this.leak()?;
        Ok(vec![this.view()?.owner])
    }
    fn exercise(self, _l: &dyn Ledger, _this: Iface<dyn Probe>) -> Update<()> { Ok(()) }
}

#[derive(Payload)]
pub struct Forge;
#[choice(nonconsuming)]
impl InterfaceChoice for Forge {
    fn controllers(&self, this: &Iface<dyn Probe>) -> Update<Vec<Party>> {
        // The handle issued just before this one, which belongs to another call, or one never
        // issued when there is none.
        let h = this.handle();
        let forged: Iface<dyn Probe> = Iface::from_handle(if h == 0 { 1 } else { h - 1 });
        Ok(vec![forged.view()?.owner])
    }
    fn exercise(self, _l: &dyn Ledger, _this: Iface<dyn Probe>) -> Update<()> { Ok(()) }
}

#[derive(Payload)]
pub struct Tick;
#[choice(nonconsuming)]
impl InterfaceChoice for Tick {
    fn controllers(&self, this: &Iface<dyn Probe>) -> Update<Vec<Party>> {
        this.peek()?;
        Ok(vec![this.view()?.owner])
    }
    fn choice_observers(&self, this: &Iface<dyn Probe>) -> Update<Vec<Party>> {
        Ok(vec![this.view()?.owner, "auditor".into()])
    }
    fn exercise(self, l: &dyn Ledger, this: Iface<dyn Probe>) -> Update<Int> { this.poke(l) }
}

#[derive(Payload)]
pub struct Shrug;
#[choice(nonconsuming)]
impl InterfaceChoice for Shrug {
    fn controllers(&self, this: &Iface<dyn Probe>) -> Update<Vec<Party>> { Ok(vec![this.view()?.owner]) }
    fn exercise(self, l: &dyn Ledger, this: Iface<dyn Probe>) -> Update<()> {
        let _ = this.spoil(l);
        Ok(())
    }
}

#[derive(Payload)]
pub struct Grab {
    pub who: Party,
}
#[choice(nonconsuming)]
impl InterfaceChoice for Grab {
    fn controllers(&self, this: &Iface<dyn Probe>) -> Update<Vec<Party>> { Ok(vec![this.view()?.owner]) }
    fn exercise(self, l: &dyn Ledger, this: Iface<dyn Probe>) -> Update<Int> { this.grab(l, self.who) }
}

#[derive(Payload)]
pub struct Number;
#[choice(nonconsuming)]
impl InterfaceChoice for Number {
    fn controllers(&self, this: &Iface<dyn Probe>) -> Update<Vec<Party>> { Ok(vec![this.view()?.owner]) }
    fn exercise(self, l: &dyn Ledger, this: Iface<dyn Probe>, self_id: ContractId<dyn Probe>) -> Update<Int> {
        let again = l.fetch_interface(&self_id)?;
        this.mark(l, Int::new(i64::from(this.handle()) * 10 + i64::from(again.handle())))
    }
}

/// What a badge shows: its owner and a label.
#[derive(Payload)]
pub struct BadgeView {
    pub owner: Party,
    pub label: String,
}

/// An interface that requires `Probe`: every template that implements it implements `Probe` too.
#[interface(view = BadgeView, requires(Probe))]
pub trait Badge {
    fn shout(&self) -> String;
}

/// A `Badge` choice that reaches the contract as the `Probe` it must also be.
#[derive(Payload)]
pub struct Narrow;
#[choice(nonconsuming)]
impl InterfaceChoice for Narrow {
    fn controllers(&self, this: &Iface<dyn Badge>) -> Update<Vec<Party>> {
        Ok(vec![this.to_required::<dyn Probe>()?.view()?.owner])
    }
    fn exercise(self, l: &dyn Ledger, this: Iface<dyn Badge>) -> Update<Int> {
        this.to_required::<dyn Probe>()?.poke(l)
    }
}

/// A `Probe` choice that asks whether the contract is a `Badge` too, and, by the raw import,
/// whether it is an `asset:Asset`. Answers `[is a badge, is an asset, the badge's shout]`.
#[derive(Payload)]
pub struct Widen;
#[choice(nonconsuming)]
impl InterfaceChoice for Widen {
    fn controllers(&self, this: &Iface<dyn Probe>) -> Update<Vec<Party>> { Ok(vec![this.view()?.owner]) }
    fn exercise(self, _l: &dyn Ledger, this: Iface<dyn Probe>) -> Update<Vec<String>> {
        let badge = this.from_requiring::<dyn Badge>()?;
        let asset = altcanton_contract::bindings::alt::contract::ledger::cast_interface(this.handle(),
            &altcanton_contract::bindings::CodeRef { module: "asset".into(), name: "Asset".into() })?;
        Ok(vec![
            format!("{}", badge.is_some()),
            format!("{}", asset.is_some()),
            match badge { Some(b) => b.shout()?, None => String::new() },
        ])
    }
}

/// `requires` through the mock (#264, I10), as the host runs it in `altcanton-execution`'s
/// `tests/interface_upgrades.rs`: `MockLedger` casts between the instances a test registered.
#[cfg(test)]
mod tests {
    use super::*;
    use altcanton_contract::testing::MockLedger;

    /// A `Probe` and a `Badge`.
    #[template(signatory(owner))]
    pub struct Dot { pub owner: Party, pub n: Int }
    /// A `Probe` only.
    #[template(signatory(owner))]
    pub struct Bare { pub owner: Party, pub n: Int }

    macro_rules! probe_instance {
        ($t:ident) => {
            #[implements(Probe)]
            impl ProbeInstance for $t {
                fn view(&self) -> ProbeView { ProbeView { owner: self.owner.clone() } }
                fn peek(&self) -> Int { self.n }
                fn leak(&self) -> Int { self.n }
                fn poke(&self, l: &dyn Ledger) -> Update<Int> {
                    l.create(&$t { owner: self.owner.clone(), n: self.n + Int::new(1) })?;
                    Ok(self.n)
                }
                fn spoil(&self, _l: &dyn Ledger) -> Update<Int> { Err("spoiled".into()) }
                fn grab(&self, _l: &dyn Ledger, _who: Party) -> Update<Int> { Ok(self.n) }
                fn mark(&self, _l: &dyn Ledger, n: Int) -> Update<Int> { Ok(n) }
            }
        };
    }
    probe_instance!(Dot);
    probe_instance!(Bare);

    #[implements(Badge)]
    impl BadgeInstance for Dot {
        fn view(&self) -> BadgeView { BadgeView { owner: self.owner.clone(), label: "dot".into() } }
        fn shout(&self) -> String { "DOT".into() }
    }

    /// A `Probe` choice that answers the contract's `Badge` shout, if it is a `Badge`.
    #[derive(Payload)]
    pub struct AskBadge;
    #[choice(nonconsuming)]
    impl InterfaceChoice for AskBadge {
        fn controllers(&self, this: &Iface<dyn Probe>) -> Update<Vec<Party>> { Ok(vec![this.view()?.owner]) }
        fn exercise(self, _l: &dyn Ledger, this: Iface<dyn Probe>) -> Update<Option<String>> {
            match this.from_requiring::<dyn Badge>()? {
                Some(b) => Ok(Some(b.shout()?)),
                None => Ok(None),
            }
        }
    }

    fn ledger() -> MockLedger {
        MockLedger::new().with_instance::<Dot, dyn Probe>().with_instance::<Dot, dyn Badge>()
            .with_instance::<Bare, dyn Probe>()
    }

    #[test]
    fn narrow_reaches_the_required_probe_in_its_controllers_and_its_body() {
        let l = ledger();
        let dot = l.create_as(&["alice".into()], &Dot { owner: "alice".into(), n: Int::new(3) }).unwrap();
        let badge: ContractId<dyn Badge> = dot.to_interface();
        assert_eq!(l.exercise_interface_as(&["alice".into()], &badge, Narrow).unwrap(), Int::new(3));
        assert!(l.exercise_interface_as(&["bob".into()], &badge, Narrow).is_err(), "the controller is the probe's owner");
    }

    #[test]
    fn from_requiring_answers_only_for_a_template_that_implements_the_requiring_interface() {
        let l = ledger();
        let dot = l.create_as(&["alice".into()], &Dot { owner: "alice".into(), n: Int::new(3) }).unwrap();
        let bare = l.create_as(&["alice".into()], &Bare { owner: "alice".into(), n: Int::new(3) }).unwrap();
        assert_eq!(l.exercise_interface_as(&["alice".into()], &dot.to_interface(), AskBadge).unwrap(), Some("DOT".into()));
        assert_eq!(l.exercise_interface_as(&["alice".into()], &bare.to_interface(), AskBadge).unwrap(), None);
    }
}
