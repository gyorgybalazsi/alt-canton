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

/// An authentic contract: its id derives from its salt, creation time and fields.
fn contract() -> InputContract {
    altcanton_validation::testing::authentic(InputContract { salt: altcanton_model::Salt([0; 32]),
        created_at: 0, package: altcanton_model::PackageId([7; 32]),
        contract_id: ContractId(String::new()), code_ref: CodeRef::new("iou", "Iou"),
        signatories: vec![p("alice")], observers: vec![p("bob")],
        arguments: fm!{"amount" => 7i64},
    })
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
        request_signature: altcanton_model::Signature::unsigned(), party_signatures: Vec::new(),
        submitter: p("alice"),
        view: ReassignmentView {
            seed: Seed([2; 32]),
            kind: ReassignmentKind::Assign { unassignment_seq: 1,
                reassignment_id: reassignment_id(&dom("a"), &dom("b"), 1, &c.contract_id, counter) },
            contract: c, counter, source: dom("a"), target: dom("b"), informees, threshold,
        },
    }
}

/// `t` with each of `hosts` vetting `contract()`'s package as `iou`, which issue #256's
/// check on the target reads.
fn vet_iou(t: Topology, hosts: &[&str]) -> Topology {
    hosts.iter().fold(t, |t, h| t.with_vetting(h, "iou", altcanton_model::PackageId([7; 32]),
        altcanton_model::schema::Version::parse("1.0.0").unwrap(), altcanton_model::SourceId([1; 32])))
}

/// bob-node's view of domains `a` and `b`: alice on alice-node, bob on bob-node, on both.
fn maps() -> BTreeMap<DomainId, Topology> {
    let t = vet_iou(altcanton_execution::testing::vet_fixtures(altcanton_validation::testing::keyed(
        Topology::parse("alice=alice-node,bob=bob-node").unwrap())), &["alice-node", "bob-node"]);
    BTreeMap::from([(dom("a"), t.clone()), (dom("b"), t)])
}

/// bob-node never held the contract here, as when the assignment overtakes its
/// unassignment, and the contract was on `a` at counter 0.
fn judge(env: &ReassignmentEnvelope, state: &ReassignmentState)
    -> (ApplyState, Option<altcanton_validation::ConfirmationResponse>)
{
    let mut s = ApplyState::new();
    let hosted = BTreeSet::from([p("bob")]);
    let answer = s.on_reassignment("bob-node", &dom("b"), 0, "alice-node", Some(u64::MAX), &maps(), env, &hosted,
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
    s.on_reassignment("bob-node", &dom("b"), 0, "alice-node", Some(u64::MAX), &maps(), &env, &hosted,
        &ReassignmentState::unknown(), Some(&[]));
    let pending = s.pending(&dom("b"), &root_hash_of(&env)).expect("a pending entry");
    assert_eq!(pending.reassignment, None);
    assert_eq!(pending.discarded[0].code, altcanton_validation::ReasonCode::UndeclaredConsumption);

    // Declared, it is judged as before.
    let mut s = ApplyState::new();
    let declared = [altcanton_validation::reassignment_nullifier(&env.view)];
    s.on_reassignment("bob-node", &dom("b"), 0, "alice-node", Some(u64::MAX), &maps(), &env, &hosted,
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
    // The rule is the delivering domain's: alice on a second host on `a`
    // alone leaves it unchanged.
    let mut two = maps();
    two.insert(dom("a"), altcanton_validation::testing::keyed(
        Topology::parse("alice=mallory-node,bob=bob-node").unwrap()));
    let mut s2 = ApplyState::new();
    s2.on_reassignment("bob-node", &dom("b"), 0, "alice-node", Some(u64::MAX), &two, &env, &BTreeSet::from([p("bob")]),
        &ReassignmentState::unknown(), None);
    assert_eq!(s2.pending(&dom("b"), &root_hash_of(&env)).unwrap().rules[&p("alice")].confirmers,
        BTreeSet::from(["alice-node".to_string()]), "read from b, the delivering domain");
    let vh = altcanton_validation::reassignment::view_hash(&env.view);
    let verdict = |host: &str| altcanton_validation::Verdict { signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]),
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

/// **Piece 6, H11: a host approves only for the parties it hosts on both
/// domains.** p3 hosts bob on both, so it is reassigning, and alice on `a`
/// alone, so its approve of this unassignment on `a` speaks for bob's
/// reassignment, never for alice: it abstains for her, and the mediator cannot
/// count p3 towards alice's threshold. The sabotage row that answers every
/// hosted party alike reddens this.
#[test]
fn a_host_on_one_side_abstains_for_that_party_even_when_reassigning_for_another() {
    use altcanton_model::topology::{Mapping, Permission::{Confirmation as C, Submission as S}};
    let hosting = |party: &str, hosts: &[(&str, altcanton_model::topology::Permission)]| Mapping::Hosting {
        party: p(party), threshold: 1, hosts: hosts.iter().map(|(h, q)| (h.to_string(), *q)).collect() };
    let keyed = altcanton_validation::testing::keyed;
    let maps = BTreeMap::from([
        (dom("a"), vet_iou(keyed(Topology::from_hostings([hosting("alice", &[("alice-node", S), ("p3", C)]),
            hosting("bob", &[("p3", S)])])), &["alice-node", "p3"])),
        (dom("b"), vet_iou(keyed(Topology::from_hostings([hosting("alice", &[("alice-node", S)]),
            hosting("bob", &[("p3", S)])])), &["alice-node", "p3"])),
    ]);
    let mut env = unsigned(1);
    env.view.kind = ReassignmentKind::Unassign { target_topology_seq: 0 };
    env.request_signature = altcanton_validation::signature::sign(
        &altcanton_validation::testing::member_key("alice-node"),
        &altcanton_validation::signature::request_hash(&dom("a"), &root_hash_of(&env)));
    let state = ReassignmentState { status: ContractStatus::Active, domain: Some(dom("a")), counter: 0,
        stored: Some(contract()), unassignment_id: None };
    let mut s = ApplyState::new();
    let answer = s.on_reassignment("p3", &dom("a"), 0, "alice-node", Some(u64::MAX), &maps, &env,
        &BTreeSet::from([p("alice"), p("bob")]), &state, None).expect("p3 confirms for alice");
    let alice: Vec<_> = answer.views.iter().filter(|v| v.parties.contains(&p("alice"))).collect();
    assert_eq!(alice.len(), 1, "{:?}", answer.views);
    assert!(!alice[0].approve, "p3 does not host alice on b: {:?}", alice[0]);
    assert!(alice[0].reason.as_ref().is_some_and(|r| r.code.is_abstain()), "{:?}", alice[0]);
    assert!(s.pending(&dom("a"), &root_hash_of(&env)).unwrap().reassignment.is_some(),
        "p3 judged the half sound, so it keeps it to apply");
}
