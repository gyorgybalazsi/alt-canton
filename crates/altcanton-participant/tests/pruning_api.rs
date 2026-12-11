//! #254 on the wire: the `PruningService` over a store written by hand, served
//! in-process. A refused `Prune` names the domain, the bound and the largest safe offset;
//! one the gate allows prunes and moves the store's mark; the no-wait
//! calls change what the gate waits for; and a domain no `--domain` names still counts,
//! with its tolerance read from the store. Needs the `surreal` program.

use altcanton_model::transaction::{Action, Create};
use altcanton_model::{fm, CodeRef, ContractId, DomainId, NonEmpty, PartyId, Topology};
use altcanton_participant::pruning::PruningApi;
use altcanton_participant::topology::Topologies;
use altcanton_proto::pruning::get_safe_pruning_offset_response::Response as Safe;
use altcanton_proto::pruning::pruning_service_client::PruningServiceClient;
use altcanton_proto::pruning::pruning_service_server::PruningServiceServer;
use altcanton_proto::pruning::{self as pb, SafeToPruneCommitmentState};
use altcanton_store::testing::TestServer;
use altcanton_validation::commitment::{Period, PeriodState};
use altcanton_validation::Hash;
use altcanton_view::commitment::{save_commitments, CommitmentWrite};
use altcanton_view::{apply_views_with, ApplyMeta, ApplyOutcome, ParticipantStore};
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tonic::transport::{Channel, Server};
use tonic::Code;

const S: i64 = 1_000_000; // one second, in microseconds

fn p(s: &str) -> PartyId { PartyId(s.into()) }
fn dom(s: &str) -> DomainId { DomainId::new(s).unwrap() }

async fn apply(store: &ParticipantStore, domain: &DomainId, seq: u64, record_time: i64) -> i64 {
    let top = Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0,
        package: altcanton_model::PackageId([7; 32]), contract_id: ContractId(format!("{domain}-{seq}")),
        code_ref: CodeRef::new("m", "T"), signatories: NonEmpty::one(p("alice")), observers: vec![],
        arguments: fm! {"v" => 1i64} });
    let mut meta = ApplyMeta { ledger_time: Some(0), hosted: Some([p("alice")].into()), ..Default::default() };
    meta.push_top(&top, vec![None], vec![]);
    let (outcome, offset) = apply_views_with(store, domain, seq, Hash([seq as u8; 32]),
        altcanton_view::Evidence::request(altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([7; 32]), [7; 64])),
        &[p("alice")], vec![top], 0, None, Some(record_time), meta).await.unwrap();
    assert!(matches!(outcome, ApplyOutcome::Applied), "{outcome:?}");
    offset.unwrap()
}

async fn serve(api: PruningApi) -> PruningServiceClient<Channel> {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(Server::builder().add_service(PruningServiceServer::new(api))
        .serve_with_incoming(TcpListenerStream::new(listener)));
    PruningServiceClient::connect(format!("http://{addr}")).await.unwrap()
}

fn prune(offset: i64) -> pb::PruneRequest {
    pb::PruneRequest { prune_up_to: offset, counter_participants_commitments_state: None }
}

fn meta(s: &tonic::Status, key: &str) -> String {
    s.metadata().get(key).map(|v| v.to_str().unwrap().to_string()).unwrap_or_default()
}

