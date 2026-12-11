//! #254 P2, the prune itself (design sections 5 to 7), over a store written by hand. The
//! gate is `prune_gate.rs`'s; these call `altcanton_view::prune::prune` directly, past it.
//! Needs the `surreal` program.
//!
//! Every fixture is alice's, on the default domain, one transaction per sequence, so
//! sequence `n` is participant offset `n + 1`.

use altcanton_model::transaction::{Action, Create, Exercise};
use altcanton_model::{fm, CodeRef, ContractId, DomainId, NonEmpty, PartyId};
use altcanton_store::testing::{count, strings, TestServer};
use altcanton_validation::{ContractStatus, Hash};
use altcanton_view::prune::{self, BatchStep, Marks};
use altcanton_view::reads::{self, EventFormat, ReadError, Shape, TransactionFormat, TransactionKey, UpdateFormat};
use altcanton_view::{apply_views_with, ApplyMeta, ApplyOutcome, ParticipantStore};

fn p(s: &str) -> PartyId { PartyId(s.into()) }

fn create(cid: &str) -> Action { create_for(cid, "alice") }

fn create_for(cid: &str, signatory: &str) -> Action {
    Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0,
        package: altcanton_model::PackageId([7; 32]), contract_id: ContractId(cid.into()),
        code_ref: CodeRef::new("m", "T"), signatories: NonEmpty::one(p(signatory)), observers: vec![],
        arguments: fm! {"v" => 1i64} })
}

fn exercise(cid: &str, consuming: bool, consequences: Vec<Action>) -> Action {
    Action::Exercise(Exercise { target: ContractId(cid.into()), choice: "Go".into(),
        actors: NonEmpty::one(p("alice")), choice_observers: vec![p("carol")], argument: fm! {}, consuming,
        consequences, interface: None })
}

fn archive(cid: &str) -> Action { exercise(cid, true, vec![]) }

/// Every node's exercise result, in preorder: `Unit` for an exercise.
fn results(a: &Action, out: &mut Vec<Option<altcanton_model::Value>>) {
    match a {
        Action::Exercise(e) => {
            out.push(Some(altcanton_model::Value::Unit));
            for c in &e.consequences { results(c, out); }
        }
        _ => out.push(None),
    }
}

/// Applies `tops` as sequence `seq` on the default domain, for alice, stamped `seq`, and
/// returns its participant offset.
async fn apply(store: &ParticipantStore, seq: u64, tops: Vec<Action>) -> i64 {
    let mut meta = ApplyMeta { ledger_time: Some(0), hosted: Some([p("alice")].into()), ..Default::default() };
    for t in &tops {
        let mut r = Vec::new();
        results(t, &mut r);
        meta.push_top(t, r, vec![]);
    }
    let (outcome, offset) = apply_views_with(store, &DomainId::default_domain(), seq, Hash([seq as u8; 32]),
        altcanton_view::Evidence::request(altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([7; 32]), [7; 64])),
        &[p("alice")], tops, 0, None, Some(seq as i64 * 10 + 5), meta).await.unwrap();
    assert!(matches!(outcome, ApplyOutcome::Applied), "{outcome:?}");
    offset.unwrap()
}

async fn store(server: &TestServer, name: &str) -> ParticipantStore {
    let store = ParticipantStore::connect("alice-node", &server.database(name).await).await.unwrap();
    store.bootstrap().await.unwrap();
    store
}

/// The ledger offsets of the transactions still stored, in order.
async fn trees(store: &ParticipantStore) -> Vec<i64> {
    let v = altcanton_store::testing::query(&store.inner,
        "SELECT VALUE ledger_offset FROM transaction ORDER BY ledger_offset").await;
    let surrealdb::types::Value::Array(a) = v else { panic!("{v:?}") };
    a.iter().map(|x| match x {
        surrealdb::types::Value::Number(surrealdb::types::Number::Int(n)) => *n,
        other => panic!("{other:?}"),
    }).collect()
}

