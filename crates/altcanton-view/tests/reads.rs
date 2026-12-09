//! #260's reads over a store written by hand, for shapes no fixture guest produces.
//! Needs the `surreal` program.

use altcanton_model::transaction::{Action, Create, Exercise};
use altcanton_model::{fm, CodeRef, ContractId, NonEmpty, PartyId};
use altcanton_store::testing::TestServer;
use altcanton_validation::Hash;
use altcanton_view::reads::{self, Event, EventFormat, Shape, TransactionFormat, Update, UpdateFormat};
use altcanton_view::{apply_views_with, ApplyMeta, ApplyOutcome, ParticipantStore};

fn p(s: &str) -> PartyId { PartyId(s.into()) }

fn create(cid: &str) -> Action {
    Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0,
        package: altcanton_model::PackageId([7; 32]), contract_id: ContractId(cid.into()),
        code_ref: CodeRef::new("m", "T"), signatories: NonEmpty::one(p("alice")), observers: vec![],
        arguments: fm! {"v" => 1i64} })
}

fn archive(cid: &str) -> Action {
    Action::Exercise(Exercise { target: ContractId(cid.into()), choice: "Archive".into(),
        actors: NonEmpty::one(p("alice")), choice_observers: vec![], argument: fm! {}, consuming: true,
        consequences: vec![], interface: None })
}

fn format(shape: Shape) -> UpdateFormat {
    UpdateFormat { transactions: Some(TransactionFormat { event_format: EventFormat::wildcard_for([p("alice")]),
        shape }), reassignments: None }
}

/// Canton drops a transient contract, created and archived in one transaction, from
/// `ACS_DELTA`: it never reaches the ACS, so neither its create nor its archive is a
/// change to it. `LEDGER_EFFECTS` keeps both. A contract kept beside it shows the
/// transaction itself survives the filter.
#[tokio::test]
async fn a_transient_contract_is_left_out_of_acs_delta_and_kept_in_ledger_effects() {
    let server = TestServer::start().await;
    let store = ParticipantStore::connect("alice-node", &server.database("store").await).await.unwrap();
    store.bootstrap().await.unwrap();
    let tops = vec![create("t1"), archive("t1"), create("k1")];
    let mut meta = ApplyMeta { ledger_time: Some(0), hosted: Some([p("alice")].into()), ..Default::default() };
    meta.push_top(&tops[0], vec![None], vec![]);
    meta.push_top(&tops[1], vec![Some(altcanton_model::Value::Unit)], vec![]);
    meta.push_top(&tops[2], vec![None], vec![]);
    let (outcome, offset) = apply_views_with(&store, &altcanton_model::DomainId::default_domain(), 0, Hash([3; 32]),
        altcanton_view::Evidence::request(altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([7; 32]), [7; 64])),
        &[p("alice")], tops, 0, None, Some(5), meta).await.unwrap();
    assert!(matches!(outcome, ApplyOutcome::Applied), "{outcome:?}");
    assert_eq!(offset, Some(1));

    let events = |u: &[Update]| -> Vec<String> {
        let [Update::Transaction(t)] = u else { panic!("one transaction: {u:?}") };
        t.events.iter().map(|e| match e {
            Event::Created(c) => format!("created {}", c.contract_id.0),
            Event::Archived(a) => format!("archived {}", a.contract_id.0),
            Event::Exercised(x) => format!("exercised {}", x.contract_id.0),
        }).collect()
    };
    let (delta, _) = reads::updates(&store, 0, 1, 100, &format(Shape::AcsDelta)).await.unwrap();
    assert_eq!(events(&delta), ["created k1"]);
    let (effects, _) = reads::updates(&store, 0, 1, 100, &format(Shape::LedgerEffects)).await.unwrap();
    assert_eq!(events(&effects), ["created t1", "exercised t1", "created k1"]);
    let (acs, _) = reads::active_contracts(&store, 1, &EventFormat::wildcard_for([p("alice")]), None, 100).await.unwrap();
    assert_eq!(acs.iter().map(|c| c.created_event.contract_id.0.as_str()).collect::<Vec<_>>(), ["k1"]);
}