#[tokio::test]
async fn the_pruning_service_gates_every_domain_and_honours_the_no_wait_list() {
    let server = TestServer::start().await;
    let store = ParticipantStore::connect("alice-node", &server.database("prune").await).await.unwrap();
    store.bootstrap().await.unwrap();
    let (a, gone) = (dom("domain-a"), dom("gone"));
    assert_eq!(apply(&store, &a, 0, 100 * S).await, 1);
    assert_eq!(apply(&store, &a, 1, 200 * S).await, 2);
    assert_eq!(apply(&store, &gone, 0, 50 * S).await, 3);
    assert_eq!(apply(&store, &a, 2, 300 * S).await, 4);
    assert_eq!(apply(&store, &a, 3, 400 * S).await, 5);
    assert_eq!(apply(&store, &gone, 1, 500 * S).await, 6);
    // p2 owes domain-a a commitment from 150 s on; "gone" has a checkpoint and no peer.
    let owed = [Period { from_exclusive: 150 * S, to_inclusive: 10_000 * S, digest: Hash([1; 32]),
        state: PeriodState::Outstanding }];
    save_commitments(&store.inner, &a, &CommitmentWrite { e_prev: Some(10_000 * S),
        periods: vec![("p2".into(), &owed[..])], ..Default::default() }).await.unwrap();
    save_commitments(&store.inner, &gone, &CommitmentWrite { e_prev: Some(10_000 * S), ..Default::default() })
        .await.unwrap();

    // Only domain-a is configured. Its tolerance and gone's are both the default 60 s. The
    // earliest `record time - tolerance` is domain-a's, 340 s, so each domain's updates stamped
    // at or after 340 s - 60 s = 280 s are unsafe (issue #407).
    let topologies = Topologies::from_genesis([(a.clone(), Topology::genesis())]);
    let store_api = ParticipantStore { inner: store.inner.clone(), node: store.node.clone() };
    let mut client = serve(PruningApi::new(store_api, topologies.clone())).await;

    // domain-a's first unsafe update is offset 2, stamped 200 s, past p2's clean time 150 s.
    let refused = client.prune(prune(2)).await.unwrap_err();
    assert_eq!(refused.code(), Code::FailedPrecondition, "{refused:?}");
    assert_eq!((meta(&refused, "domain"), meta(&refused, "bound"), meta(&refused, "largest_safe_offset")),
        ("domain-a".into(), "acs_commitments".into(), "1".into()));
    assert!(refused.message().contains("domain domain-a, bound acs_commitments, largest safe offset 1"),
        "{}", refused.message());
    client.prune(prune(1)).await.unwrap();
    assert_eq!(altcanton_view::prune::marks(&store).await.unwrap(),
        altcanton_view::prune::Marks { started: 1, done: 1 });
    assert_eq!(client.prune(prune(0)).await.unwrap_err().code(), Code::InvalidArgument);
    let past = client.prune(prune(7)).await.unwrap_err();
    assert_eq!((past.code(), meta(&past, "bound"), meta(&past, "domain")),
        (Code::FailedPrecondition, "after_ledger_end".into(), String::new()));
    let safe = |state: Option<SafeToPruneCommitmentState>| pb::GetSafePruningOffsetRequest {
        before_or_at: i64::MAX, ledger_end: 6, counter_participants_commitments_state: state.map(|s| s as i32) };
    let got = client.get_safe_pruning_offset(safe(None)).await.unwrap().into_inner().response;
    assert_eq!(got, Some(Safe::SafePruningOffset(1)));
    // ALL accepts p2's outstanding period: the ledger time bounds remain, domain-a's at its
    // offset 4 (300 s is past the 280 s threshold) and gone's at offset 6.
    let got = client.get_safe_pruning_offset(safe(Some(SafeToPruneCommitmentState::All))).await.unwrap().into_inner();
    assert_eq!(got.response, Some(Safe::SafePruningOffset(3)));
    let none = pb::GetSafePruningOffsetRequest { before_or_at: 49 * S, ..safe(None) };
    assert!(matches!(client.get_safe_pruning_offset(none).await.unwrap().into_inner().response,
        Some(Safe::NoSafePruningOffset(_))));

    // Not waiting for p2 on domain-a lifts its commitment bound. Offset 3, on "gone", is
    // then safe only because gone's tolerance was read from the store: without one,
    // nothing on any domain would be.
    client.set_no_wait_commitments_from(pb::SetNoWaitCommitmentsFromRequest {
        counter_participant_ids: vec!["p2".into()], synchronizer_ids: vec!["domain-a".into()] }).await.unwrap();
    client.prune(prune(3)).await.unwrap();
    let refused = client.prune(prune(4)).await.unwrap_err();
    assert_eq!((meta(&refused, "domain"), meta(&refused, "bound"), meta(&refused, "largest_safe_offset")),
        ("domain-a".into(), "ledger_time".into(), "3".into()));

    // The list as Canton reports it: p2 ignored on domain-a; a participant the request names
    // on a domain it names, and not on the list, is not ignored.
    let got = client.get_no_wait_commitments_from(pb::GetNoWaitCommitmentsFromRequest {
        synchronizer_ids: vec![], participant_uids: vec![] }).await.unwrap().into_inner();
    let setup = |p: &str, ds: &[&str]| pb::WaitCommitmentsSetup { counter_participant_uid: p.into(),
        synchronizers: Some(pb::Synchronizers { synchronizer_ids: ds.iter().map(|d| d.to_string()).collect() }) };
    assert_eq!((got.ignored_participants, got.not_ignored_participants), (vec![setup("p2", &["domain-a"])], vec![]));
    let got = client.get_no_wait_commitments_from(pb::GetNoWaitCommitmentsFromRequest {
        synchronizer_ids: vec!["gone".into()], participant_uids: vec!["p9".into()] }).await.unwrap().into_inner();
    assert_eq!((got.ignored_participants, got.not_ignored_participants), (vec![], vec![setup("p9", &["gone"])]));

    // Waiting for p2 again restores the refusal.
    client.reset_no_wait_commitments_from(pb::ResetNoWaitCommitmentsFromRequest {
        counter_participant_ids: vec!["p2".into()], synchronizer_ids: vec!["domain-a".into()] }).await.unwrap();
    assert_eq!(meta(&client.prune(prune(3)).await.unwrap_err(), "bound"), "acs_commitments");
    let got = client.get_no_wait_commitments_from(pb::GetNoWaitCommitmentsFromRequest {
        synchronizer_ids: vec![], participant_uids: vec![] }).await.unwrap().into_inner();
    assert_eq!((got.ignored_participants, got.not_ignored_participants), (vec![], vec![setup("p2", &["domain-a"])]));

    // An unknown safe state is refused.
    let bad = client.prune(pb::PruneRequest { prune_up_to: 1, counter_participants_commitments_state: Some(9) })
        .await.unwrap_err();
    assert_eq!(bad.code(), Code::InvalidArgument);

    // A malformed domain id is refused.
    let bad = client.set_no_wait_commitments_from(pb::SetNoWaitCommitmentsFromRequest {
        counter_participant_ids: vec!["p2".into()], synchronizer_ids: vec!["".into()] }).await.unwrap_err();
    assert_eq!(bad.code(), Code::InvalidArgument);
}

