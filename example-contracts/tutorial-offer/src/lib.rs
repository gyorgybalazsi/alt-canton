//! The contract the book's tutorial, "Write your first contract", builds step by step: an issuer
//! offers an asset, and the owner accepts it, Daml's propose-and-accept pattern. The `ANCHOR`
//! comments mark the parts the tutorial includes.
#![forbid(unsafe_code)]
#![cfg_attr(not(test), no_std)]

// ANCHOR: module
use altcanton_contract::prelude::*;

altcanton_contract::module!("tutorial", "1.0.0");
// ANCHOR_END: module

// ANCHOR: asset
/// An asset both its issuer and its owner have signed.
#[template(signatory(issuer, owner), ensure(!description.is_empty(), "an asset needs a description"))]
pub struct Asset {
    pub issuer: Party,
    pub owner: Party,
    pub description: String,
}
// ANCHOR_END: asset

// ANCHOR: offer
/// The issuer's offer of an asset. Only the issuer signs it; the owner sees it as an observer.
#[template(signatory(issuer), observer(owner))]
pub struct AssetOffer {
    pub issuer: Party,
    pub owner: Party,
    pub description: String,
}
// ANCHOR_END: offer

// ANCHOR: accept
/// The owner accepts: the offer is archived, and the asset is created with both signatures.
#[derive(Payload)]
pub struct Accept {}

#[choice(controller(owner))]
impl Choice for Accept {
    fn exercise(self, l: &dyn Ledger, offer: AssetOffer) -> Update<ContractId<Asset>> {
        l.create(&Asset { issuer: offer.issuer, owner: offer.owner, description: offer.description })
    }
}
// ANCHOR_END: accept

// ANCHOR: decline
/// The owner declines: the offer is archived, and nothing is created.
#[derive(Payload)]
pub struct Decline {}

#[choice(controller(owner))]
impl Choice for Decline {
    fn exercise(self, _l: &dyn Ledger, _offer: AssetOffer) -> Update<()> {
        Ok(())
    }
}
// ANCHOR_END: decline

#[cfg(test)]
mod tests {
    // ANCHOR: test_setup
    use super::*;
    use altcanton_contract::testing::MockLedger;

    fn bank() -> Party { "bank".into() }
    fn alice() -> Party { "alice".into() }

    fn offer() -> AssetOffer {
        AssetOffer { issuer: bank(), owner: alice(), description: "one gold bar".into() }
    }
    // ANCHOR_END: test_setup

    // ANCHOR: test_accept
    #[test]
    fn the_owner_accepts_and_the_asset_has_both_signatories() {
        let l = MockLedger::new();
        let offer_id = l.create_as(&[bank()], &offer()).unwrap();
        let asset_id = l.exercise_as(&[alice()], &offer_id, Accept {}).unwrap();

        assert!(!l.is_active(&offer_id), "accepting consumes the offer");
        let asset = l.get::<Asset>(&asset_id).unwrap();
        assert_eq!(asset.signatories(), vec![bank(), alice()]);
    }
    // ANCHOR_END: test_accept

    // ANCHOR: test_refusals
    #[test]
    fn nobody_creates_an_asset_alone() {
        let l = MockLedger::new();
        let asset = Asset { issuer: bank(), owner: alice(), description: "one gold bar".into() };
        let err = l.create_as(&[bank()], &asset).unwrap_err();
        assert!(err.contains("not authorized"), "{err}");
    }

    #[test]
    fn only_the_owner_accepts() {
        let l = MockLedger::new();
        let offer_id = l.create_as(&[bank()], &offer()).unwrap();
        let err = l.exercise_as(&[bank()], &offer_id, Accept {}).unwrap_err();
        assert!(err.contains("not authorized"), "{err}");
    }

    #[test]
    fn an_offer_is_accepted_once() {
        let l = MockLedger::new();
        let offer_id = l.create_as(&[bank()], &offer()).unwrap();
        l.exercise_as(&[alice()], &offer_id, Accept {}).unwrap();
        assert!(l.exercise_as(&[alice()], &offer_id, Accept {}).is_err());
    }

    #[test]
    fn declining_archives_the_offer() {
        let l = MockLedger::new();
        let offer_id = l.create_as(&[bank()], &offer()).unwrap();
        l.exercise_as(&[alice()], &offer_id, Decline {}).unwrap();
        assert!(!l.is_active(&offer_id));
    }

    #[test]
    fn an_asset_needs_a_description() {
        let l = MockLedger::new();
        let offer_id = l.create_as(&[bank()], &AssetOffer { description: String::new(), ..offer() }).unwrap();
        let err = l.exercise_as(&[alice()], &offer_id, Accept {}).unwrap_err();
        assert!(err.contains("an asset needs a description"), "{err}");
    }
    // ANCHOR_END: test_refusals
}
