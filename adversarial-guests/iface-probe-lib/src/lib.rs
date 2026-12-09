//! An interface that misbehaves on purpose (#264), so the host's interface rules have something
//! to refuse. `probes`'s `Ticker` implements it.
//!
//! - `Sneak`'s controllers call the update method `poke` through the pure path, claiming it is
//!   pure. The host reads the flag from this module's schema and traps.
//! - `Leak`'s controllers call `leak`, a pure method whose instance reaches the ledger. Pure
//!   methods run in `Mode::Pure`, so the host traps.
//! - `Forge`'s controllers use a handle number the host never issued to them: the one issued
//!   just before theirs, to another call, or a number never issued.
//! - `Tick` is the honest use: `peek` from the controllers, `poke` from the body. It shares its
//!   name with `probes`'s template choice `Tick` on `Ticker`, and the two stay distinct.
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
    fn exercise(self, l: &dyn Ledger, this: Iface<dyn Probe>) -> Update<Int> { this.poke(l) }
}
