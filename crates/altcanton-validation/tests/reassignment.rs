//! Piece 2c's recipient checks and hashes, over a pure store state.
//!
//! The fixture: alice (signatory) and bob (observer) are hosted by `p1` on both
//! domains, so `p1` is reassigning. `p2` hosts carol, who is no stakeholder.

use altcanton_model::{fm, CodeRef, ContractId, DomainId, PartyId, Seed, Topology};
use altcanton_validation::hash::view_hash_from_parts;
use altcanton_validation::reassignment::{check_reassignment, core_hash, field_hashes,
    informee_tree, reassignment_id, root_hash_of, stakeholder_informees, view_hash, Judge,
    ReassignmentEnvelope, ReassignmentKind, ReassignmentState, ReassignmentView};
use altcanton_validation::{ContractStatus, Hash, InputContract, LockRegistry, ReasonCode};
use std::collections::BTreeMap;

fn p(s: &str) -> PartyId { PartyId(s.into()) }
fn dom(s: &str) -> DomainId { DomainId::new(s).unwrap() }

/// An authentic contract: its id derives from its salt, creation time and fields.
fn contract() -> InputContract {
    let mut c = InputContract { salt: altcanton_model::Salt([3; 32]), created_at: 1_764_000_123_456_789,
        package: altcanton_model::PackageId([7; 32]),
        contract_id: ContractId(String::new()),
        code_ref: CodeRef::new("iou", "Iou"),
        signatories: vec![p("alice")],
        observers: vec![p("bob")],
        arguments: fm!{"amount" => 7i64},
    };
    c.contract_id = c.derived_id();
    c
}

fn c1() -> ContractId { contract().contract_id }

fn maps(a: &str, b: &str) -> BTreeMap<DomainId, Topology> {
    BTreeMap::from([
        (dom("a"), Topology::parse(a).unwrap()),
        (dom("b"), Topology::parse(b).unwrap()),
    ])
}

fn both() -> BTreeMap<DomainId, Topology> {
    maps("alice=p1,bob=p1,carol=p2", "alice=p1,bob=p1,carol=p2")
}

fn unassign(counter: u64) -> ReassignmentEnvelope {
    let c = contract();
    let (informees, threshold) = stakeholder_informees(&c);
    ReassignmentEnvelope {
        request_signature: [0; 64], party_signature: None,
        submitter: p("alice"),
        view: ReassignmentView {
            seed: Seed([3; 32]),
            kind: ReassignmentKind::Unassign { target_topology_seq: 4 },
            contract: c, counter, source: dom("a"), target: dom("b"), informees, threshold,
        },
    }
}

fn assign(counter: u64, unassignment_seq: u64) -> ReassignmentEnvelope {
    let mut env = unassign(counter);
    env.view.kind = ReassignmentKind::Assign {
        unassignment_seq,
        reassignment_id: reassignment_id(&dom("a"), &dom("b"), unassignment_seq,
            &c1(), counter),
    };
    env
}

fn held(status: ContractStatus, domain: &str, counter: u64) -> ReassignmentState {
    ReassignmentState { status, domain: Some(dom(domain)), counter, stored: Some(contract()),
        unassignment_id: None }
}

fn judge<'a>(node: &'a str, delivering: &'a DomainId, maps: &'a BTreeMap<DomainId, Topology>,
    locks: &'a LockRegistry) -> Judge<'a>
{
    Judge { node, delivering, seq: 9, sender: "p1", maps, locks }
}

fn code(r: Result<(), altcanton_validation::ViewRejection>) -> Option<ReasonCode> {
    r.err().map(|e| e.code)
}

fn check(env: &ReassignmentEnvelope, node: &str, delivering: &str,
    maps: &BTreeMap<DomainId, Topology>, state: &ReassignmentState) -> Option<ReasonCode>
{
    let locks = LockRegistry::new();
    let d = dom(delivering);
    code(check_reassignment(env, root_hash_of(env), &judge(node, &d, maps, &locks), state))
}

