//! A template's party clauses as expressions (the #372 design, stage S1), run, not only compiled.
//!
//! `Bond`'s signatories depend on its data: the issuer alone, or the issuer and the owner once
//! `co_signed` is set. Each branch is checked twice: by calling `signatories` and comparing the
//! list, and by creating the contract on `MockLedger`, which refuses a create whose signatory the
//! submitters are not, naming that signatory. The observer clause mixes a path item, an array of
//! references and an expression yielding an `Option`, so a dropped item shows in the list.

use altcanton_contract::prelude::*;
use altcanton_contract::testing::MockLedger;
use altcanton_contract::Template;

altcanton_contract::module!("party_expressions");

#[template(
    signatory(if co_signed { vec![this.issuer.clone(), owner.clone()] } else { vec![issuer.clone()] }),
    observer(regulator, [&this.auditor, &owner], if co_signed { None } else { Some(this.owner.clone()) }),
)]
#[derive(Clone, Debug, PartialEq)]
pub struct Bond { pub issuer: Party, pub owner: Party, pub auditor: Party, pub regulator: Party, pub co_signed: bool }

fn p(s: &str) -> Party { PartyId::from(s) }

fn bond(co_signed: bool) -> Bond {
    Bond { issuer: p("issuer"), owner: p("owner"), auditor: p("auditor"), regulator: p("regulator"), co_signed }
}

#[test]
fn the_signatory_follows_the_branch_the_data_selects() {
    assert_eq!(bond(false).signatories(), vec![p("issuer")]);
    assert_eq!(bond(true).signatories(), vec![p("issuer"), p("owner")]);
}

#[test]
fn every_observer_item_contributes_in_order() {
    // The path item, then the array's two, then the `Option`.
    assert_eq!(bond(false).observers(), vec![p("regulator"), p("auditor"), p("owner"), p("owner")]);
    assert_eq!(bond(true).observers(), vec![p("regulator"), p("auditor"), p("owner")]);
}

#[test]
fn an_unsigned_bond_needs_only_the_issuer() {
    let l = MockLedger::new();
    let cid = l.create_as(&[p("issuer")], &bond(false)).expect("the issuer alone signs");
    assert_eq!(l.get(&cid), Some(bond(false)));
}

#[test]
fn a_co_signed_bond_needs_the_owner_too() {
    let l = MockLedger::new();
    let err = l.create_as(&[p("issuer")], &bond(true)).expect_err("the owner has not signed");
    assert!(err.contains("signatory owner not authorized"), "{err}");
    let cid = l.create_as(&[p("issuer"), p("owner")], &bond(true)).expect("both sign");
    assert_eq!(l.get(&cid), Some(bond(true)));
}
