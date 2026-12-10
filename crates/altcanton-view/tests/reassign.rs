//! Piece 2c's store half against a real SurrealDB: the state a reassignment
//! writes, in both arrival orders, and a contract entering a store through its
//! assignment.

use altcanton_model::transaction::{Action, Create};
use altcanton_model::{fm, CodeRef, ContractId, DomainId, NonEmpty, PartyId, Seed};
use altcanton_validation::reassignment::{reassignment_id, stakeholder_informees,
    ReassignmentEnvelope, ReassignmentKind, ReassignmentView};
use altcanton_validation::{ContractStatus, Hash, InputContract, LedgerStore};
use altcanton_view::{apply_reassignment, apply_views, reassignment_state, record_skipped,
    ApplyOutcome, ParticipantStore};
use altcanton_store::testing::TestServer;


fn p(s: &str) -> PartyId { PartyId(s.into()) }
fn dom(s: &str) -> DomainId { DomainId::new(s).unwrap() }
fn cid() -> ContractId { ContractId("c1".into()) }

async fn start() -> (impl Sized, ParticipantStore) {
    let container = TestServer::start().await;
    let uri = container.database("store").await;
    let store = ParticipantStore::connect("p1", &uri).await.unwrap();
    store.bootstrap().await.unwrap();
    (container, store)
}

/// Its salt and creation time are not what a dropped field reads back as, so a writer
/// that loses either fails the comparisons below.
fn contract() -> InputContract {
    InputContract { salt: altcanton_model::Salt([3; 32]), created_at: 1_764_000_123_456_789, package: altcanton_model::PackageId([7; 32]),
        contract_id: cid(), code_ref: CodeRef::new("iou", "Iou"),
        signatories: vec![p("alice")], observers: vec![p("bob")],
        arguments: fm!{"amount" => 7i64},
    }
}

/// The contract, created on domain `a` at sequence 0.
async fn create_on_a(store: &ParticipantStore) {
    let c = contract();
    let create = Action::Create(Create { salt: c.salt, created_at: c.created_at, package: altcanton_model::PackageId([7; 32]),
        contract_id: c.contract_id, code_ref: c.code_ref,
        signatories: NonEmpty::one(p("alice")), observers: c.observers, arguments: c.arguments,
    });
    let out = apply_views(store, &dom("a"), 0, Hash([1; 32]), altcanton_view::Evidence::request(altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([7; 32]), [7; 64])), &[p("alice")], vec![create], 0, None, None)
        .await.unwrap();
    assert_eq!(out, ApplyOutcome::Applied);
    // The unassignment request's own sequence, which the apply loop records
    // before its verdict lands at 2.
    record_skipped(store, &dom("a"), 1, None, None).await.unwrap();
}

fn half(kind: ReassignmentKind) -> ReassignmentEnvelope {
    let c = contract();
    let (informees, threshold) = stakeholder_informees(&c);
    ReassignmentEnvelope {
        request_signature: altcanton_model::Signature::unsigned(), party_signatures: Vec::new(),
        submitter: p("alice"),
        view: ReassignmentView { seed: Seed([2; 32]), kind, contract: c, counter: 1,
            source: dom("a"), target: dom("b"), informees, threshold },
    }
}

fn unassign() -> ReassignmentEnvelope {
    half(ReassignmentKind::Unassign { target_topology_seq: 0 })
}

/// The unassignment was requested at sequence 1 on `a`.
fn assign() -> ReassignmentEnvelope {
    half(ReassignmentKind::Assign { unassignment_seq: 1,
        reassignment_id: reassignment_id(&dom("a"), &dom("b"), 1, &cid(), 1) })
}

