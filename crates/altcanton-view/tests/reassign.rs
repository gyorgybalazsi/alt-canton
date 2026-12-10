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

fn archive_c1() -> Action {
    Action::Exercise(altcanton_model::transaction::Exercise { target: cid(), choice: "Archive".into(),
        actors: NonEmpty::one(p("alice")), choice_observers: vec![], argument: fm! {}, consuming: true,
        consequences: vec![], interface: None })
}

async fn count(store: &ParticipantStore, table: &str) -> usize {
    altcanton_store::testing::count(&store.inner, &format!("SELECT id FROM {table}")).await
}

fn evidence() -> altcanton_view::Evidence {
    altcanton_view::Evidence::request(altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([7; 32]), [7; 64]))
}

fn alice() -> std::collections::BTreeSet<PartyId> { [p("alice")].into() }

/// Writes as a node hosting alice, a stakeholder, writes: so a contract is never
/// witness-only here and only its archive, its activation and its transit keep it.
async fn apply_hosted(store: &ParticipantStore, domain: &str, seq: u64, root: u8, tops: Vec<Action>) {
    let meta = altcanton_view::ApplyMeta { ledger_time: Some(0), hosted: Some(alice()), ..Default::default() };
    let (out, _) = altcanton_view::apply_views_with(store, &dom(domain), seq, Hash([root; 32]), evidence(),
        &[p("alice")], tops, 0, None, None, meta).await.unwrap();
    assert_eq!(out, ApplyOutcome::Applied);
}

async fn reassign_hosted(store: &ParticipantStore, domain: &str, seq: u64, request_seq: u64, root: u8,
    env: &ReassignmentEnvelope)
{
    altcanton_view::apply_reassignment_with(store, &dom(domain), seq, request_seq, Hash([root; 32]), env,
        None, None, Some(&alice())).await.unwrap();
}

fn create_c1() -> Action {
    let c = contract();
    Action::Create(Create { salt: c.salt, created_at: c.created_at, package: c.package,
        contract_id: c.contract_id, code_ref: c.code_ref,
        signatories: NonEmpty::one(p("alice")), observers: c.observers, arguments: c.arguments })
}

/// The create on `a` at sequence 0 (offset 1), and the unassignment request at 1, which takes no offset.
async fn create_on_a_hosted(store: &ParticipantStore) {
    apply_hosted(store, "a", 0, 1, vec![create_c1()]).await;
    record_skipped(store, &dom("a"), 1, None, None).await.unwrap();
}

/// #254 (design section 5, Q11): a prune never removes a contract in transit, nor its tree
/// or its unassignment; while it is active on its target, nothing of it goes either; once
/// archived there, a prune removes its tree, its record and both reassignment records, and
/// the archive's tree with them.
#[tokio::test]
async fn a_prune_keeps_a_contract_in_transit_and_removes_it_with_its_reassignments_once_archived() {
    let (_c, store) = start().await;
    create_on_a_hosted(&store).await;
    reassign_hosted(&store, "a", 2, 1, 2, &unassign()).await;
    altcanton_view::prune::prune(&store, 2, 1000).await.unwrap();
    assert_eq!((count(&store, "transaction").await, count(&store, "created").await,
        count(&store, "reassignment").await), (1, 1, 1), "in transit");

    reassign_hosted(&store, "b", 0, 0, 3, &assign()).await;
    apply_hosted(&store, "b", 1, 4, vec![archive_c1()]).await;
    assert_eq!(store.ledger_end().await.unwrap(), 4);
    altcanton_view::prune::prune(&store, 3, 1000).await.unwrap();
    assert_eq!((count(&store, "created").await, count(&store, "reassignment").await), (1, 2),
        "active on b until its archive at 4, after the prune");
    let pruned = altcanton_view::prune::prune(&store, 4, 1000).await.unwrap();
    assert_eq!((pruned.removed.transactions, pruned.removed.contracts, pruned.removed.reassignments), (2, 1, 2));
    for table in ["transaction", "created", "exercised", "reassignment", "assigns", "unassigns", "consumes", "active"] {
        assert_eq!(count(&store, table).await, 0, "{table}");
    }
}

