//! The `disclosure` package's templates, in a plain library crate.
//!
//! Contracts for the Layer 3 demo, where the question is who sees what. `Shared` has an observer
//! distinct from its signatory, which is what makes two participants hold different views of one
//! ledger. The other example contracts declare no observers, so every party is a signatory and
//! there is nothing to project. `Reveal` adds the second half: a choice observer witnesses an
//! exercise on a contract it is not a stakeholder of, and so learns of the contract that exercise
//! creates.
//!
//! `Joint` names a party twice (#382), and `Voucher`'s `Redeem` takes its controller from the
//! choice argument, a party the template never names (#371).
//!
//! **The templates live here so a submitter can name them.** `demo_network.rs` builds the demo's
//! commands with `altcanton_contract::create_args` and `exercise_args`, which take the template and
//! choice *types*. A client can only name a type that lives in a plain library crate: a guest
//! declaring `crate-type = ["cdylib", "rlib"]` does produce an rlib, and a second crate depending
//! on it fails at link with fourteen duplicate WIT export symbols. See the cross-package design
//! spec §3.1, and `docs/contract-language.md` under "Importing another package".
//!
//! `module!` places the constant at *this* crate's root, and `#[template]` reads it here. So
//! `Shared::MODULE` is `"disclosure"` whichever crate imports the type, which is exactly what an
//! import needs.
#![forbid(unsafe_code)]

#![cfg_attr(not(test), no_std)]

use altcanton_contract::prelude::*;

altcanton_contract::module!("disclosure", "1.0.0");

/// The owner signs it; the watcher only observes. A consuming exercise on it
/// informs both, so both see it archived.
#[template(signatory(owner), observer(watcher), ensure(owner != watcher, "owner and watcher must differ"))]
pub struct Shared { pub owner: Party, pub watcher: Party, pub amount: Int }

/// The owner alone. Nobody else learns it exists.
#[template(signatory(owner))]
pub struct Private { pub owner: Party, pub amount: Int }

/// What `Reveal` leaves behind. Its signatory is the owner, so a choice observer
/// of the `Reveal` holds it only by divulgence.
#[template(signatory(owner))]
pub struct Revealed { pub owner: Party, pub amount: Int }

/// Consumes a `Private` contract and creates a `Revealed` one. `to` witnesses the
/// exercise as a choice observer without being a stakeholder of either contract.
#[derive(Payload)]
pub struct Reveal { pub to: Party }
#[choice(controller(owner), observer(self.to))]
impl Choice for Reveal {
    fn exercise(self, l: &dyn Ledger, t: Private) -> Update<ContractId<Revealed>> {
        l.create(&Revealed { owner: t.owner, amount: t.amount })
    }
}

/// One party in two roles: an issuer who also holds the contract, and a watcher list that may
/// name a party twice. Daml treats signatories and observers as sets, so a party named twice is
/// one stakeholder, and the host records it once (#382).
#[template(signatory(issuer, owner), observer(watchers))]
pub struct Joint { pub issuer: Party, pub owner: Party, pub watchers: Vec<Party>, pub amount: Int }

/// A watcher moves the amount on. Consuming, so the input contract travels to every
/// stakeholder's participant, each of which recomputes its id.
#[derive(Payload)]
pub struct Nudge;
#[choice(controller(watchers))]
impl Choice for Nudge {
    fn exercise(self, l: &dyn Ledger, t: Joint) -> Update<ContractId<Joint>> {
        l.create(&Joint { amount: t.amount + 1, ..t })
    }
}

/// A voucher its issuer signs, redeemable by whoever the issuer shows it to. Nothing in the
/// template names the holder: the party who redeems it names themself in the choice argument.
#[template(signatory(issuer))]
pub struct Voucher { pub issuer: Party, pub amount: Int }