#[tokio::test]
async fn a_contract_moves_through_transit_to_its_target() {
    let (_c, store) = start().await;
    create_on_a(&store).await;
    let before = reassignment_state(&store, &cid()).await.unwrap();
    assert_eq!((before.status.clone(), before.domain.clone(), before.counter),
        (ContractStatus::Active, Some(dom("a")), 0));
    assert_eq!(before.stored, Some(contract()));

    let out = apply_reassignment(&store, &dom("a"), 2, 1, Hash([2; 32]), &unassign(), None, None)
        .await.unwrap();
    assert_eq!(out, ApplyOutcome::Applied);
    let transit = reassignment_state(&store, &cid()).await.unwrap();
    assert_eq!(transit.status, ContractStatus::ReassignedAway { target: dom("b"), counter: 1 });
    assert_eq!(transit.counter, 1);
    assert_eq!(transit.unassignment_id, Some(reassignment_id(&dom("a"), &dom("b"), 1, &cid(), 1)));
    // The interpreter's read sees it as not usable either.
    assert!(!store.inner.resolve_contract(&cid()).await.unwrap().unwrap().active);
    let snap = store.snapshot_for(&[cid()]).await.unwrap();
    assert!(matches!(snap.contract_info(&cid()).unwrap().status, ContractStatus::ReassignedAway { .. }));

    apply_reassignment(&store, &dom("b"), 0, 0, Hash([3; 32]), &assign(), None, None).await.unwrap();
    let after = reassignment_state(&store, &cid()).await.unwrap();
    assert_eq!((after.status, after.domain, after.counter),
        (ContractStatus::Active, Some(dom("b")), 1));
    // Piece 4. `contract_info` carries the counter an active contract holds, which
    // its nullifier binds. A fixture at 0 would hide a dropped field, so this
    // reads it at 1.
    let snap = store.snapshot_for(&[cid()]).await.unwrap();
    assert_eq!(snap.contract_info(&cid()).unwrap().counter, 1);
    assert!(store.inner.resolve_contract(&cid()).await.unwrap().unwrap().active);
    assert_eq!(store.applied_seq(&dom("a")).await.unwrap(), 2);
    assert_eq!(store.applied_seq(&dom("b")).await.unwrap(), 0);
}

/// Every field of the contract's `created` record, read raw.
async fn created_record(store: &ParticipantStore) -> surrealdb::types::Value {
    let mut r = store.inner.db.query("SELECT * FROM created:c1").await.unwrap();
    r.take::<surrealdb::types::Value>(0).unwrap()
}

/// Issue #401: a `created` record is a ledger event, so no reassignment changes it, as
/// Canton's contract store is written once (`ActiveContractStore.scala` keeps the moves
/// apart). The contract goes away and back, so a write of any field on either half, or of
/// the domain on its return, changes the record; the state still follows the moves.
#[tokio::test]
async fn no_reassignment_changes_the_created_record() {
    let (_c, store) = start().await;
    create_on_a(&store).await;
    let before = created_record(&store).await;
    assert_ne!(before, surrealdb::types::Value::Array(Default::default()), "the record exists");
    apply_reassignment(&store, &dom("a"), 2, 1, Hash([2; 32]), &unassign(), None, None).await.unwrap();
    assert_eq!(created_record(&store).await, before, "the unassignment changed `created`");
    apply_reassignment(&store, &dom("b"), 0, 0, Hash([3; 32]), &assign(), None, None).await.unwrap();
    assert_eq!(created_record(&store).await, before, "the assignment changed `created`");
    // Back to `a` at counter 2: the domain it was created on, which a stale write would hide.
    apply_reassignment(&store, &dom("b"), 1, 1, Hash([4; 32]),
        &moved(ReassignmentKind::Unassign { target_topology_seq: 0 }, "b", "a", 2), None, None).await.unwrap();
    assert_eq!(created_record(&store).await, before);
    let state = reassignment_state(&store, &cid()).await.unwrap();
    assert_eq!(state.status, ContractStatus::ReassignedAway { target: dom("a"), counter: 2 });
    assert_eq!(state.domain, Some(dom("b")));
    apply_reassignment(&store, &dom("a"), 3, 2, Hash([5; 32]),
        &moved(ReassignmentKind::Assign { unassignment_seq: 1,
            reassignment_id: reassignment_id(&dom("b"), &dom("a"), 1, &cid(), 2) }, "b", "a", 2), None, None).await.unwrap();
    assert_eq!(created_record(&store).await, before);
    let state = reassignment_state(&store, &cid()).await.unwrap();
    assert_eq!((state.status, state.domain, state.counter), (ContractStatus::Active, Some(dom("a")), 2));
}

