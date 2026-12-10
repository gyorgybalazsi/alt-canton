//! The `asset` interface (#264, the interfaces design, I2): what a wallet, an exchange or a
//! settlement needs to know about "any asset", without knowing its template.
//!
//! An interface lives in a module of its own, with no template (design I1). Its view, its methods
//! and its choices are written here, once. A template implements it with `#[implements(Asset)]`,
//! as `token-lib` and `iou` do, and a caller reaches any of them through
//! `ContractId<dyn Asset>`, as `market`'s `Settle` does.
//!
//! The interface sits in a library crate for the reason `token-lib` gives: the crates that
//! implement it and the crates that call it import its types, and a component crate cannot be
//! imported. `asset`, the component, lists it.
#![forbid(unsafe_code)]

#![cfg_attr(not(test), no_std)]

use altcanton_contract::prelude::*;

altcanton_contract::module!("asset", "1.0.0");

/// What every asset shows through the interface, Daml's `viewtype`.
#[derive(Payload, Clone, Debug, PartialEq)]
pub struct AssetView {
    pub owner: Party,
    pub amount: Int,
}

/// An asset: something one party holds an amount of.
#[interface(view = AssetView)]
pub trait Asset {
    /// A pure method: one line about the asset, in the template's words.
    fn describe(&self) -> String;
    /// An update method: the same asset, held by `to`. It runs in the template's build with the
    /// calling body's authority, and adds no exercise of its own.
    fn give_to(&self, l: &dyn Ledger, to: Party) -> Update<ContractId<dyn Asset>>;
}

/// Gives the asset to `to`. Written once, here, for every template that implements `Asset`: its
/// controllers are the owner the view names and the recipient, and its body calls the template's
/// own `give_to`. Consuming, so the given asset is archived.
#[derive(Payload)]
pub struct Give {
    pub to: Party,
}
#[choice]
impl InterfaceChoice for Give {
    fn controllers(&self, this: &Iface<dyn Asset>) -> Update<Vec<Party>> {
        Ok(vec![this.view()?.owner, self.to.clone()])
    }
    fn exercise(self, l: &dyn Ledger, this: Iface<dyn Asset>) -> Update<ContractId<dyn Asset>> {
        this.give_to(l, self.to)
    }
}

/// Answers the asset's description. Nonconsuming, and controlled by the owner.
#[derive(Payload)]
pub struct Describe;
#[choice(nonconsuming)]
impl InterfaceChoice for Describe {
    fn controllers(&self, this: &Iface<dyn Asset>) -> Update<Vec<Party>> {
        Ok(vec![this.view()?.owner])
    }
    fn exercise(self, _l: &dyn Ledger, this: Iface<dyn Asset>) -> Update<String> {
        this.describe()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use altcanton_contract::Interface;

    #[test]
    fn the_interface_names_itself_from_its_module() {
        assert_eq!((<dyn Asset as Interface>::MODULE, <dyn Asset as Interface>::NAME), ("asset", "Asset"));
        assert_eq!(<dyn Asset as Interface>::METHODS, &[("describe", false), ("give_to", true)]);
        assert_eq!(<Give as InterfaceChoice>::NAME, "Give");
        assert_eq!((<Give as InterfaceChoice>::CONSUMING, <Describe as InterfaceChoice>::CONSUMING), (true, false));
    }
}