/// The controller comes from the argument, as Daml's `choice Redeem : ... with holder : Party
/// controller holder` (#371). Consuming, and the `Private` it creates is signed by the holder,
/// whom the exercise's actors authorize under Canton's one-level rule.
#[derive(Payload)]
pub struct Redeem { pub holder: Party }
#[choice(controller(self.holder))]
impl Choice for Redeem {
    fn exercise(self, l: &dyn Ledger, t: Voucher) -> Update<ContractId<Private>> {
        l.create(&Private { owner: self.holder, amount: t.amount })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The protocol identity this package answers for, written down as a fact. The module comes
    /// from this crate's `module!`, not from whichever crate lists the type. `Revealed` is the one
    /// whose name reaches the wire through `l.create`, so a rename there shows up as a differing
    /// contract id rather than as a failed dispatch.
    #[test]
    fn code_refs_are_the_ones_the_host_registers() {
        assert_eq!((Shared::MODULE, Shared::NAME), ("disclosure", "Shared"));
        assert_eq!((Private::MODULE, Private::NAME), ("disclosure", "Private"));
        assert_eq!((Revealed::MODULE, Revealed::NAME), ("disclosure", "Revealed"));
        assert_eq!(<Reveal as Choice>::NAME, "Reveal");
        assert_eq!((Voucher::MODULE, Voucher::NAME), ("disclosure", "Voucher"));
        assert_eq!(<Redeem as Choice>::NAME, "Redeem");
    }

    use altcanton_contract::testing::MockLedger;
    fn alice() -> Party { "alice".into() }
    fn bob() -> Party { "bob".into() }

    #[test]
    fn shared_refuses_an_owner_who_watches_themself() {
        let l = MockLedger::new();
        let err = l.create_as(&[alice()], &Shared { owner: alice(), watcher: alice(), amount: Int::new(1) })
            .unwrap_err();
        assert_eq!(err, "owner and watcher must differ");
        assert_eq!(Shared { owner: alice(), watcher: bob(), amount: Int::new(1) }.observers(), vec![bob()]);
    }

    #[test]
    fn reveal_consumes_the_private_contract_and_names_its_choice_observer() {
        let l = MockLedger::new();
        let p = l.create_as(&[alice()], &Private { owner: alice(), amount: Int::new(7) }).unwrap();
        let tpl = l.get::<Private>(&p).unwrap();
        assert_eq!(Reveal { to: bob() }.choice_observers(&tpl), vec![bob()]);
        let r = l.exercise_as(&[alice()], &p, Reveal { to: bob() }).unwrap();
        assert!(!l.is_active(&p));
        assert_eq!(l.get::<Revealed>(&r).unwrap().amount, Int::new(7));
    }

    /// bob watches the reveal, but watching authorizes nothing.
    #[test]
    fn the_choice_observer_cannot_reveal() {
        let l = MockLedger::new();
        let p = l.create_as(&[alice()], &Private { owner: alice(), amount: Int::new(7) }).unwrap();
        let err = l.exercise_as(&[bob()], &p, Reveal { to: bob() }).unwrap_err();
        assert!(err.contains("controller alice not authorized"), "{err}");
    }

    /// The argument names the controller, so the holder redeems a voucher no template field names.
    #[test]
    fn the_holder_named_in_the_argument_redeems() {
        let l = MockLedger::new();
        let v = l.create_as(&[alice()], &Voucher { issuer: alice(), amount: Int::new(5) }).unwrap();
        let tpl = l.get::<Voucher>(&v).unwrap();
        assert_eq!(Redeem { holder: bob() }.controllers(&tpl), vec![bob()]);
        let p = l.exercise_as(&[bob()], &v, Redeem { holder: bob() }).unwrap();
        assert!(!l.is_active(&v));
        assert_eq!(l.get::<Private>(&p).unwrap().owner, bob());
    }

    /// The issuer signs the voucher, but the argument names bob, so the issuer cannot redeem it.
    #[test]
    fn the_issuer_cannot_redeem_for_the_holder() {
        let l = MockLedger::new();
        let v = l.create_as(&[alice()], &Voucher { issuer: alice(), amount: Int::new(5) }).unwrap();
        let err = l.exercise_as(&[alice()], &v, Redeem { holder: bob() }).unwrap_err();
        assert!(err.contains("controller bob not authorized"), "{err}");
    }
}