/// Issue #401: the ACS commitment's contracts on a domain follow the moves read off the
/// halves, though `created.domain` stays `a` throughout. The counter is the one the
/// commitment hashes, so it is read at 1 after the move.
#[tokio::test]
async fn the_commitments_contracts_follow_the_moves() {
    let (_c, store) = start().await;
    create_on_a(&store).await;
    let on = |d: &'static str| {
        let store = &store;
        async move {
            altcanton_view::commitment::active_contracts(store, &dom(d), None).await.unwrap()
                .into_iter().map(|c| (c.contract.0, c.counter)).collect::<Vec<_>>()
        }
    };
    assert_eq!((on("a").await, on("b").await), (vec![("c1".into(), 0)], vec![]));
    apply_reassignment(&store, &dom("a"), 2, 1, Hash([2; 32]), &unassign(), None, None).await.unwrap();
    assert_eq!((on("a").await, on("b").await), (vec![], vec![]), "in transit, on neither");
    apply_reassignment(&store, &dom("b"), 0, 0, Hash([3; 32]), &assign(), None, None).await.unwrap();
    assert_eq!((on("a").await, on("b").await), (vec![], vec![("c1".into(), 1)]));
    // H4's party filter reaches the moved part too: bob observes it, carol does not.
    let of = |party: &'static str| {
        let store = &store;
        async move {
            altcanton_view::commitment::active_contracts(store, &dom("b"), Some(&p(party))).await.unwrap().len()
        }
    };
    assert_eq!((of("bob").await, of("carol").await), (1, 0));
    // Away from `b` again: its assignment to `b` stays recorded, and no longer decides.
    apply_reassignment(&store, &dom("b"), 1, 1, Hash([4; 32]),
        &moved(ReassignmentKind::Unassign { target_topology_seq: 0 }, "b", "a", 2), None, None).await.unwrap();
    assert_eq!((on("a").await, on("b").await), (vec![], vec![]), "in transit back to a");
}

/// Issue #401: the start-up pass's listing holds a contract while it is in transit and
/// drops it once it arrives, though its unassignment stays recorded at the counter it
/// holds, so reading the halves without the deciding rule would list it still.
#[tokio::test]
async fn the_in_transit_listing_drops_a_contract_once_it_arrives() {
    let (_c, store) = start().await;
    create_on_a(&store).await;
    async fn listed(store: &ParticipantStore) -> Vec<(String, u64)> {
        altcanton_view::in_transit(store, None, 10).await.unwrap().found
            .into_iter().map(|u| (u.contract_id.0, u.counter)).collect()
    }
    assert_eq!(listed(&store).await, vec![]);
    apply_reassignment(&store, &dom("a"), 2, 1, Hash([2; 32]), &unassign(), None, None).await.unwrap();
    assert_eq!(listed(&store).await, vec![("c1".into(), 1)]);
    apply_reassignment(&store, &dom("b"), 0, 0, Hash([3; 32]), &assign(), None, None).await.unwrap();
    assert_eq!(listed(&store).await, vec![], "arrived on b");
}

/// Issue #401: a contract that entered this store through its assignment, so carries no
/// unassignment, is on its target once, at the assignment's counter: `created.domain`
/// names the target too, and it must not count as a contract that never moved.
#[tokio::test]
async fn the_commitment_counts_an_assigned_contract_once() {
    let (_c, store) = start().await;
    apply_reassignment(&store, &dom("b"), 0, 0, Hash([3; 32]), &assign(), None, None).await.unwrap();
    let on_b: Vec<_> = altcanton_view::commitment::active_contracts(&store, &dom("b"), None).await.unwrap()
        .into_iter().map(|c| (c.contract.0, c.counter)).collect();
    assert_eq!(on_b, vec![("c1".to_string(), 1)]);
}