async fn contracts(store: &ParticipantStore) -> Vec<String> {
    let mut v = strings(&store.inner, "SELECT VALUE contract_id FROM created").await;
    v.sort();
    v
}

/// The contract ids the archiving stubs name: exercised records whose transaction is gone.
async fn stubs(store: &ParticipantStore) -> Vec<String> {
    let mut v = strings(&store.inner, "SELECT VALUE contract_id FROM exercised \
        WHERE !record::exists(type::record('transaction', [domain, offset]))").await;
    v.sort();
    v
}

async fn status(store: &ParticipantStore, cid: &str) -> ContractStatus {
    store.inner.contract_info_async(&ContractId(cid.into())).await.unwrap().status
}

async fn acs(store: &ParticipantStore, at: i64) -> Vec<String> {
    let (mut v, mut after) = (Vec::new(), None);
    loop {
        let (page, next) = reads::active_contracts(store, at, &EventFormat::wildcard_for([p("alice")]),
            after.as_ref(), 1000).await.unwrap();
        v.extend(page.into_iter().map(|c| c.created_event.contract_id.0));
        match next { Some(n) => after = Some(n), None => break }
    }
    v.sort();
    v
}

/// The commitment rebuild's view of the active contracts (`altcanton_view::commitment`).
async fn commitment_acs(store: &ParticipantStore) -> Vec<String> {
    let mut v: Vec<String> = altcanton_view::commitment::active_contracts(store, &DomainId::default_domain(), None)
        .await.unwrap().into_iter().map(|c| c.contract.0).collect();
    v.sort();
    v
}

/// The design's review case (section 10): T1 creates C1, which stays active, and C2; T2
/// archives C2 and creates nothing. A prune past T2 removes T2 but for the exercise that
/// archived C2, kept as a stub, and keeps T1. C2 still reads as archived to every reader of
/// archived status: the status read (`<-consumes`), the commitment rebuild, and the ACS
/// read. The stub keeps its `consumes` and `target` edges and loses its party edges.
#[tokio::test]
async fn an_archiving_exercise_stays_as_a_stub_while_its_target_stays() {
    let server = TestServer::start().await;
    let store = store(&server, "stub").await;
    assert_eq!(apply(&store, 0, vec![create("c1"), create("c2")]).await, 1);
    assert_eq!(apply(&store, 1, vec![archive("c2")]).await, 2);
    let pruned = prune::prune(&store, 2, 1000).await.unwrap();
    assert_eq!((pruned.removed.transactions, pruned.removed.contracts, pruned.removed.stubs_kept), (1, 0, 1));
    assert_eq!(prune::marks(&store).await.unwrap(), Marks { started: 2, done: 2 });

    assert_eq!(trees(&store).await, [1]);
    assert_eq!(contracts(&store).await, ["c1", "c2"]);
    assert_eq!(stubs(&store).await, ["c2"]);
    assert_eq!(status(&store, "c2").await, ContractStatus::Archived);
    assert_eq!(status(&store, "c1").await, ContractStatus::Active);
    assert_eq!(commitment_acs(&store).await, ["c1"]);
    assert_eq!(acs(&store, 2).await, ["c1"]);
    let stub = "(SELECT VALUE id FROM exercised)[0]";
    assert_eq!(count(&store.inner, &format!("SELECT id FROM consumes WHERE in = {stub}")).await, 1);
    assert_eq!(count(&store.inner, &format!("SELECT id FROM target WHERE in = {stub}")).await, 1);
    assert_eq!(count(&store.inner, &format!("SELECT id FROM acted WHERE in = {stub}")).await, 0);
    assert_eq!(count(&store.inner, &format!("SELECT id FROM choice_observer WHERE in = {stub}")).await, 0);
}

