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