/// #254, found by review: a tree kept only because its contract is reassigned after the
/// prune offset, with no archive after it, is reconsidered when that reassignment is pruned.
/// The assignment to `b` applies before the unassignment from `a`, and the contract is
/// archived on `b` in between; a prune to the archive keeps everything (the unassignment
/// is later), and a prune past the unassignment removes everything.
#[tokio::test]
async fn a_tree_kept_by_a_later_reassignment_goes_once_that_reassignment_is_pruned() {
    let (_c, store) = start().await;
    create_on_a_hosted(&store).await;
    reassign_hosted(&store, "b", 0, 0, 3, &assign()).await;
    apply_hosted(&store, "b", 1, 4, vec![archive_c1()]).await;
    reassign_hosted(&store, "a", 2, 1, 2, &unassign()).await;
    assert_eq!(store.ledger_end().await.unwrap(), 4);
    // The unassignment, at 4, is after the prune.
    altcanton_view::prune::prune(&store, 3, 1000).await.unwrap();
    assert_eq!((count(&store, "created").await, count(&store, "reassignment").await), (1, 2));
    // A batch of (3, 4] holds no archive of c1, only its unassignment.
    let pruned = altcanton_view::prune::prune(&store, 4, 1000).await.unwrap();
    // The archive's tree went at 3, its exercise kept as a stub; now c1's tree and the stub go.
    assert_eq!((pruned.removed.transactions, pruned.removed.contracts, pruned.removed.reassignments,
        pruned.removed.stubs_removed), (1, 1, 2, 1));
    for table in ["transaction", "created", "exercised", "reassignment", "active", "deactivation"] {
        assert_eq!(count(&store, table).await, 0, "{table}");
    }
}

/// #254: a contract that entered the store only by its assignment has no tree; once archived
/// here, a prune removes its record and its assignment.
#[tokio::test]
async fn a_prune_removes_an_archived_contract_that_arrived_by_assignment() {
    let (_c, store) = start().await;
    reassign_hosted(&store, "b", 0, 0, 3, &assign()).await;
    altcanton_view::prune::prune(&store, 1, 1000).await.unwrap();
    assert_eq!((count(&store, "created").await, count(&store, "reassignment").await), (1, 1), "active");
    apply_hosted(&store, "b", 1, 4, vec![archive_c1()]).await;
    let pruned = altcanton_view::prune::prune(&store, 2, 1000).await.unwrap();
    assert_eq!((pruned.removed.transactions, pruned.removed.contracts, pruned.removed.reassignments), (1, 1, 1));
    for table in ["transaction", "created", "exercised", "reassignment", "assigns", "active"] {
        assert_eq!(count(&store, table).await, 0, "{table}");
    }
}

/// #254, found by review: the apply worker runs while a batch is between its read and its
/// delete. A contract this node saw only as a witness on `a` is planned for removal; its
/// assignment to `b`, where a stakeholder is hosted here, lands before the delete. The
/// delete refuses as a whole, and the batch read again keeps the contract.
#[tokio::test]
async fn a_contract_that_becomes_live_between_a_batchs_read_and_its_delete_is_kept() {
    let (_c, store) = start().await;
    create_on_a(&store).await; // written with no hosted party: witness-only here
    let plan = altcanton_view::prune::plan_batch(&store, 0, 1).await.unwrap();
    reassign_hosted(&store, "b", 0, 0, 3, &assign()).await;
    let e = altcanton_view::prune::apply_batch(&store, plan).await.unwrap_err();
    assert!(e.to_string().contains("prune_conflict"), "{e}");
    assert_eq!((count(&store, "transaction").await, count(&store, "created").await), (1, 1), "nothing deleted");
    let again = altcanton_view::prune::prune_batch(&store, 0, 1).await.unwrap();
    assert_eq!((again.transactions, again.contracts), (0, 0));
    assert_eq!(count(&store, "created").await, 1);
}