/// The chain case (section 5): T1 creates a long-lived L and an asset A0; T2 and T3 each
/// transfer the asset (archive it, create the next). A prune past T3 leaves T1 (pinned by
/// L), T3 (whose A2 is live), and one stub, T2's archive of A0, which T1 holds: T2 does not
/// pin T3 and T1 does not pin T2. When L and A2 are archived and pruned later, everything
/// goes, the stub with A0.
#[tokio::test]
async fn a_long_lived_contract_does_not_pin_the_transfers_after_it() {
    let server = TestServer::start().await;
    let store = store(&server, "chain").await;
    assert_eq!(apply(&store, 0, vec![create("l"), create("a0")]).await, 1);
    assert_eq!(apply(&store, 1, vec![exercise("a0", true, vec![create("a1")])]).await, 2);
    assert_eq!(apply(&store, 2, vec![exercise("a1", true, vec![create("a2")])]).await, 3);
    prune::prune(&store, 3, 1000).await.unwrap();
    assert_eq!(trees(&store).await, [1, 3]);
    assert_eq!(contracts(&store).await, ["a0", "a1", "a2", "l"].into_iter().filter(|c| *c != "a1").collect::<Vec<_>>());
    assert_eq!(stubs(&store).await, ["a0"]);
    assert_eq!(status(&store, "a0").await, ContractStatus::Archived);

    assert_eq!(apply(&store, 3, vec![archive("l"), archive("a2")]).await, 4);
    let pruned = prune::prune(&store, 4, 1000).await.unwrap();
    assert_eq!(pruned.removed.stubs_removed, 1);
    assert_eq!(trees(&store).await, Vec::<i64>::new());
    assert_eq!(contracts(&store).await, Vec::<String>::new());
    assert_eq!(count(&store.inner, "SELECT id FROM exercised").await, 0);
    assert_eq!(count(&store.inner, "SELECT id FROM consumes").await, 0);
    assert_eq!(count(&store.inner, "SELECT id FROM deactivation").await, 0);
    assert_eq!(count(&store.inner, "SELECT id FROM active").await, 0);
}

/// A tree whose contract is archived at `o` goes; one whose contract is archived at `o + 1`
/// stays, as does a tree holding one archived and one active contract. Section 10's
/// sabotage row, `<=` to `<` in "archived at or before `o`", reddens this.
#[tokio::test]
async fn a_tree_goes_only_when_every_contract_it_created_is_archived_by_the_prune_offset() {
    let server = TestServer::start().await;
    let store = store(&server, "boundary").await;
    assert_eq!(apply(&store, 0, vec![create("x")]).await, 1);
    assert_eq!(apply(&store, 1, vec![create("y")]).await, 2);
    assert_eq!(apply(&store, 2, vec![create("m1"), create("m2")]).await, 3);
    assert_eq!(apply(&store, 3, vec![archive("x"), archive("m1")]).await, 4);
    assert_eq!(apply(&store, 4, vec![archive("y")]).await, 5);
    assert_eq!(acs(&store, 4).await, ["m2", "y"]);
    prune::prune(&store, 4, 1000).await.unwrap();
    // x's tree (1) and T4 go; y, archived at 5, keeps 2; m2 keeps 3, and T4's archive of
    // m1 stays as a stub.
    assert_eq!(trees(&store).await, [2, 3, 5]);
    assert_eq!(contracts(&store).await, ["m1", "m2", "y"]);
    assert_eq!(stubs(&store).await, ["m1"]);
    assert_eq!(status(&store, "m1").await, ContractStatus::Archived);
    assert_eq!(status(&store, "y").await, ContractStatus::Archived);
    assert_eq!(acs(&store, 4).await, ["m2", "y"]);
    assert_eq!(acs(&store, 5).await, ["m2"]);
}

/// A tree that created only a contract this node witnessed and no hosted party is a
/// stakeholder of goes by its creation offset, though that contract is still active (Q3),
/// and with it the non-consuming exercise that created it. Its parent contract's tree
/// stays, and no stub is kept: a non-consuming exercise archives nothing.
#[tokio::test]
async fn a_witness_only_tree_goes_while_its_contract_is_active() {
    let server = TestServer::start().await;
    let store = store(&server, "witness").await;
    assert_eq!(apply(&store, 0, vec![create("t0")]).await, 1);
    assert_eq!(apply(&store, 1, vec![exercise("t0", false, vec![create_for("w1", "bob")])]).await, 2);
    assert_eq!(apply(&store, 2, vec![exercise("t0", false, vec![create_for("w2", "bob")])]).await, 3);
    let pruned = prune::prune(&store, 2, 1000).await.unwrap();
    assert_eq!((pruned.removed.transactions, pruned.removed.stubs_kept), (1, 0));
    assert_eq!(trees(&store).await, [1, 3]);
    assert_eq!(contracts(&store).await, ["t0", "w2"]);
    assert_eq!(count(&store.inner, "SELECT id FROM exercised").await, 1);
}