#[test]
fn a_reassigning_holder_approves_an_unassignment() {
    assert_eq!(check(&unassign(1), "p1", "a", &both(), &held(ContractStatus::Active, "a", 0)), None);
}

/// The counter boundary, both sides. The stored counter must be exactly one
/// below the declared one: equal is a replayed move, two below skips one.
#[test]
fn an_unassignment_whose_counter_is_not_the_next_is_rejected() {
    let state = held(ContractStatus::Active, "a", 1);
    assert_eq!(check(&unassign(1), "p1", "a", &both(), &state), Some(ReasonCode::Reassignment));
    assert_eq!(check(&unassign(3), "p1", "a", &both(), &state), Some(ReasonCode::Reassignment));
    assert_eq!(check(&unassign(2), "p1", "a", &both(), &state), None);
}

#[test]
fn an_unassignment_delivered_on_its_target_is_the_wrong_domain() {
    assert_eq!(check(&unassign(1), "p1", "b", &both(), &held(ContractStatus::Active, "a", 0)),
        Some(ReasonCode::WrongDomain));
}

#[test]
fn an_unassignment_of_a_contract_sitting_elsewhere_is_the_wrong_domain() {
    assert_eq!(check(&unassign(1), "p1", "a", &both(), &held(ContractStatus::Active, "b", 0)),
        Some(ReasonCode::WrongDomain));
}

#[test]
fn an_unassignment_of_a_contract_already_in_transit_is_rejected() {
    let state = held(ContractStatus::ReassignedAway { target: dom("b"), counter: 1 }, "a", 1);
    assert_eq!(check(&unassign(2), "p1", "a", &both(), &state), Some(ReasonCode::Reassignment));
}

/// A participant that hosts the signatory on the source only cannot judge the
/// target side, so it abstains.
#[test]
fn a_participant_hosting_a_stakeholder_on_one_side_only_abstains() {
    let m = maps("alice=p1,bob=p1", "alice=p3,bob=p3");
    let got = check(&unassign(1), "p1", "a", &m, &held(ContractStatus::Active, "a", 0));
    assert_eq!(got, Some(ReasonCode::NotReassigning));
    assert!(got.unwrap().is_abstain());
}

/// A node that reads only the source cannot be reassigning.
#[test]
fn a_participant_reading_one_domain_abstains() {
    let m = BTreeMap::from([(dom("a"), Topology::parse("alice=p1,bob=p1").unwrap())]);
    assert_eq!(check(&unassign(1), "p1", "a", &m, &held(ContractStatus::Active, "a", 0)),
        Some(ReasonCode::NotReassigning));
}

/// p1 hosts alice on both sides, so it is reassigning, but bob moves host
/// between the domains and so has no reassigning participant.
#[test]
fn a_stakeholder_without_a_reassigning_participant_draws_an_abstain() {
    let m = maps("alice=p1,bob=p1", "alice=p1,bob=p2");
    assert_eq!(check(&unassign(1), "p1", "a", &m, &held(ContractStatus::Active, "a", 0)),
        Some(ReasonCode::NotReassigning));
}

/// A source-side fault is a reject even from a non-reassigning participant:
/// the common checks run before the voting rule.
#[test]
fn a_non_reassigning_participant_still_rejects_what_it_can_judge() {
    let m = maps("alice=p1,bob=p1", "alice=p3,bob=p3");
    assert_eq!(check(&unassign(5), "p1", "a", &m, &held(ContractStatus::Active, "a", 0)),
        Some(ReasonCode::Reassignment));
}

#[test]
fn informees_other_than_the_stakeholders_are_refused() {
    let mut env = unassign(1);
    env.view.threshold = 2;
    assert_eq!(check(&env, "p1", "a", &both(), &held(ContractStatus::Active, "a", 0)),
        Some(ReasonCode::Informees));
}

#[test]
fn a_submitter_the_map_places_on_another_participant_is_refused() {
    let m = maps("alice=p2,bob=p1", "alice=p2,bob=p1");
    assert_eq!(check(&unassign(1), "p1", "a", &m, &held(ContractStatus::Active, "a", 0)),
        Some(ReasonCode::Reassignment));
}

