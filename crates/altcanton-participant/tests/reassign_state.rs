//! `ApplyState::on_reassignment` without a store: which halves a participant
//! keeps to apply once the verdict lands. No Docker.
//!
//! **An abstain keeps the half; any other rejection discards it.** An observer's
//! participant answers for no confirming party, so its abstain never reaches the
//! mediator, and the view can still be approved by the signatories'. The
//! observer's store must then follow the contract, or it keeps a stale copy on
//! the source.

use altcanton_model::{fm, CodeRef, ContractId, DomainId, PartyId, Seed, Topology};
use altcanton_participant::apply::ApplyState;
use altcanton_validation::reassignment::{reassignment_id, root_hash_of, stakeholder_informees,
    ReassignmentEnvelope, ReassignmentKind, ReassignmentState, ReassignmentView};
use altcanton_validation::{ContractStatus, InputContract};
use std::collections::{BTreeMap, BTreeSet};

fn p(s: &str) -> PartyId { PartyId(s.into()) }
fn dom(s: &str) -> DomainId { DomainId::new(s).unwrap() }

fn contract() -> InputContract {
    InputContract { package: altcanton_model::PackageId([7; 32]),
        contract_id: ContractId("c1".into()), code_ref: CodeRef::new("iou", "Iou"),
        signatories: vec![p("alice")], observers: vec![p("bob")],
        arguments: fm!{"amount" => 7i64},
    }
}

/// An assignment to `b` of an unassignment ordered at 1 on `a`, signed by alice-node (K13).
fn assign(counter: u64) -> ReassignmentEnvelope {
    let mut env = unsigned(counter);
    env.request_signature = altcanton_validation::signature::sign(
        &altcanton_validation::testing::member_key("alice-node"),
        &altcanton_validation::signature::request_hash(&dom("b"), &root_hash_of(&env)));
    env
}

fn unsigned(counter: u64) -> ReassignmentEnvelope {
    let c = contract();
    let (informees, threshold) = stakeholder_informees(&c);
    ReassignmentEnvelope {
        request_signature: [0; 64], party_signature: None,
        submitter: p("alice"),
        view: ReassignmentView {
            seed: Seed([2; 32]),
            kind: ReassignmentKind::Assign { unassignment_seq: 1,
                reassignment_id: reassignment_id(&dom("a"), &dom("b"), 1, &c.contract_id, counter) },
            contract: c, counter, source: dom("a"), target: dom("b"), informees, threshold,
        },
    }
}

/// bob-node's view of domains `a` and `b`: alice on alice-node, bob on bob-node, on both.
fn maps() -> BTreeMap<DomainId, Topology> {
    let t = altcanton_validation::testing::keyed(Topology::parse("alice=alice-node,bob=bob-node").unwrap());
    BTreeMap::from([(dom("a"), t.clone()), (dom("b"), t)])
}

/// bob-node never held the contract here, as when the assignment overtakes its
/// unassignment, and the contract was on `a` at counter 0.
fn judge(env: &ReassignmentEnvelope, state: &ReassignmentState)
    -> (ApplyState, Option<altcanton_validation::ConfirmationResponse>)
{
    let mut s = ApplyState::new();
    let hosted = BTreeSet::from([p("bob")]);
    let answer = s.on_reassignment("bob-node", &dom("b"), 0, "alice-node", &maps(), env, &hosted,
        state, None);
    (s, answer)
}

#[test]
fn an_abstaining_observer_participant_keeps_the_half_to_apply() {
    let env = assign(1);
    let (s, answer) = judge(&env, &ReassignmentState::unknown());
    // bob confirms nothing, so bob-node sends no answer at all.
    assert!(answer.is_none());
    let pending = s.pending(&dom("b"), &root_hash_of(&env)).expect("a pending entry");
    assert_eq!(pending.reassignment, Some((env.clone(), 0)));
    assert!(pending.discarded.is_empty());
}

/// The same participant, holding the contract already assigned at this counter:
/// a reject, not an abstain, so nothing is kept.
#[test]
fn a_rejecting_observer_participant_discards_the_half() {
    let env = assign(1);
    let state = ReassignmentState {
        status: ContractStatus::Active, domain: Some(dom("b")), counter: 1,
        stored: Some(contract()), unassignment_id: None,
    };
    let (s, answer) = judge(&env, &state);
    assert!(answer.is_none());
    let pending = s.pending(&dom("b"), &root_hash_of(&env)).expect("a pending entry");
    assert_eq!(pending.reassignment, None);
    assert_eq!(pending.discarded.len(), 1);
    assert!(!pending.discarded[0].code.is_abstain(), "{:?}", pending.discarded[0]);
}