/// Ten offsets at a batch size of 2 run five batches and end with both marks at 10. A
/// prune at or below the done mark deletes nothing, and the deactivations up to the offset
/// go with their batches.
#[tokio::test]
async fn a_prune_runs_in_batches_and_moves_both_marks() {
    let server = TestServer::start().await;
    let store = store(&server, "batches").await;
    for seq in 0..5 {
        apply(&store, seq * 2, vec![create(&format!("c{seq}"))]).await;
        apply(&store, seq * 2 + 1, vec![archive(&format!("c{seq}"))]).await;
    }
    let pruned = prune::prune(&store, 10, 2).await.unwrap();
    assert_eq!((pruned.batches, pruned.up_to, pruned.removed.transactions, pruned.removed.deactivations),
        (5, 10, 10, 5));
    assert_eq!(prune::marks(&store).await.unwrap(), Marks { started: 10, done: 10 });
    assert_eq!(trees(&store).await, Vec::<i64>::new());
    let again = prune::prune(&store, 7, 2).await.unwrap();
    assert_eq!((again.batches, again.up_to), (0, 10));
    assert_eq!(pruned.domain_times, vec![(DomainId::default_domain(), 95)]);
}

/// A prune that stopped after moving `started` and before its batch committed: reads are
/// refused from `started` on, and the next prune, even at a lower offset, finishes from
/// `done` up to `started`.
#[tokio::test]
async fn a_prune_stopped_mid_batch_is_resumed_from_its_done_mark() {
    let server = TestServer::start().await;
    let store = store(&server, "resume").await;
    for seq in 0..3 { apply(&store, seq, vec![create(&format!("c{seq}")), archive(&format!("c{seq}"))]).await; }
    prune::prune(&store, 1, 10).await.unwrap();
    prune::mark_started(&store, 3).await.unwrap();
    assert_eq!(prune::marks(&store).await.unwrap(), Marks { started: 3, done: 1 });
    let all = UpdateFormat { transactions: Some(TransactionFormat {
        event_format: EventFormat::wildcard_for([p("alice")]), shape: Shape::LedgerEffects }), reassignments: None };
    assert!(matches!(reads::updates(&store, 2, 3, 10, &all).await, Err(ReadError::Pruned { earliest: 3 })));
    assert_eq!(trees(&store).await, [2, 3]);
    let resumed = prune::prune(&store, 2, 10).await.unwrap();
    assert_eq!((resumed.up_to, resumed.removed.transactions), (3, 2));
    assert_eq!(prune::marks(&store).await.unwrap(), Marks { started: 3, done: 3 });
    assert_eq!(trees(&store).await, Vec::<i64>::new());
}

