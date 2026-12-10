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
        package: IOU,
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

/// The package `contract()` records.
const IOU: altcanton_model::PackageId = altcanton_model::PackageId([7; 32]);

/// `t` with every participant these tests name vetting `contract()`'s package as `iou`
/// (issue #256), so only a test that leaves a vetting out meets the target's check.
fn vetted(t: Topology) -> Topology {
    ["p1", "p2", "p3", "p4", "p9"].into_iter().fold(t, |t, host|
        t.with_vetting(host, "iou", IOU, altcanton_model::schema::Version::parse("1.0.0").unwrap(), altcanton_model::SourceId([1; 32])))
}

fn maps(a: &str, b: &str) -> BTreeMap<DomainId, Topology> {
    BTreeMap::from([
        (dom("a"), vetted(Topology::parse(a).unwrap())),
        (dom("b"), vetted(Topology::parse(b).unwrap())),
    ])
}

fn both() -> BTreeMap<DomainId, Topology> {
    maps("alice=p1,bob=p1,carol=p2", "alice=p1,bob=p1,carol=p2")
}

fn unassign(counter: u64) -> ReassignmentEnvelope {
    let c = contract();
    let (informees, threshold) = stakeholder_informees(&c);
    ReassignmentEnvelope {
        request_signature: altcanton_model::Signature::unsigned(), party_signatures: Vec::new(),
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
    Judge { node, delivering, seq: 9, sender: "p1", target_seen: Some(9), maps, locks }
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
    let m = BTreeMap::from([(dom("a"), vetted(Topology::parse("alice=p1,bob=p1").unwrap()))]);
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
    locks.take(Hash([9; 32]), &dom("a"), vec![c1()]).unwrap();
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

/// Issue #419: the same, while this node still holds the unassignment's lock on
/// the source, because it has answered the unassignment and not yet applied its
/// verdict. A lock belongs to its own domain, so the assignment on `b` abstains
/// and is retried, rather than being rejected as a conflict. A lock on `b` itself
/// is still one.
#[test]
fn an_assignment_while_its_unassignment_is_in_flight_here_abstains() {
    let env = assign(1, 5);
    let (a, b, m) = (dom("a"), dom("b"), both());
    let mut locks = LockRegistry::new();
    locks.take(Hash([9; 32]), &a, vec![c1()]).unwrap();
    let got = check_reassignment(&env, root_hash_of(&env), &judge("p1", &b, &m, &locks),
        &held(ContractStatus::Active, "a", 0));
    assert_eq!(code(got), Some(ReasonCode::UnassignmentUnknown));
    let mut on_b = LockRegistry::new();
    on_b.take(Hash([9; 32]), &b, vec![c1()]).unwrap();
    let got = check_reassignment(&env, root_hash_of(&env), &judge("p1", &b, &m, &on_b),
        &held(ContractStatus::Active, "a", 0));
    assert_eq!(code(got), Some(ReasonCode::Conflict));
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
    fn carol() -> PartyId { PartyId::with_fingerprint("carol", &altcanton_validation::signature::public_key(&carol_key())) }

    /// p1, keyed, hosts alice (local) and carol (external), from 1.
    fn topo() -> Topology {
        let mut t = Topology::parse("alice=p1").unwrap().with_member_keys(|_| altcanton_validation::signature::public_key(&p1()));
        for mapping in [Mapping::PartyKey { party: carol(), keys: altcanton_model::topology::PartyKeys::single(altcanton_validation::signature::public_key(&carol_key())) },
            Mapping::single_host(carol(), "p1")]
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
        env.party_signatures = party.into_iter().map(|k| sign(k, &party_hash(domain, &root))).collect();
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
            ("not its own", signed(unassign(1), carol(), &a, Some(&p1()))),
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

    /// The crypto agility design's AC4 (A4b): carol as a hybrid, two keys at threshold 2,
    /// cannot unassign with one of her keys' signatures, and can with both.
    #[test]
    fn a_hybrid_partys_unassignment_signed_by_one_of_its_two_keys_is_refused() {
        use altcanton_model::topology::PartyKeys;
        let a = dom("a");
        let second = key(4);
        let mut t = topo();
        t.fold_unchecked(1, TopologyTransaction { op: Op::Replace, serial: 2, mapping: Mapping::PartyKey {
            party: carol(), keys: PartyKeys { threshold: 2, keys: [altcanton_validation::signature::public_key(&carol_key()),
                altcanton_validation::signature::public_key(&second)].into() } } });
        let (mut env, root) = signed(unassign(1), carol(), &a, Some(&carol_key()));
        let r = check_reassignment_signatures(&env, root, "p1", &a, &t, 9).unwrap_err();
        assert!(r.detail.contains("signed with 1 of its keys, and its threshold is 2"), "{r}");
        env.party_signatures.push(sign(&second, &party_hash(&a, &root)));
        check_reassignment_signatures(&env, root, "p1", &a, &t, 9).unwrap();
    }

    /// #285 stage B, AC4 with real keys of both schemes: carol as an Ed25519 + ML-DSA-65
    /// hybrid at threshold 2, folded through the fold once the domain accepts both, cannot
    /// unassign with either key's signature alone, and can with both.
    #[test]
    fn an_ed25519_and_ml_dsa_65_hybrids_unassignment_needs_both_keys() {
        use altcanton_model::topology::{PartyKeys, DEFAULT_LEDGER_TIME_TOLERANCE_MICROS,
            DEFAULT_RECONCILIATION_INTERVAL_SECS};
        use altcanton_model::SigningScheme;
        let a = dom("a");
        let lattice = altcanton_validation::signature::SigningKey::ml_dsa_65(&[44; 32]);
        let mut t = topo();
        t.fold(1, TopologyTransaction { op: Op::Replace, serial: 1, mapping: Mapping::DomainParameters {
            ledger_time_tolerance_micros: DEFAULT_LEDGER_TIME_TOLERANCE_MICROS,
            reconciliation_interval_secs: DEFAULT_RECONCILIATION_INTERVAL_SECS,
            signing_schemes: [SigningScheme::Ed25519, SigningScheme::MlDsa65].into() } }).unwrap();
        t.fold(2, TopologyTransaction { op: Op::Replace, serial: 2, mapping: Mapping::PartyKey {
            party: carol(), keys: PartyKeys { threshold: 2, keys: [carol_key().public_key().clone(),
                lattice.public_key().clone()].into() } } }).unwrap();
        let (mut env, root) = signed(unassign(1), carol(), &a, Some(&carol_key()));
        let lattice_sig = sign(&lattice, &party_hash(&a, &root));
        let r = check_reassignment_signatures(&env, root, "p1", &a, &t, 9).unwrap_err();
        assert!(r.detail.contains("signed with 1 of its keys, and its threshold is 2"), "{r}");
        let ed_sig = env.party_signatures.clone();
        env.party_signatures = vec![lattice_sig.clone()];
        let r = check_reassignment_signatures(&env, root, "p1", &a, &t, 9).unwrap_err();
        assert!(r.detail.contains("signed with 1 of its keys, and its threshold is 2"), "{r}");
        env.party_signatures = ed_sig.into_iter().chain([lattice_sig]).collect();
        check_reassignment_signatures(&env, root, "p1", &a, &t, 9).unwrap();
    }

    /// The crypto agility design, A3: an unassignment checks the external submitter's key,
    /// and the sender's, against the schemes the domain accepts at its sequence. Folded
    /// unchecked, because no domain whose keys can sign reaches these states before
    /// stages A4a and B.
    #[test]
    fn a_reassignment_signed_under_an_unaccepted_scheme_is_refused() {
        use altcanton_model::topology::{DEFAULT_LEDGER_TIME_TOLERANCE_MICROS, DEFAULT_RECONCILIATION_INTERVAL_SECS};
        use altcanton_model::{PublicKey, SigningScheme};
        let a = dom("a");
        let (env, root) = signed(unassign(1), carol(), &a, Some(&carol_key()));
        let mut t = topo();
        let ml_dsa = PublicKey::new(SigningScheme::MlDsa65, vec![7; SigningScheme::MlDsa65.key_len()]).unwrap();
        t.fold_unchecked(1, TopologyTransaction { op: Op::Replace, serial: 2,
            mapping: Mapping::PartyKey { party: carol(), keys: altcanton_model::topology::PartyKeys::single(ml_dsa) } });
        let r = check_reassignment_signatures(&env, root, "p1", &a, &t, 9).unwrap_err();
        assert!(r.detail.contains("is ml-dsa-65, which the domain does not accept"), "{r}");

        let mut t = topo();
        t.fold_unchecked(1, TopologyTransaction { op: Op::Replace, serial: 1, mapping: Mapping::DomainParameters {
            ledger_time_tolerance_micros: DEFAULT_LEDGER_TIME_TOLERANCE_MICROS,
            reconciliation_interval_secs: DEFAULT_RECONCILIATION_INTERVAL_SECS,
            signing_schemes: [SigningScheme::MlDsa65].into() } });
        check_reassignment_signatures(&env, root, "p1", &a, &t, 1).unwrap();
        let r = check_reassignment_signatures(&env, root, "p1", &a, &t, 2).unwrap_err();
        assert!(r.detail.contains("sender p1's key is ed25519, which the domain does not accept"), "{r}");
    }
}

// ---------------------------------------------------------------------------
// Piece 6, H11: Canton's reassigning participants.
// ---------------------------------------------------------------------------

use altcanton_model::topology::{Mapping, Permission};
use altcanton_validation::reassignment::check_reassigning_participants;
use Permission::{Confirmation as C, Observation as O};

fn hosting(party: &str, threshold: u32, hosts: &[(&str, Permission)]) -> Mapping {
    Mapping::Hosting { party: p(party), threshold,
        hosts: hosts.iter().map(|(h, perm)| (h.to_string(), *perm)).collect() }
}

/// alice at 2-of-3 on domain `a`, over p1, p2 and p3, and on domain `b` under
/// `on_b`; bob on p1 alone on both, which submits for him. A local party at
/// threshold 2 cannot submit (H5), so bob, a stakeholder, submits here.
fn multi(on_b: Mapping) -> BTreeMap<DomainId, Topology> {
    let bob = || Mapping::single_host(p("bob"), "p1");
    BTreeMap::from([
        (dom("a"), vetted(Topology::from_hostings([hosting("alice", 2, &[("p1", C), ("p2", C), ("p3", C)]), bob()]))),
        (dom("b"), vetted(Topology::from_hostings([on_b, bob()]))),
    ])
}

fn counted(m: &BTreeMap<DomainId, Topology>) -> Result<(), &'static str> {
    let (informees, _) = stakeholder_informees(&contract());
    check_reassigning_participants(&informees, (&m[&dom("a")], 9), (&m[&dom("b")], 4))
}

/// **A 2-of-3 signatory with two confirming hosts on both domains reassigns**,
/// and p3, on the source alone, is no reassigning participant. One host short
/// is refused, and so is a host that only observes on one side: the boundary is
/// `t` confirming hosts on each domain. The sabotage row that flips the
/// comparison reddens the boundary.
#[test]
fn a_signatory_needs_its_threshold_of_confirming_hosts_on_both_domains() {
    assert_eq!(counted(&multi(hosting("alice", 2, &[("p1", C), ("p2", C)]))), Ok(()));
    assert!(counted(&multi(hosting("alice", 1, &[("p1", C)]))).is_err(), "one host on both domains");
    // Each side counts its own permissions: p2 observes on the target, so the
    // target's threshold of 2 sees one confirming host on both domains.
    assert!(counted(&multi(hosting("alice", 2, &[("p1", C), ("p2", O), ("p4", C)]))).is_err(),
        "one confirming reassigning host on the target, at threshold 2");
    assert_eq!(counted(&multi(hosting("alice", 1, &[("p1", C), ("p2", O)]))), Ok(()),
        "the target's threshold of 1 is met by p1, the source's 2 by p1 and p2");
    // At target threshold 1 and source threshold 2, p1 and p2 on both still
    // reach 2 on the source.
    assert_eq!(counted(&multi(hosting("alice", 1, &[("p1", C), ("p2", C), ("p4", C)]))), Ok(()));
}

/// An observer stakeholder needs one host on both domains, and no threshold.
#[test]
fn an_observer_needs_one_host_on_both_domains() {
    let mut m = multi(hosting("alice", 2, &[("p1", C), ("p2", C)]));
    m.insert(dom("b"), vetted(Topology::from_hostings([hosting("alice", 2, &[("p1", C), ("p2", C)]),
        hosting("bob", 1, &[("p9", O)])])));
    assert!(counted(&m).is_err(), "bob's hosts on the two domains do not meet");
}

/// **Through `check_reassignment`: a co-host of a multi-host signatory is
/// reassigning**, and judges, while a host on one side only abstains.
#[test]
fn every_host_on_both_domains_judges_a_multi_host_reassignment() {
    let by_bob = || ReassignmentEnvelope { submitter: p("bob"), ..unassign(1) };
    let m = multi(hosting("alice", 2, &[("p1", C), ("p2", C)]));
    for node in ["p1", "p2"] {
        assert_eq!(check(&by_bob(), node, "a", &m, &held(ContractStatus::Active, "a", 0)), None, "{node}");
    }
    assert_eq!(check(&by_bob(), "p3", "a", &m, &held(ContractStatus::Active, "a", 0)),
        Some(ReasonCode::NotReassigning));
    let short = multi(hosting("alice", 1, &[("p1", C)]));
    assert_eq!(check(&by_bob(), "p1", "a", &short, &held(ContractStatus::Active, "a", 0)),
        Some(ReasonCode::NotReassigning));
    // H5: alice at threshold 2 has no submitting host, so p1 cannot submit for
    // her, where before piece 6 her one host could.
    assert_eq!(check(&unassign(1), "p1", "a", &m, &held(ContractStatus::Active, "a", 0)),
        Some(ReasonCode::Reassignment));
}

// ---------------------------------------------------------------------------
// Issue #256: the target's vettings.
// ---------------------------------------------------------------------------

/// Both domains as `both()` holds them, with the target's vettings cut to `hosts`, and
/// `iou` vetted there as `module`.
fn target_vetting(hosts: &[&str], module: &str) -> BTreeMap<DomainId, Topology> {
    let mut m = both();
    let b = hosts.iter().fold(Topology::parse("alice=p1,bob=p1,carol=p2").unwrap(), |t, host|
        t.with_vetting(host, module, IOU, altcanton_model::schema::Version::parse("1.0.0").unwrap(), altcanton_model::SourceId([1; 32])));
    m.insert(dom("b"), b);
    m
}

/// **A reassigning participant rejects an unassignment to a domain where a stakeholder's
/// host has not vetted the contract's package**, Canton's
/// `ReassigningParticipantUnassignmentValidator.checkTargetPackagesVetted`. A rejection,
/// not an abstain. The source's vettings do not count, and neither does the package vetted
/// under another module's name. The control, p1 vetting it on the target, approves, and so
/// does a host of no stakeholder vetting nothing (carol's p2).
#[test]
fn an_unassignment_to_a_domain_whose_hosts_never_vetted_the_package_is_rejected() {
    let state = held(ContractStatus::Active, "a", 0);
    assert_eq!(check(&unassign(1), "p1", "a", &target_vetting(&[], "iou"), &state),
        Some(ReasonCode::UnvettedPackage));
    assert_eq!(check(&unassign(1), "p1", "a", &target_vetting(&["p1"], "token"), &state),
        Some(ReasonCode::UnvettedPackage), "vetted under another module's name");
    assert_eq!(check(&unassign(1), "p1", "a", &target_vetting(&["p1"], "iou"), &state), None);
}

/// **Every host of every stakeholder on the target must vet it, an observer's
/// included.** bob, the observer, has a second host p9 on the target, which vetted
/// nothing; p1, reassigning, still rejects. The check reads the target at the sequence
/// the unassignment names, so a vetting that lands after it does not count.
#[test]
fn an_observers_host_on_the_target_must_have_vetted_the_package_too() {
    let state = held(ContractStatus::Active, "a", 0);
    let bob_on_p9 = |t: Topology| t.with_vetting("p1", "iou", IOU, altcanton_model::schema::Version::parse("1.0.0").unwrap(), altcanton_model::SourceId([1; 32]));
    let mut m = both();
    m.insert(dom("b"), bob_on_p9(Topology::from_hostings([Mapping::single_host(p("alice"), "p1"),
        hosting("bob", 1, &[("p1", C), ("p9", O)])])));
    assert_eq!(check(&unassign(1), "p1", "a", &m, &state), Some(ReasonCode::UnvettedPackage));
    m.insert(dom("b"), vetted(Topology::from_hostings([Mapping::single_host(p("alice"), "p1"),
        hosting("bob", 1, &[("p1", C), ("p9", O)])])));
    assert_eq!(check(&unassign(1), "p1", "a", &m, &state), None, "the control, p9 vetting it");
}

/// **An assignment's recipient checks the target at the assignment's own sequence**,
/// Canton's `AssignmentValidation.checkTargetPackagesVetted`: a vetting removed between
/// the two halves is caught here.
#[test]
fn an_assignment_to_a_domain_whose_hosts_never_vetted_the_package_is_rejected() {
    assert_eq!(check(&assign(1, 5), "p1", "b", &target_vetting(&[], "iou"), &in_transit(5)),
        Some(ReasonCode::UnvettedPackage));
    assert_eq!(check(&assign(1, 5), "p1", "b", &target_vetting(&["p1"], "iou"), &in_transit(5)), None);
}

/// **The sequence each half reads.** The unassignment reads the target at the sequence it
/// names (4), and the assignment at its own (`judge`'s 9). A vetting folded at sequence 5
/// takes effect from 6: absent for the first, present for the second.
#[test]
fn the_target_is_read_at_the_sequence_each_half_names() {
    use altcanton_model::topology::{Op, TopologyTransaction};
    let mut b = Topology::parse("alice=p1,bob=p1,carol=p2").unwrap();
    b.fold(5, TopologyTransaction { op: Op::Replace, serial: 1, mapping: Mapping::VettedPackage {
        participant: "p1".into(), module: "iou".into(), package: IOU, version: altcanton_model::schema::Version::parse("1.0.0").unwrap(),
        source: altcanton_model::SourceId([1; 32]) } }).unwrap();
    let mut m = both();
    m.insert(dom("b"), b);
    assert_eq!(check(&unassign(1), "p1", "a", &m, &held(ContractStatus::Active, "a", 0)),
        Some(ReasonCode::UnvettedPackage), "the unassignment names sequence 4");
    assert_eq!(check(&assign(1, 5), "p1", "b", &m, &in_transit(5)), None,
        "the assignment is delivered at sequence 9");
}

/// **A participant that has not read the target up to the sequence an unassignment names
/// abstains rather than judge an older topology** (found by independent review). The
/// unassignment names 4, so the map there holds every fold through 3: having read 3 is
/// enough, and 2 is behind. With nothing vetted on the target, the first rejects and the
/// second abstains. An assignment is judged at its own delivery, so it never lags.
#[test]
fn a_participant_behind_the_targets_named_sequence_abstains() {
    let m = target_vetting(&[], "iou");
    let state = held(ContractStatus::Active, "a", 0);
    let locks = LockRegistry::new();
    let a = dom("a");
    let judged = |seen: Option<u64>| code(check_reassignment(&unassign(1), root_hash_of(&unassign(1)),
        &Judge { target_seen: seen, ..judge("p1", &a, &m, &locks) }, &state));
    assert_eq!(judged(Some(3)), Some(ReasonCode::UnvettedPackage));
    assert_eq!(judged(Some(2)), Some(ReasonCode::NotReassigning));
    assert_eq!(judged(None), Some(ReasonCode::NotReassigning), "read nothing on the target");
}

// ---------------------------------------------------------------------------
// Issue #280: the source's vettings.
// ---------------------------------------------------------------------------

/// alice on p1 on both domains; bob, the observer, on p1 on both and on p3 on the source
/// alone. The target vets everything, and the source as `vet` says.
fn bob_also_on_p3(vet: bool) -> BTreeMap<DomainId, Topology> {
    let a = Topology::from_hostings([Mapping::single_host(p("alice"), "p1"),
        hosting("bob", 1, &[("p1", C), ("p3", O)])]);
    BTreeMap::from([(dom("a"), if vet { vetted(a) } else { a }),
        (dom("b"), vetted(Topology::parse("alice=p1,bob=p1").unwrap()))])
}

/// **Every recipient of an unassignment rejects it when a stakeholder's host on the source
/// has not vetted the contract's package**, Canton's
/// `UnassignmentValidation.checkSourcePackagesVetted`, before the voting split: p1,
/// reassigning, and p3, which hosts bob on the source alone and would otherwise abstain.
/// A rejection, not an abstain. The control, the source vetting it, approves at p1 and
/// abstains at p3.
#[test]
fn every_recipient_rejects_an_unassignment_whose_source_no_longer_vets_the_package() {
    let state = held(ContractStatus::Active, "a", 0);
    assert_eq!(check(&unassign(1), "p1", "a", &bob_also_on_p3(false), &state), Some(ReasonCode::UnvettedPackage));
    assert_eq!(check(&unassign(1), "p3", "a", &bob_also_on_p3(false), &state), Some(ReasonCode::UnvettedPackage),
        "a recipient that is not reassigning");
    assert_eq!(check(&unassign(1), "p1", "a", &bob_also_on_p3(true), &state), None);
    assert_eq!(check(&unassign(1), "p3", "a", &bob_also_on_p3(true), &state), Some(ReasonCode::NotReassigning));
}

/// **The source is read at the unassignment's own sequence** (`judge`'s 9). A vetting
/// folded at 8 takes effect from 9 and counts; one folded at 9 takes effect from 10 and
/// does not. An assignment does not read the source's vettings at all.
#[test]
fn the_source_is_read_at_the_unassignments_own_sequence() {
    use altcanton_model::topology::{Op, TopologyTransaction};
    let state = held(ContractStatus::Active, "a", 0);
    let folded_at = |seq: u64| {
        let mut a = Topology::parse("alice=p1,bob=p1,carol=p2").unwrap();
        a.fold(seq, TopologyTransaction { op: Op::Replace, serial: 1, mapping: Mapping::VettedPackage {
            participant: "p1".into(), module: "iou".into(), package: IOU, version: altcanton_model::schema::Version::parse("1.0.0").unwrap(),
            source: altcanton_model::SourceId([1; 32]) } }).unwrap();
        let mut m = both();
        m.insert(dom("a"), a);
        m
    };
    assert_eq!(check(&unassign(1), "p1", "a", &folded_at(8), &state), None);
    assert_eq!(check(&unassign(1), "p1", "a", &folded_at(9), &state), Some(ReasonCode::UnvettedPackage));
    let mut m = both();
    m.insert(dom("a"), Topology::parse("alice=p1,bob=p1,carol=p2").unwrap());
    assert_eq!(check(&assign(1, 5), "p1", "b", &m, &in_transit(5)), None);
}