/// #254, design section 7, on the wire: a read below the mark is Canton's
/// `PARTICIPANT_PRUNED_DATA_ACCESSED`, `FAILED_PRECONDITION` with the earliest offset in
/// `earliest_offset`, and `GetLatestPrunedOffsets` answers the mark in both of Canton's fields.
#[tokio::test]
async fn a_pruned_read_is_refused_with_its_earliest_offset_and_the_mark_is_reported() {
    use altcanton_proto::ledger::state_service_server::StateService;
    let server = TestServer::start().await;
    let store = ParticipantStore::connect("alice-node", &server.database("marks").await).await.unwrap();
    store.bootstrap().await.unwrap();
    let s = altcanton_participant::ledger_api::read_status(altcanton_view::reads::ReadError::Pruned { earliest: 3 });
    assert_eq!((s.code(), meta(&s, "earliest_offset")), (Code::FailedPrecondition, "3".into()));
    assert!(s.message().starts_with("PARTICIPANT_PRUNED_DATA_ACCESSED"), "{}", s.message());
    let (outcomes, _) = tokio::sync::broadcast::channel(4);
    let api = altcanton_participant::ledger_api::LedgerApi::new(
        ParticipantStore { inner: store.inner.clone(), node: store.node.clone() }, outcomes.subscribe());
    for (mark, want) in [(None, (0, 0)), (Some(5), (5, 5))] {
        if let Some(m) = mark { altcanton_view::prune::mark_started(&store, m).await.unwrap(); }
        let a = api.get_latest_pruned_offsets(tonic::Request::new(altcanton_proto::ledger::GetLatestPrunedOffsetsRequest {}))
            .await.unwrap().into_inner();
        assert_eq!((a.participant_pruned_up_to_inclusive, a.all_divulged_contracts_pruned_up_to_inclusive), want);
    }
}