/// Section 7: every read below the mark is refused with the earliest offset the same
/// request may name; at the mark, it is served. An update the prune deleted is not found by
/// its id, and one it kept below the mark is refused.
#[tokio::test]
async fn every_read_below_the_mark_is_refused() {
    let server = TestServer::start().await;
    let store = store(&server, "reads").await;
    assert_eq!(apply(&store, 0, vec![create("k")]).await, 1);
    assert_eq!(apply(&store, 1, vec![create("g"), archive("g")]).await, 2);
    assert_eq!(apply(&store, 2, vec![create("n")]).await, 3);
    prune::prune(&store, 2, 1000).await.unwrap();
    assert_eq!(trees(&store).await, [1, 3]);
    let all = UpdateFormat { transactions: Some(TransactionFormat {
        event_format: EventFormat::wildcard_for([p("alice")]), shape: Shape::LedgerEffects }), reassignments: None };
    let tf = all.transactions.clone().unwrap();
    let pruned = |r: Result<_, ReadError>| match r { Err(ReadError::Pruned { earliest }) => earliest,
        Ok(_) => panic!("served"), Err(e) => panic!("{e}") };

    assert_eq!(pruned(reads::updates(&store, 1, 3, 10, &all).await.map(|_| ())), 2);
    let (ok, _) = reads::updates(&store, 2, 3, 10, &all).await.unwrap();
    assert_eq!(ok.iter().map(|u| u.offset()).collect::<Vec<_>>(), [3]);
    assert_eq!(pruned(reads::update_at(&store, 2, &all).await.map(|_| ())), 3);
    assert_eq!(pruned(reads::update_at(&store, 1, &all).await.map(|_| ())), 3);
    assert!(reads::update_at(&store, 3, &all).await.unwrap().is_some());
    assert_eq!(pruned(reads::transaction_by(&store, TransactionKey::Offset(1), &tf).await.map(|_| ())), 3);
    let d = DomainId::default_domain();
    // Offset 1 is kept (k is live) but below the mark; offset 2 is gone.
    assert_eq!(pruned(reads::transaction_by(&store, TransactionKey::Update { domain: &d, sequence: 0 }, &tf)
        .await.map(|_| ())), 3);
    assert!(reads::transaction_by(&store, TransactionKey::Update { domain: &d, sequence: 1 }, &tf).await.unwrap().is_none());
    assert!(reads::update_by_id(&store, &format!("{d}:1"), &all).await.unwrap().is_none());
    let f = EventFormat::wildcard_for([p("alice")]);
    assert_eq!(pruned(reads::active_contracts(&store, 1, &f, None, 10).await.map(|_| ())), 2);
    assert_eq!(acs(&store, 2).await, ["k"]);
    assert_eq!(acs(&store, 3).await, ["k", "n"]);
}

/// Section 7's race, made deterministic (issue #442): a reader paging updates from the mark
/// while a prune deletes behind it. The prune stops at two points of every batch: once its
/// `started` mark has committed, before its delete, and once its delete has committed. At
/// both, the reader asks for the page from the mark it read before the batch, which the
/// batch has overtaken: that page fails rather than come back whole before the delete or
/// short after it, because the batch's mark committed first. The page from the new mark is
/// served whole. A read must also take the mark in the page's own transaction, or a batch
/// could fall between the two; this test does not catch that, because the prune stops only
/// between whole read calls.
#[tokio::test]
async fn a_page_a_prune_overtakes_fails_rather_than_skip() {
    let server = TestServer::start().await;
    let store = store(&server, "race").await;
    const N: i64 = 40;
    for seq in 0..N as u64 { apply(&store, seq, vec![create(&format!("c{seq}")), archive(&format!("c{seq}"))]).await; }
    let reader = ParticipantStore::connect("alice-node", &server.database("race").await).await.unwrap();
    let all = UpdateFormat { transactions: Some(TransactionFormat {
        event_format: EventFormat::wildcard_for([p("alice")]), shape: Shape::LedgerEffects }), reassignments: None };
    let mut from = prune::marks(&reader).await.unwrap().started;
    let mut met = Vec::new();
    let pruned = prune::prune_observed(&store, N, 1, async |step, lo, hi| {
        // The batch's `started` mark committed before either step, and its `done` mark moves
        // after both; its one transaction, at offset `hi`, is gone only after the delete.
        let m = prune::marks(&reader).await.unwrap();
        assert_eq!((from, m.started, m.done), (lo, hi, lo), "{step:?}");
        let held = count(&reader.inner, &format!("SELECT id FROM transaction WHERE ledger_offset = {hi}")).await;
        assert_eq!(held, usize::from(step == BatchStep::BeforeDelete), "{step:?}");
        match reads::updates(&reader, from, N, N as usize, &all).await {
            Err(ReadError::Pruned { earliest }) if earliest == hi => {}
            other => panic!("at {step:?}, a page after {from}, which the prune overtook, was {:?}",
                other.map(|(found, _)| found.len())),
        }
        let (found, _) = reads::updates(&reader, hi, N, N as usize, &all).await.unwrap();
        assert_eq!(found.len() as i64, N - hi, "at {step:?}, a page after {hi} was served with updates missing");
        met.push(step);
        if step == BatchStep::AfterDelete { from = hi; }
    }).await.unwrap();
    assert_eq!(pruned.batches, N as usize);
    assert_eq!(met, [BatchStep::BeforeDelete, BatchStep::AfterDelete].repeat(N as usize));
}

