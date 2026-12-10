#![forbid(unsafe_code)]
#![cfg_attr(not(test), no_std)]

use altcanton_contract::prelude::*;
use asset_lib::{Asset, AssetInstance, AssetView};


#[template(signatory(owner), agreement(format!("{} holds an IOU for {}", owner.0, amount)))]
pub struct Iou { pub owner: Party, pub amount: Int }

#[derive(Payload)]
pub struct FetchAndFlag { pub other: ContractId<Iou> }
#[choice(nonconsuming, controller(owner))]
impl Choice for FetchAndFlag {
    fn exercise(self, l: &dyn Ledger, me: Iou) -> Update<ContractId<Iou>> {
        let other: Iou = l.fetch(&self.other)?;            // fetch import + decode; ? propagates a Reject
        let amount = Int::new(if other.amount > me.amount { 999 } else { 0 });
        l.create(&Iou { owner: me.owner, amount })
    }
}

/// An IOU is an asset too (#264), so `market` settles one exactly as it settles a token. Its
/// owner signs it, so `give_to` needs the recipient's authority, which `asset`'s `Give` holds:
/// the recipient is one of its controllers.
#[implements(Asset)]
impl AssetInstance for Iou {
    fn view(&self) -> AssetView {
        AssetView { owner: self.owner.clone(), amount: self.amount }
    }
    fn describe(&self) -> String {
        format!("an IOU of {} held by {}", self.amount, self.owner.0)
    }
    fn give_to(&self, l: &dyn Ledger, to: Party) -> Update<ContractId<dyn Asset>> {
        Ok(l.create(&Iou { owner: to, amount: self.amount })?.to_interface())
    }
}

altcanton_contract::guest! {
    module:    "iou",
    version:   "1.0.0",
    templates: [Iou],
    choices:   [FetchAndFlag],
    instances: [Iou: Asset],
}

#[cfg(test)]
mod tests {
    use super::*;
    use altcanton_contract::testing::MockLedger;

    fn alice() -> Party { "alice".into() }
    fn bob() -> Party { "bob".into() }

    /// The protocol identity this package answers for, written down as a fact. The host registry
    /// keys are hand-written at 19 sites and nothing checks them against this.
    #[test]
    fn code_refs_are_the_ones_the_host_registers() {
        assert_eq!((Iou::MODULE, Iou::NAME), ("iou", "Iou"));
        assert_eq!(<FetchAndFlag as Choice>::NAME, "FetchAndFlag");
    }

    /// #264: an IOU given through `asset`'s interface. Its owner signs it, so the new one needs
    /// the recipient's authority, which `Give` has: the recipient controls it.
    #[test]
    fn an_iou_is_given_through_the_interface() {
        let l = MockLedger::new().with_instance::<Iou, dyn Asset>();
        let mine = l.create_as(&[alice()], &Iou { owner: alice(), amount: Int::new(7) }).unwrap();
        let asset: ContractId<dyn Asset> = mine.clone().to_interface();
        let given = l.exercise_interface_as(&[alice(), bob()], &asset, asset_lib::Give { to: bob() }).unwrap();
        assert!(!l.is_active(&mine));
        assert_eq!(l.get::<Iou>(&given.clone().coerce()).unwrap().owner, bob());
        let line = l.exercise_interface_as(&[bob()], &given, asset_lib::Describe).unwrap();
        assert_eq!(line, "an IOU of 7 held by bob");
    }

    #[test]
    fn the_agreement_reads_the_fields() {
        let iou = Iou { owner: alice(), amount: Int::new(12) };
        assert_eq!(iou.agreement().as_deref(), Some("alice holds an IOU for 12"));
    }

    #[test]
    fn fetch_and_flag_reads_the_other_iou_and_creates_a_flag() {
        let l = MockLedger::new();
        let mine = l.create_as(&[alice()], &Iou { owner: alice(), amount: Int::new(1) }).unwrap();
        let big = l.create_as(&[alice()], &Iou { owner: alice(), amount: Int::new(5) }).unwrap();
        let flag = l.exercise_as(&[alice()], &mine, FetchAndFlag { other: big }).unwrap();
        assert_eq!(l.get::<Iou>(&flag).unwrap().amount, Int::new(999));
        assert!(l.is_active(&mine), "FetchAndFlag is nonconsuming");
    }

    /// A fetch needs an authorizer among the fetched contract's stakeholders. Inside alice's
    /// choice the authorizers are alice, and bob's IOU has bob alone.
    #[test]
    fn a_fetch_of_a_contract_no_authorizer_stakes_in_is_refused() {
        let l = MockLedger::new();
        let mine = l.create_as(&[alice()], &Iou { owner: alice(), amount: Int::new(1) }).unwrap();
        let bobs = l.create_as(&[bob()], &Iou { owner: bob(), amount: Int::new(5) }).unwrap();
        let err = l.exercise_as(&[alice()], &mine, FetchAndFlag { other: bobs }).unwrap_err();
        assert!(err.contains("no authorizer is a stakeholder"), "{err}");
    }
}