/// Piece 4, N13. The half declared no nullifier for its contract, so the
/// participant keeps nothing, where without the check it would abstain and keep
/// the half (`an_abstaining_observer_participant_keeps_the_half_to_apply`).
#[test]
fn an_undeclared_reassignment_is_rejected_under_its_own_code() {
    let env = assign(1);
    let mut s = ApplyState::new();
    let hosted = BTreeSet::from([p("bob")]);
    s.on_reassignment("bob-node", &dom("b"), 0, "alice-node", &maps(), &env, &hosted,
        &ReassignmentState::unknown(), Some(&[]));
    let pending = s.pending(&dom("b"), &root_hash_of(&env)).expect("a pending entry");
    assert_eq!(pending.reassignment, None);
    assert_eq!(pending.discarded[0].code, altcanton_validation::ReasonCode::UndeclaredConsumption);

    // Declared, it is judged as before.
    let mut s = ApplyState::new();
    let declared = [altcanton_validation::reassignment_nullifier(&env.view)];
    s.on_reassignment("bob-node", &dom("b"), 0, "alice-node", &maps(), &env, &hosted,
        &ReassignmentState::unknown(), Some(&declared));
    assert_eq!(s.pending(&dom("b"), &root_hash_of(&env)).unwrap().reassignment, Some((env.clone(), 0)));
}

/// Piece 5-3, K13. A half its sender did not sign is discarded under check 0's code, before
/// anything it says is judged: the same half signed is kept
/// (`an_abstaining_observer_participant_keeps_the_half_to_apply`).
#[test]
fn a_half_its_sender_did_not_sign_is_refused_before_it_is_judged() {
    let forged = ReassignmentEnvelope { request_signature: altcanton_validation::signature::sign(
        &altcanton_validation::testing::member_key("bob-node"),
        &altcanton_validation::signature::request_hash(&dom("b"), &root_hash_of(&unsigned(1)))),
        ..unsigned(1) };
    for env in [unsigned(1), forged] {
        let (s, _) = judge(&env, &ReassignmentState::unknown());
        let pending = s.pending(&dom("b"), &root_hash_of(&env)).expect("a pending entry");
        assert_eq!(pending.reassignment, None);
        assert_eq!(pending.discarded[0].code, altcanton_validation::ReasonCode::SubmitterAuthentication,
            "{:?}", pending.discarded[0]);
    }
}

/// **Piece 6, H10 for a reassignment: the audit knows each signatory's rule**,
/// read from the delivering domain, so an approve credited to a host that does
/// not confirm for alice is evidence, as it is for a transaction. Without the
/// rule, any name would do.
#[test]
fn a_reassignment_verdict_crediting_a_non_confirming_host_is_evidence() {
    let env = assign(1);
    let (mut s, _) = judge(&env, &ReassignmentState::unknown());
    let rule = &s.pending(&dom("b"), &root_hash_of(&env)).unwrap().rules[&p("alice")];
    assert_eq!((rule.threshold, rule.confirmers.iter().map(String::as_str).collect::<Vec<_>>()),
        (1, vec!["alice-node"]));
    let vh = altcanton_validation::reassignment::view_hash(&env.view);
    let verdict = |host: &str| altcanton_validation::Verdict { signature: [6; 64],
        root_hash: root_hash_of(&env), approve: true, reason: None, reject_view_hash: None,
        counted: vec![altcanton_validation::CountedResponse { view_hash: vh, party: p("alice"),
            participant: host.into(), approve: true }] };
    let settled = s.on_verdict(&dom("b"), &verdict("mallory-node")).expect("pending");
    let r = settled.rejected.expect("mallory-node does not confirm for alice");
    assert!(r.detail.contains("does not confirm"), "{}", r.detail);

    let (mut s, _) = judge(&env, &ReassignmentState::unknown());
    let settled = s.on_verdict(&dom("b"), &verdict("alice-node")).expect("pending");
    assert!(settled.rejected.is_none(), "{:?}", settled.rejected);
}