/// The in-transit listing reads its candidates in chunks of at least 64 (issue #401):
/// 150 unassigned contracts, the first 100 and every third after them assigned again, paged
/// 7 at a time, come back exactly once each, in contract-id order: the first page scans
/// two chunks before it finds one, and later pages cross chunk boundaries.
#[tokio::test]
async fn the_in_transit_listing_pages_across_its_chunks() {
    let (_c, store) = start().await;
    let mut r = store.inner.db.query(
        "LET $rid = <bytes> 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa'; \
         FOR $i IN 0..150 { \
           LET $id = 'k' + <string> (1000 + $i); \
           LET $c = type::record('created', $id); \
           CREATE $c SET contract_id = $id, domain = 'a'; \
           LET $u = type::record('reassignment', ['a', $i]); \
           CREATE $u SET kind = 'unassign', counter = 1, source = 'a', target = 'b', contract_id = $id, \
             request_seq = $i, reassignment_id = $rid, ledger_offset = 2 * $i; \
           RELATE $u->unassigns->$c; \
           IF $i < 100 OR $i % 3 = 0 { \
             LET $s = type::record('reassignment', ['b', $i]); \
             CREATE $s SET kind = 'assign', counter = 1, source = 'a', target = 'b', contract_id = $id, \
               ledger_offset = 2 * $i + 1; \
             RELATE $s->assigns->$c; \
           }; \
         };").await.unwrap();
    assert!(r.take_errors().is_empty());
    let (mut listed, mut after) = (Vec::new(), None);
    loop {
        let page = altcanton_view::in_transit(&store, after.as_ref(), 7).await.unwrap();
        assert!(page.found.len() <= 7);
        listed.extend(page.found.into_iter().map(|u| u.contract_id.0));
        match page.next { Some(c) => after = Some(c), None => break }
    }
    let expected: Vec<String> = (100..150).filter(|i| i % 3 != 0).map(|i| format!("k{}", 1000 + i)).collect();
    assert_eq!(listed, expected);
}

/// Domain `b` ran ahead: the assignment applies before its unassignment. The
/// contract ends on `b`, active, and the late unassignment changes nothing.
#[tokio::test]
async fn an_assignment_applied_first_leaves_the_same_end_state() {
    let (_c, store) = start().await;
    create_on_a(&store).await;
    apply_reassignment(&store, &dom("b"), 0, 0, Hash([3; 32]), &assign(), None, None).await.unwrap();
    apply_reassignment(&store, &dom("a"), 2, 1, Hash([2; 32]), &unassign(), None, None).await.unwrap();
    let after = reassignment_state(&store, &cid()).await.unwrap();
    assert_eq!((after.status, after.domain, after.counter),
        (ContractStatus::Active, Some(dom("b")), 1));
}

/// A store that never held the contract learns it from the assignment's copy,
/// payload and parties included.
#[tokio::test]
async fn an_assignment_writes_a_contract_the_store_never_held() {
    let (_c, store) = start().await;
    apply_reassignment(&store, &dom("b"), 0, 0, Hash([3; 32]), &assign(), None, None).await.unwrap();
    let state = reassignment_state(&store, &cid()).await.unwrap();
    assert_eq!((state.status, state.domain, state.counter),
        (ContractStatus::Active, Some(dom("b")), 1));
    assert_eq!(state.stored, Some(contract()));
}

fn moved(kind: ReassignmentKind, source: &str, target: &str, counter: u64) -> ReassignmentEnvelope {
    let mut h = half(kind);
    (h.view.source, h.view.target, h.view.counter) = (dom(source), dom(target), counter);
    h
}

/// c1's entries in the ACS a reader sees at offset `at`: (domain, counter, offset, node id).
async fn acs_at(store: &ParticipantStore, at: i64) -> Vec<(String, u64, i64, i32)> {
    let format = altcanton_view::reads::EventFormat::wildcard_for([p("alice")]);
    let (mut out, mut after) = (Vec::new(), None);
    loop {
        let (page, next) = altcanton_view::reads::active_contracts(store, at, &format, after.as_ref(), 1).await.unwrap();
        out.extend(page.into_iter().filter(|c| c.created_event.contract_id == cid()).map(|c| (c.domain.as_str().to_string(), c.reassignment_counter,
            c.created_event.offset, c.created_event.node_id)));
        match next { Some(c) => after = Some(c), None => break }
    }
    out.sort();
    out
}