/// L4: a carried copy whose fields were changed under its id no longer derives that id,
/// and every recipient refuses it, holder or not.
#[test]
fn a_carried_copy_changed_under_its_id_is_refused_by_every_recipient() {
    let mut env = unassign(1);
    env.view.contract.arguments = fm!{"amount" => 8i64};
    assert_eq!(check(&env, "p1", "a", &both(), &held(ContractStatus::Active, "a", 0)),
        Some(ReasonCode::ContractId));
    let unheld = ReassignmentState { stored: None, ..held(ContractStatus::Unknown, "a", 0) };
    assert_eq!(check(&env, "p1", "a", &both(), &unheld), Some(ReasonCode::ContractId));
    let mut env = unassign(1);
    env.view.contract.created_at -= 1;
    assert_eq!(check(&env, "p1", "a", &both(), &unheld), Some(ReasonCode::ContractId));
}

/// A holder compares the carried copy with its own, field by field. With ids
/// authenticated, only a holder whose own record disagrees with an authentic copy
/// reaches this: the copy is refused rather than trusted over the record.
#[test]
fn a_copy_that_differs_from_the_stored_one_is_refused() {
    let env = unassign(1);
    let mut state = held(ContractStatus::Active, "a", 0);
    state.stored.as_mut().unwrap().arguments = fm!{"amount" => 8i64};
    assert_eq!(check(&env, "p1", "a", &both(), &state), Some(ReasonCode::Reassignment));
}

/// Code identity: a stored copy that names another build of the contract is not the
/// carried contract. The comparison covers the package, and since T3 the salt and the
/// creation time too.
#[test]
fn a_copy_that_differs_only_in_its_package_is_refused() {
    let env = unassign(1);
    for change in [
        (|c: &mut InputContract| c.package = altcanton_model::PackageId([8; 32])) as fn(&mut InputContract),
        |c| c.salt = altcanton_model::Salt([4; 32]),
        |c| c.created_at += 1,
    ] {
        let mut state = held(ContractStatus::Active, "a", 0);
        change(state.stored.as_mut().unwrap());
        assert_eq!(check(&env, "p1", "a", &both(), &state), Some(ReasonCode::Reassignment));
    }
}

#[test]
fn a_contract_locked_by_another_request_is_a_conflict() {
    let env = unassign(1);
    let mut locks = LockRegistry::new();
    locks.take(Hash([9; 32]), vec![c1()]).unwrap();
    let d = dom("a");
    let m = both();
    let got = check_reassignment(&env, root_hash_of(&env), &judge("p1", &d, &m, &locks),
        &held(ContractStatus::Active, "a", 0));
    assert_eq!(code(got), Some(ReasonCode::Conflict));
}

// ---- The assignment ----

fn in_transit(unassignment_seq: u64) -> ReassignmentState {
    ReassignmentState {
        unassignment_id: Some(reassignment_id(&dom("a"), &dom("b"), unassignment_seq,
            &c1(), 1)),
        ..held(ContractStatus::ReassignedAway { target: dom("b"), counter: 1 }, "a", 1)
    }
}

#[test]
fn a_reassigning_participant_holding_the_unassignment_approves_the_assignment() {
    assert_eq!(check(&assign(1, 5), "p1", "b", &both(), &in_transit(5)), None);
}

#[test]
fn an_assignment_whose_id_does_not_recompute_is_rejected() {
    let mut env = assign(1, 5);
    env.view.kind = ReassignmentKind::Assign { unassignment_seq: 6,
        reassignment_id: reassignment_id(&dom("a"), &dom("b"), 5, &c1(), 1) };
    assert_eq!(check(&env, "p1", "b", &both(), &in_transit(5)), Some(ReasonCode::Reassignment));
}

/// The id recomputes, and it names another unassignment than the one stored.
#[test]
fn an_assignment_naming_another_unassignment_is_rejected() {
    assert_eq!(check(&assign(1, 6), "p1", "b", &both(), &in_transit(5)),
        Some(ReasonCode::Reassignment));
}

