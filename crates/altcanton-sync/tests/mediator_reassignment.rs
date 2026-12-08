//! Piece 2c at the mediator. **It has no reassignment branch**, so these tests
//! show that a reassignment's one-view tree passes the checks every tree passes,
//! and that one abstain settles it as a reject would.

use altcanton_validation::testing::{keyed, signed_response};
use altcanton_model::{fm, CodeRef, ContractId, DomainId, PartyId, Seed, Topology};
use altcanton_sync::mediator::{check_tree, Aggregator, ConfirmationResponse, ViewResponse};
use altcanton_validation::reason::{ReasonCode, ViewRejection};
use altcanton_validation::reassignment::{informee_tree, stakeholder_informees, view_hash,
    ReassignmentEnvelope, ReassignmentKind, ReassignmentView};
use altcanton_validation::InputContract;


/// Piece 5-2: `a.on_response(r, t)` with `r` signed by its sender's member key
/// and `t` keyed, so a test of the aggregation reaches the aggregation. The
/// signature check itself has tests of its own.
fn respond(a: &mut Aggregator, r: &ConfirmationResponse, t: &Topology) -> Vec<altcanton_sync::mediator::Ignored> {
    a.on_response(&signed_response(r.clone(), &altcanton_model::DomainId::default_domain()),
        &keyed(t.clone()))
}
fn p(s: &str) -> PartyId { PartyId(s.into()) }

fn env() -> ReassignmentEnvelope {
    let contract = InputContract { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
        contract_id: ContractId("c1".into()), code_ref: CodeRef::new("iou", "Iou"),
        signatories: vec![p("alice")], observers: vec![p("bob")],
        arguments: fm!{"amount" => 7i64},
    };
    let (informees, threshold) = stakeholder_informees(&contract);
    ReassignmentEnvelope {
        request_signature: altcanton_model::Signature::unsigned(), party_signatures: Vec::new(),
        submitter: p("alice"),
        view: ReassignmentView {
            seed: Seed([3; 32]), kind: ReassignmentKind::Unassign { target_topology_seq: 2 },
            contract, counter: 1, source: DomainId::new("a").unwrap(),
            target: DomainId::new("b").unwrap(), informees, threshold,
        },
    }
}

fn topo() -> Topology { Topology::parse("alice=p1,bob=p2").unwrap() }

fn answer(approve: bool, code: Option<ReasonCode>) -> ConfirmationResponse {
    let e = env();
    ConfirmationResponse { signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]),
        sender: "p1".into(),
        root_hash: informee_tree(&e).root_hash,
        views: vec![ViewResponse {
            view_hash: view_hash(&e.view), parties: vec![p("alice")], approve,
            reason: code.map(|c| ViewRejection::new(c, "")),
        }],
    }
}

#[test]
fn a_reassignment_tree_passes_the_mediators_checks() {
    check_tree(&informee_tree(&env()), &topo(), 5).unwrap();
}

/// The observer's host receives the verdict too: it applies the half.
#[test]
fn every_stakeholders_host_is_a_recipient() {
    let agg = Aggregator::start("m", &altcanton_model::DomainId::default_domain(), &informee_tree(&env()), &topo(), 5, 0, 10, 0, 1000);
    let hosts: Vec<&String> = agg.recipients().keys().collect();
    assert_eq!(hosts, vec!["p1", "p2"]);
}

#[test]
fn the_signatorys_approve_settles_an_approve() {
    let mut agg = Aggregator::start("m", &altcanton_model::DomainId::default_domain(), &informee_tree(&env()), &topo(), 5, 0, 10, 0, 1000);
    respond(&mut agg, &answer(true, None), &topo());
    assert!(agg.verdict().unwrap().approve);
}

/// One abstain leaves a unanimous view unreachable, so it settles at once, and
/// the verdict carries the abstain's code for the client to read.
#[test]
fn one_abstain_settles_a_reject_carrying_its_code() {
    let mut agg = Aggregator::start("m", &altcanton_model::DomainId::default_domain(), &informee_tree(&env()), &topo(), 5, 0, 10, 0, 1000);
    respond(&mut agg, &answer(false, Some(ReasonCode::UnassignmentUnknown)), &topo());
    let v = agg.verdict().expect("an abstain settles");
    assert!(!v.approve);
    assert_eq!(v.reason.as_ref().unwrap().code, ReasonCode::UnassignmentUnknown);
    assert!(v.reason.as_ref().unwrap().code.is_abstain());
}