/// Applies `tops` as sequence `seq` on the default domain, for alice, and returns its offset.
async fn apply(store: &ParticipantStore, seq: u64, tops: Vec<Action>) -> i64 {
    let mut meta = ApplyMeta { ledger_time: Some(0), hosted: Some([p("alice")].into()), ..Default::default() };
    for t in &tops {
        let result = matches!(t, Action::Exercise(_)).then_some(altcanton_model::Value::Unit);
        meta.push_top(t, vec![result], vec![]);
    }
    let (outcome, offset) = apply_views_with(store, &altcanton_model::DomainId::default_domain(), seq,
        Hash([seq as u8; 32]),
        altcanton_view::Evidence::request(altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([7; 32]), [7; 64])),
        &[p("alice")], tops, 0, None, Some(5), meta).await.unwrap();
    assert!(matches!(outcome, ApplyOutcome::Applied), "{outcome:?}");
    offset.unwrap()
}

/// Every contract id the ACS at `at` holds, read in pages of `limit`, each once.
async fn acs_ids(store: &ParticipantStore, at: i64, limit: usize) -> Vec<String> {
    let format = EventFormat::wildcard_for([p("alice")]);
    let (mut out, mut after) = (Vec::new(), None);
    loop {
        let (page, next) = reads::active_contracts(store, at, &format, after.as_ref(), limit).await.unwrap();
        out.extend(page.into_iter().map(|c| c.created_event.contract_id.0));
        match next { Some(c) => after = Some(c), None => break }
    }
    out.sort();
    let n = out.len();
    out.dedup();
    assert_eq!(out.len(), n, "a contract came back twice at {at}");
    out
}

/// #338: the ACS at an offset walks the contracts active at the ledger end, plus what
/// changed after the offset, and nothing of the history before it. Thirty contracts
/// created and archived before the read at 4 cost it nothing; a read at 1, when they
/// were active, reads them because they closed after it. A page of 7 crosses from the open
/// activations to the closed ones without losing or repeating a contract.
#[tokio::test]
async fn the_acs_reads_what_is_active_and_what_changed_since_not_the_history() {
    let server = TestServer::start().await;
    let store = ParticipantStore::connect("alice-node", &server.database("store").await).await.unwrap();
    store.bootstrap().await.unwrap();
    let old: Vec<String> = (0..30).map(|i| format!("a{i:02}")).collect();
    assert_eq!(apply(&store, 0, old.iter().map(|c| create(c)).collect()).await, 1);
    assert_eq!(apply(&store, 1, old.iter().map(|c| archive(c)).collect()).await, 2);
    assert_eq!(apply(&store, 2, vec![create("k1"), create("k2")]).await, 3);
    assert_eq!(apply(&store, 3, vec![archive("k1")]).await, 4);

    for limit in [100, 7, 1] {
        assert_eq!(acs_ids(&store, 4, limit).await, ["k2"]);
        assert_eq!(acs_ids(&store, 3, limit).await, ["k1", "k2"]);
        assert_eq!(acs_ids(&store, 2, limit).await, Vec::<String>::new());
        assert_eq!(acs_ids(&store, 1, limit).await, old);
        assert_eq!(acs_ids(&store, 0, limit).await, Vec::<String>::new());
    }
    // At the end: k2's open activation, and no closed one after 4.
    assert_eq!(reads::active_contracts_rows_read(&store, 4, 100).await.unwrap(), 1);
    // At 3: k2, and k1, closed at 4.
    assert_eq!(reads::active_contracts_rows_read(&store, 3, 100).await.unwrap(), 2);
    // At 1: k2 (opened at 3, walked past), the thirty closed at 2, and k1 (opened at 3,
    // walked past).
    assert_eq!(reads::active_contracts_rows_read(&store, 1, 100).await.unwrap(), 32);
}

/// #338: a store that applied updates before activation facts were written would read an
/// empty ACS, so it is refused at startup. A fresh store starts, and starts again.
#[tokio::test]
async fn a_store_that_applied_updates_before_activation_facts_is_refused() {
    let server = TestServer::start().await;
    let store = ParticipantStore::connect("alice-node", &server.database("store").await).await.unwrap();
    store.bootstrap().await.unwrap();
    apply(&store, 0, vec![create("k1")]).await;
    store.bootstrap().await.unwrap();
    // The mark a fresh store gets is what an older store lacks.
    altcanton_store::testing::query(&store.inner, "DELETE counter:['acs_facts']").await;
    let err = store.bootstrap().await.unwrap_err();
    assert!(err.to_string().contains("#338"), "{err}");
}