/// Domain B ran ahead of A here: the store still holds the contract active on
/// A at the counter before. That is honest traffic, so it abstains.
#[test]
fn an_assignment_ahead_of_its_unassignment_abstains() {
    let got = check(&assign(1, 5), "p1", "b", &both(), &held(ContractStatus::Active, "a", 0));
    assert_eq!(got, Some(ReasonCode::UnassignmentUnknown));
    assert!(got.unwrap().is_abstain());
    assert_eq!(check(&assign(1, 5), "p1", "b", &both(), &ReassignmentState::unknown()),
        Some(ReasonCode::UnassignmentUnknown));
}

/// The abstain covers exactly the counter before. A contract active on the
/// source at a later counter has moved on since, and one two or more behind
/// cannot be this assignment's: both reject, so neither can be retried.
#[test]
fn an_assignment_at_any_other_counter_than_the_next_is_rejected_not_abstained() {
    for (stored, sent) in [(2, 1), (1, 1), (0, 2)] {
        assert_eq!(check(&assign(sent, 5), "p1", "b", &both(),
            &held(ContractStatus::Active, "a", stored)), Some(ReasonCode::Reassignment),
            "stored counter {stored}, assignment's {sent}");
    }
}

#[test]
fn an_assignment_already_applied_is_rejected() {
    assert_eq!(check(&assign(1, 5), "p1", "b", &both(), &held(ContractStatus::Active, "b", 1)),
        Some(ReasonCode::Reassignment));
}

#[test]
fn an_assignment_delivered_on_its_source_is_the_wrong_domain() {
    assert_eq!(check(&assign(1, 5), "p1", "a", &both(), &in_transit(5)),
        Some(ReasonCode::WrongDomain));
}

// ---- The hashes ----

/// The mediator recomputes a view hash from the tree's six fields. A
/// reassignment's tree must pass that recomputation, or every one is refused as
/// `malformed_tree`.
#[test]
fn the_informee_tree_recomputes_to_the_envelopes_root() {
    let env = unassign(1);
    let tree = informee_tree(&env);
    let v = &tree.views[0];
    let recomputed = view_hash_from_parts(&altcanton_validation::FieldHashes {
        core: v.core_hash, inputs: v.inputs_hash,
        informees: altcanton_validation::informee_hash(&v.informees, v.threshold),
        anchors: v.anchors_hash,
    }, &v.subview_hashes);
    assert_eq!(recomputed, v.view_hash);
    assert_eq!(v.view_hash, view_hash(&env.view));
    assert_eq!(tree.root_hash, root_hash_of(&env));
    assert_eq!(field_hashes(&env.view).core, v.core_hash);
}

/// Every field of the core moves the core hash. The domains are among them,
/// which is R2.
#[test]
fn every_core_field_moves_the_core_hash() {
    let base = unassign(1).view;
    let mut variants = Vec::new();
    let mut v = base.clone(); v.seed = Seed([4; 32]); variants.push(("seed", v));
    let mut v = base.clone(); v.counter = 2; variants.push(("counter", v));
    let mut v = base.clone(); v.source = dom("c"); variants.push(("source", v));
    let mut v = base.clone(); v.target = dom("c"); variants.push(("target", v));
    let mut v = base.clone();
    v.kind = ReassignmentKind::Unassign { target_topology_seq: 5 };
    variants.push(("target_topology_seq", v));
    let mut v = base.clone();
    v.kind = ReassignmentKind::Assign { unassignment_seq: 4, reassignment_id: Hash([0; 32]) };
    variants.push(("kind", v));
    for (name, v) in variants {
        assert_ne!(core_hash(&v), core_hash(&base), "{name} does not move the core hash");
    }
}

#[test]
fn the_reassignment_id_moves_with_each_of_its_inputs() {
    let c = ContractId("c1".into());
    let base = reassignment_id(&dom("a"), &dom("b"), 5, &c, 1);
    assert_ne!(base, reassignment_id(&dom("b"), &dom("a"), 5, &c, 1));
    assert_ne!(base, reassignment_id(&dom("a"), &dom("b"), 6, &c, 1));
    assert_ne!(base, reassignment_id(&dom("a"), &dom("b"), 5, &ContractId("c2".into()), 1));
    assert_ne!(base, reassignment_id(&dom("a"), &dom("b"), 5, &c, 2));
}