/// Applies, on `domain` at `seq`, a transaction that creates a contract and archives it, so
/// a prune past it deletes it.
async fn apply_archived(store: &ParticipantStore, domain: &DomainId, seq: u64, record_time: i64) -> i64 {
    let cid = ContractId(format!("{domain}-x{seq}"));
    let create = Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0,
        package: altcanton_model::PackageId([7; 32]), contract_id: cid.clone(),
        code_ref: CodeRef::new("m", "T"), signatories: NonEmpty::one(p("alice")), observers: vec![],
        arguments: fm! {"v" => 1i64} });
    let archive = Action::Exercise(altcanton_model::transaction::Exercise { target: cid, choice: "Archive".into(),
        actors: NonEmpty::one(p("alice")), choice_observers: vec![], argument: fm! {}, consuming: true,
        consequences: vec![], interface: None });
    let mut meta = ApplyMeta { ledger_time: Some(0), hosted: Some([p("alice")].into()), ..Default::default() };
    meta.push_top(&create, vec![None], vec![]);
    meta.push_top(&archive, vec![Some(altcanton_model::Value::Unit)], vec![]);
    let (outcome, offset) = apply_views_with(store, domain, seq, Hash([seq as u8 + 100; 32]),
        altcanton_view::Evidence::request(altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([7; 32]), [7; 64])),
        &[p("alice")], vec![create, archive], 0, None, Some(record_time), meta).await.unwrap();
    assert!(matches!(outcome, ApplyOutcome::Applied), "{outcome:?}");
    offset.unwrap()
}

/// #254, found by review. The commitment step (section 6.3) runs in the apply worker, played
/// here by the test. While one prune waits on it, a second is refused as Canton's
/// `PARTICIPANT_PRUNING_IN_PROGRESS`, with an `ErrorInfo` in the status details. A step that
/// fails fails the call after the store step committed; the same prune again deletes nothing
/// more and hands the worker the same record times, though the updates they were read from
/// are gone. A refused prune deletes nothing.
#[tokio::test]
async fn a_failed_commitment_step_is_retried_with_the_same_times() {
    use tonic_types::StatusExt;
    let server = TestServer::start().await;
    let store = ParticipantStore::connect("alice-node", &server.database("retry").await).await.unwrap();
    store.bootstrap().await.unwrap();
    let a = dom("domain-a");
    assert_eq!(apply_archived(&store, &a, 0, 100 * S).await, 1);
    assert_eq!(apply_archived(&store, &a, 1, 200 * S).await, 2);
    assert_eq!(apply(&store, &a, 2, 1_000 * S).await, 3);
    // A checkpoint past every update, and no counter-participant.
    save_commitments(&store.inner, &a, &CommitmentWrite { e_prev: Some(10_000 * S), ..Default::default() })
        .await.unwrap();
    let topologies = Topologies::from_genesis([(a.clone(), Topology::genesis())]);
    topologies.mark_seen_for_test(&a, 2);
    let (control, mut worker) = tokio::sync::mpsc::channel(1);
    let api = PruningApi::new(ParticipantStore { inner: store.inner.clone(), node: store.node.clone() }, topologies)
        .with_control(control);
    let mut client = serve(api).await;
    let transactions = || altcanton_store::testing::count(&store.inner, "SELECT id FROM transaction");

    // Offset 3 is within the ledger time bound of the latest update: refused, nothing deleted.
    let refused = client.prune(prune(3)).await.unwrap_err();
    assert_eq!(refused.get_error_details().error_info().map(|i| i.reason.clone()), Some("UNSAFE_TO_PRUNE".into()));
    assert_eq!(transactions().await, 3);

    let mut first = client.clone();
    let mut call = tokio::spawn(async move { first.prune(prune(2)).await });
    let step = tokio::select! {
        s = worker.recv() => s.expect("the commitment step"),
        r = &mut call => panic!("the prune answered before its commitment step: {r:?}"),
    };
    assert_eq!(step.domain_times, vec![(a.clone(), 200 * S)]);
    let busy = client.prune(prune(2)).await.unwrap_err();
    assert_eq!(busy.code(), Code::FailedPrecondition);
    assert!(busy.message().starts_with("PARTICIPANT_PRUNING_IN_PROGRESS"), "{}", busy.message());
    assert_eq!(busy.get_error_details().error_info().map(|i| i.reason.clone()),
        Some("PARTICIPANT_PRUNING_IN_PROGRESS".into()));
    step.done.send(Err("the store timed out".into())).unwrap();
    assert_eq!(call.await.unwrap().unwrap_err().code(), Code::Unavailable);
    assert_eq!(transactions().await, 1);

    let mut again = client.clone();
    let call = tokio::spawn(async move { again.prune(prune(2)).await });
    let step = worker.recv().await.expect("the commitment step, again");
    assert_eq!(step.domain_times, vec![(a.clone(), 200 * S)], "the times of the first attempt");
    step.done.send(Ok(())).unwrap();
    call.await.unwrap().unwrap();
    assert_eq!(altcanton_view::prune::marks(&store).await.unwrap(),
        altcanton_view::prune::Marks { started: 2, done: 2 });

    // And the read error carries its offset in the details too.
    let s = altcanton_participant::ledger_api::read_status(altcanton_view::reads::ReadError::Pruned { earliest: 3 });
    let info = s.get_error_details().error_info().cloned().expect("an ErrorInfo");
    assert_eq!((info.reason.as_str(), info.metadata.get("earliest_offset").map(String::as_str)),
        ("PARTICIPANT_PRUNED_DATA_ACCESSED", Some("3")));
}