/// #338's review: the stream reads the ACS as it stood when it began. A contract archived
/// after the stream returned it does not come back from the closed records, and one archived
/// before the stream reached it is still returned, since it was active at the offset read.
/// Pages of 1 also cover a moved record inside a full page's key range (a02) and one beyond
/// its last key (a05).
#[tokio::test]
async fn updates_applied_while_the_acs_streams_change_nothing_it_returns() {
    let server = TestServer::start().await;
    for limit in [2, 1] {
        let store = ParticipantStore::connect("alice-node", &server.database(&format!("s{limit}")).await).await.unwrap();
        store.bootstrap().await.unwrap();
        let ids: Vec<String> = (0..6).map(|i| format!("a{i:02}")).collect();
        assert_eq!(apply(&store, 0, ids.iter().map(|c| create(c)).collect()).await, 1);
        let format = EventFormat::wildcard_for([p("alice")]);
        let (mut seen, mut after) = (Vec::new(), None);
        while seen.len() < 2 {
            let (page, next) = reads::active_contracts(&store, 1, &format, after.as_ref(), limit).await.unwrap();
            seen.extend(page.into_iter().map(|c| c.created_event.contract_id.0));
            after = next;
        }
        assert_eq!(seen, ["a00", "a01"]);
        // One already returned, two not reached yet, and a new contract the read must not see.
        apply(&store, 1, vec![archive("a00"), archive("a02"), archive("a05"), create("n1")]).await;
        while let Some(c) = after {
            let (page, next) = reads::active_contracts(&store, 1, &format, Some(&c), limit).await.unwrap();
            seen.extend(page.into_iter().map(|c| c.created_event.contract_id.0));
            after = next;
        }
        // Order within a page is not promised; each contract once is.
        seen.sort();
        assert_eq!(seen, ids, "pages of {limit}");
        // A stream begun now reads the new state.
        assert_eq!(acs_ids(&store, 2, limit).await, ["a01", "a03", "a04", "n1"]);
        assert_eq!(acs_ids(&store, 1, limit).await, ids);
    }
}

/// #338's review: a contract this node only witnesses, through an exercise above its create,
/// is never in its ACS and is not told of its archive, so it opens no activation record.
#[tokio::test]
async fn a_contract_seen_only_as_a_witness_opens_no_record() {
    let server = TestServer::start().await;
    let store = ParticipantStore::connect("alice-node", &server.database("store").await).await.unwrap();
    store.bootstrap().await.unwrap();
    let mut bobs = match create("w1") { Action::Create(c) => c, _ => unreachable!() };
    bobs.signatories = NonEmpty::one(p("bob"));
    let exercise = Action::Exercise(Exercise { target: ContractId("t0".into()), choice: "Make".into(),
        actors: NonEmpty::one(p("alice")), choice_observers: vec![], argument: fm! {}, consuming: false,
        consequences: vec![Action::Create(bobs)], interface: None });
    let tops = vec![create("t0"), exercise];
    let mut meta = ApplyMeta { ledger_time: Some(0), hosted: Some([p("alice")].into()), ..Default::default() };
    meta.push_top(&tops[0], vec![None], vec![]);
    meta.push_top(&tops[1], vec![Some(altcanton_model::Value::Unit), None], vec![]);
    let (outcome, _) = apply_views_with(&store, &altcanton_model::DomainId::default_domain(), 0, Hash([3; 32]),
        altcanton_view::Evidence::request(altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([7; 32]), [7; 64])),
        &[p("alice")], tops, 0, None, Some(5), meta).await.unwrap();
    assert!(matches!(outcome, ApplyOutcome::Applied), "{outcome:?}");
    // alice witnessed w1's create.
    assert_eq!(altcanton_store::testing::count(&store.inner, "SELECT id FROM created:w1 WHERE witnesses CONTAINS 'alice'").await, 1);
    assert_eq!(altcanton_store::testing::count(&store.inner, "SELECT id FROM active").await, 1, "t0 only");
    assert_eq!(acs_ids(&store, 1, 100).await, ["t0"]);
}