/// Section 13: a prune never deletes topology, dedup or open activation records, even ones
/// that name a pruned offset; only `transaction`'s tree, `created`, `reassignment` and
/// `deactivation` rows go.
#[tokio::test]
async fn a_prune_leaves_topology_dedup_and_open_activations() {
    let server = TestServer::start().await;
    let store = store(&server, "kept").await;
    apply(&store, 0, vec![create("k")]).await;
    for seq in 1..4 { apply(&store, seq, vec![create(&format!("c{seq}")), archive(&format!("c{seq}"))]).await; }
    altcanton_store::testing::query(&store.inner, "CREATE topology_transaction:['default', 1, 0] \
        SET domain = 'default', offset = 1, position = 0, ledger_offset = 1").await;
    let act_as = vec!["alice".to_string()];
    altcanton_view::dedup::record_pending(&store.inner, "alice-user", "cmd", &act_as, "default", &[1; 32], None, 5).await.unwrap();
    altcanton_view::dedup::record_accepted(&store.inner, "alice-user", "cmd", &act_as, 2, 5).await.unwrap();
    let kept = ["topology_transaction", "dedup", "active", "party"];
    let mut before = Vec::new();
    for t in kept { before.push(count(&store.inner, &format!("SELECT id FROM {t}")).await); }
    assert!(before.iter().take(3).all(|n| *n > 0), "{before:?}");
    prune::prune(&store, 4, 2).await.unwrap();
    assert_eq!(trees(&store).await, [1]);
    let mut after = Vec::new();
    for t in kept { after.push(count(&store.inner, &format!("SELECT id FROM {t}")).await); }
    assert_eq!(before, after, "{kept:?}");
}

/// Section 13's overtaken streams, made deterministic: a stream served its first page,
/// then a prune passed the point it reads from next. Its next page of updates, and of the
/// active contracts at an offset the prune passed, is refused, never served short.
#[tokio::test]
async fn a_stream_a_prune_overtakes_is_refused_at_its_next_page() {
    let server = TestServer::start().await;
    let store = store(&server, "streams").await;
    for seq in 0..6 { apply(&store, seq, vec![create(&format!("c{seq}"))]).await; }
    let all = UpdateFormat { transactions: Some(TransactionFormat {
        event_format: EventFormat::wildcard_for([p("alice")]), shape: Shape::LedgerEffects }), reassignments: None };
    let (first, _) = reads::updates(&store, 0, 6, 2, &all).await.unwrap();
    assert_eq!(first.iter().map(|u| u.offset()).collect::<Vec<_>>(), [1, 2]);
    let f = EventFormat::wildcard_for([p("alice")]);
    let (page, next) = reads::active_contracts(&store, 3, &f, None, 1).await.unwrap();
    assert_eq!(page.len(), 1);
    let next = next.expect("a second page");
    // Archive everything up to 4 so the prune has something to delete, then prune past both.
    apply(&store, 6, (0..4).map(|i| archive(&format!("c{i}"))).collect()).await;
    prune::prune(&store, 4, 1000).await.unwrap();
    assert!(matches!(reads::updates(&store, 2, 6, 2, &all).await, Err(ReadError::Pruned { earliest: 4 })));
    assert!(matches!(reads::active_contracts(&store, 3, &f, Some(&next), 1).await,
        Err(ReadError::Pruned { earliest: 4 })));
}