fn stored_params(tolerance_micros: i64) -> altcanton_validation::topology::SignedTopologyTransaction {
    use altcanton_model::topology::{Mapping, Op, TopologyTransaction};
    let tx = TopologyTransaction { op: Op::Replace, serial: 1, mapping: Mapping::DomainParameters {
        ledger_time_tolerance_micros: tolerance_micros, reconciliation_interval_secs: 60,
        signing_schemes: [altcanton_model::SigningScheme::Ed25519].into() } };
    altcanton_validation::topology::SignedTopologyTransaction { tx, signature: None, co_signatures: vec![] }
}

/// Issue #407, decision 2 and the dropped-domain criterion. A tolerance raised and then lowered
/// again still counts at its greatest, because an id pruned while it was high could be created
/// again under it; and a domain no `--domain` names, whose genesis this node does not hold and
/// whose stored history need not fold (a chain domain's does not), is read from its stored rows
/// all the same. The tolerance goes 300 s, then 5 s; the greatest is 300 s.
#[tokio::test]
async fn a_tolerance_that_was_raised_still_counts_after_it_is_lowered() {
    let server = TestServer::start().await;
    let store = ParticipantStore::connect("alice-node", &server.database("tol").await).await.unwrap();
    store.bootstrap().await.unwrap();
    let (cfg, dropped) = (dom("configured"), dom("dropped"));
    // The dropped domain alone carries the raise, so only reading its stored rows refuses.
    // Its offsets come first (1 to 4), the configured domain's after (5 to 8).
    for d in [&dropped, &cfg] {
        if d == &dropped {
            altcanton_view::apply_topology(&store, d, 0, &[stored_params(300 * S)], None, Some(10 * S)).await.unwrap();
            altcanton_view::apply_topology(&store, d, 1, &[stored_params(5 * S)], None, Some(20 * S)).await.unwrap();
        }
        for (i, t) in [100, 200, 300, 400].into_iter().enumerate() {
            apply(&store, d, 2 + i as u64, t * S).await;
        }
        save_commitments(&store.inner, d, &CommitmentWrite { e_prev: Some(10_000 * S), ..Default::default() })
            .await.unwrap();
    }
    // The dropped domain's history does not fold from any genesis: a hosting no participant admits.
    let unfoldable = altcanton_validation::topology::SignedTopologyTransaction {
        tx: altcanton_model::topology::TopologyTransaction { op: altcanton_model::topology::Op::Replace, serial: 1,
            mapping: altcanton_model::topology::Mapping::Member { id: "mediator".into(), key: None } },
        signature: None, co_signatures: vec![] };
    altcanton_view::apply_topology(&store, &dropped, 6, &[unfoldable], None, Some(410 * S)).await.unwrap();
    let topologies = Topologies::from_genesis([(cfg.clone(), Topology::genesis())]);
    let store_api = ParticipantStore { inner: store.inner.clone(), node: store.node.clone() };
    let mut client = serve(PruningApi::new(store_api, topologies)).await;
    // Heads: dropped 410 s (greatest tolerance 300 s), configured 400 s (the default 60 s). The
    // earliest `record time - tolerance` is 110 s, so the threshold is below every stamp and
    // nothing is safe. With the dropped domain read as the default it would be 340 s - 60 s =
    // 280 s, and offsets 1 and 2 would be safe.
    let refused = client.prune(prune(1)).await.unwrap_err();
    assert_eq!(refused.code(), Code::FailedPrecondition, "{refused:?}");
    assert_eq!((meta(&refused, "bound"), meta(&refused, "largest_safe_offset")), ("ledger_time".into(), "0".into()));
}