mod signatures {
    //! Piece 5-3, K13: who signed a reassignment half.
    use super::*;
    use altcanton_model::topology::{Mapping, Op, TopologyTransaction};
    use altcanton_validation::reassignment::check_reassignment_signatures;
    use altcanton_validation::signature::{party_hash, request_hash, sign};
    use altcanton_validation::topology::SigningKey;

    fn key(seed: u8) -> SigningKey { SigningKey::from_bytes(&[seed; 32]) }
    fn p1() -> SigningKey { key(1) }
    fn carol_key() -> SigningKey { key(3) }
    fn carol() -> PartyId { PartyId::with_fingerprint("carol", &carol_key().verifying_key().to_bytes()) }

    /// p1, keyed, hosts alice (local) and carol (external), from 1.
    fn topo() -> Topology {
        let mut t = Topology::parse("alice=p1").unwrap().with_member_keys(|_| p1().verifying_key().to_bytes());
        for mapping in [Mapping::PartyKey { party: carol(), key: carol_key().verifying_key().to_bytes() },
            Mapping::Hosting { party: carol(), participant: "p1".into() }]
        {
            t.fold(0, TopologyTransaction { op: Op::Replace, serial: 1, mapping }).unwrap();
        }
        t
    }

    /// `env` from `submitter`, signed by p1 for `domain` and, when `party` names a key, by it.
    fn signed(mut env: ReassignmentEnvelope, submitter: PartyId, domain: &DomainId,
        party: Option<&SigningKey>) -> (ReassignmentEnvelope, Hash)
    {
        env.submitter = submitter;
        let root = root_hash_of(&env);
        env.request_signature = sign(&p1(), &request_hash(domain, &root));
        env.party_signature = party.map(|k| sign(k, &party_hash(domain, &root)));
        (env, root)
    }

    fn check(env: &ReassignmentEnvelope, root: Hash, domain: &DomainId) -> Result<(), String> {
        check_reassignment_signatures(env, root, "p1", domain, &topo(), 9).map_err(|r| {
            assert_eq!(r.code, ReasonCode::SubmitterAuthentication, "{r}");
            r.detail
        })
    }

    #[test]
    fn an_external_submitters_unassignment_passes_with_its_own_signature() {
        let (env, root) = signed(unassign(1), carol(), &dom("a"), Some(&carol_key()));
        check(&env, root, &dom("a")).unwrap();
        // A local submitter's needs only the participant's.
        let (env, root) = signed(unassign(1), p("alice"), &dom("a"), None);
        check(&env, root, &dom("a")).unwrap();
    }

    /// Each way K13's conditions fail, each with its own detail.
    #[test]
    fn a_reassignment_half_signed_by_the_wrong_keys_is_refused() {
        let a = dom("a");
        let cases = [
            ("did not sign the unassignment", signed(unassign(1), carol(), &a, None)),
            ("does not verify against its key", signed(unassign(1), carol(), &a, Some(&p1()))),
            ("only an external submitter's", signed(unassign(1), p("alice"), &a, Some(&p1()))),
            ("only an external submitter's", signed(assign(1, 4), carol(), &a, Some(&carol_key()))),
        ];
        for (why, (env, root)) in cases {
            let detail = check(&env, root, &a).unwrap_err();
            assert!(detail.contains(why), "{why}: {detail}");
        }
        // Both signatures bind the domain: signed for `b`, delivered on `a`.
        let (env, root) = signed(unassign(1), carol(), &dom("b"), Some(&carol_key()));
        assert!(check(&env, root, &a).unwrap_err().contains("request signature does not verify"));
        // The request signature is the participant's, and another key's fails.
        let (mut env, root) = signed(unassign(1), carol(), &a, Some(&carol_key()));
        env.request_signature = sign(&key(7), &request_hash(&a, &root));
        assert!(check(&env, root, &a).unwrap_err().contains("request signature does not verify"));
    }
}