/// #338: the activation records follow a contract through its reassignments, as R6 reads
/// them: the assignment applied before its unassignment leaves it active on both domains
/// for one offset; away and back again; and a second assignment to the same domain with no
/// unassignment between replaces the first rather than adding a second entry.
#[tokio::test]
async fn the_acs_follows_a_contract_through_its_reassignments() {
    let (_c, store) = start().await;
    let hosted: std::collections::BTreeSet<PartyId> = [p("alice")].into();
    let c = contract();
    let create = Action::Create(Create { salt: c.salt, created_at: c.created_at, package: c.package,
        contract_id: c.contract_id, code_ref: c.code_ref, signatories: NonEmpty::one(p("alice")),
        observers: c.observers, arguments: c.arguments });
    // A contract created before it, so that c1's node id, 1, is not the 0 an assigned
    // contract reports.
    let mut other = create.clone();
    if let Action::Create(o) = &mut other { o.contract_id = ContractId("c0".into()); }
    let tops = vec![other, create];
    let meta = altcanton_view::ApplyMeta { ledger_time: Some(0), hosted: Some(hosted.clone()), ..Default::default() };
    let (_, o) = altcanton_view::apply_views_with(&store, &dom("a"), 0, Hash([1; 32]),
        altcanton_view::Evidence::request(altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([7; 32]), [7; 64])),
        &[p("alice")], tops, 0, None, None, meta).await.unwrap();
    assert_eq!(o, Some(1));
    record_skipped(&store, &dom("a"), 1, None, None).await.unwrap();
    let apply = |d: &'static str, seq: u64, rseq: u64, env: ReassignmentEnvelope| {
        let (store, hosted) = (&store, &hosted);
        async move {
            altcanton_view::apply_reassignment_with(store, &dom(d), seq, rseq, Hash([seq as u8 + 10; 32]), &env,
                None, None, Some(hosted)).await.unwrap().1.unwrap()
        }
    };
    // b ran ahead: the assignment lands at 2, the unassignment at 3.
    assert_eq!(apply("b", 0, 0, assign()).await, 2);
    assert_eq!(apply("a", 2, 1, unassign()).await, 3);
    // And back: from b at counter 2, to a.
    assert_eq!(apply("b", 1, 1, moved(ReassignmentKind::Unassign { target_topology_seq: 0 }, "b", "a", 2)).await, 4);
    let back = ReassignmentKind::Assign { unassignment_seq: 1,
        reassignment_id: reassignment_id(&dom("b"), &dom("a"), 1, &cid(), 2) };
    assert_eq!(apply("a", 3, 1, moved(back.clone(), "b", "a", 2)).await, 5);
    // A second assignment to a, at counter 3, with no unassignment from a between.
    let again = ReassignmentKind::Assign { unassignment_seq: 2,
        reassignment_id: reassignment_id(&dom("b"), &dom("a"), 2, &cid(), 3) };
    assert_eq!(apply("a", 4, 2, moved(again, "b", "a", 3)).await, 6);

    let s = |d: &str| d.to_string();
    assert_eq!(acs_at(&store, 1).await, [(s("a"), 0, 1, 1)]);
    assert_eq!(acs_at(&store, 2).await, [(s("a"), 0, 1, 1), (s("b"), 1, 2, 0)]);
    assert_eq!(acs_at(&store, 3).await, [(s("b"), 1, 2, 0)]);
    assert_eq!(acs_at(&store, 4).await, []);
    assert_eq!(acs_at(&store, 5).await, [(s("a"), 2, 5, 0)]);
    assert_eq!(acs_at(&store, 6).await, [(s("a"), 3, 6, 0)]);
}
