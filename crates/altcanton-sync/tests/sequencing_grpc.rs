use altcanton_participant::client as participant;
use altcanton_proto::{
    Envelope, SequencedMessage, SequencerClient, SequencerServer, SubmitRequest, SubscribeRequest,
};
use altcanton_sync::{SequencerHandle, SequencerService};
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tonic::transport::Server;

async fn start_server() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = SequencerHandle::spawn(1024);
    let svc = SequencerService::new(handle);
    tokio::spawn(async move {
        Server::builder()
            .add_service(SequencerServer::new(svc))
            .serve_with_incoming(TcpListenerStream::new(listener))
            .await
            .unwrap();
    });
    format!("http://{addr}")
}

#[tokio::test]
async fn two_subscribers_observe_identical_order_over_grpc() {
    let addr = start_server().await;

    // Subscriber A via the generated client; subscriber B via the participant
    // crate's connect (so the participant client path is exercised over the wire).
    let mut ca = SequencerClient::connect(addr.clone()).await.unwrap();
    let mut cb = participant::connect(addr.clone()).await.unwrap();

    // Both subscribe BEFORE any submit (live-only). Registration-before-response
    // guarantees each Subscribe call returns only once registered, so no submit
    // is missed.
    let mut a = ca
        .subscribe(SubscribeRequest { subscriber: "A".into() })
        .await
        .unwrap()
        .into_inner();
    let mut b = cb
        .subscribe(SubscribeRequest { subscriber: "B".into() })
        .await
        .unwrap()
        .into_inner();

    // Submit 6 messages from a separate client.
    let mut cs = SequencerClient::connect(addr.clone()).await.unwrap();
    for i in 0..6u8 {
        let resp = cs
            .submit(SubmitRequest { sender: "S".into(), envelopes: vec![Envelope::broadcast(vec![i])],
                nullifiers: vec![], release: None, max_record_time: None })
            .await
            .unwrap()
            .into_inner();
        assert_eq!(resp.sequence, i as u64); // criterion 2: monotonic gap-free
    }

    // Drain 6 from each subscriber.
    let mut va = Vec::new();
    let mut vb = Vec::new();
    for _ in 0..6 {
        va.push(a.message().await.unwrap().unwrap());
    }
    for _ in 0..6 {
        vb.push(b.message().await.unwrap().unwrap());
    }

    // Criterion 1: both subscribers observe the identical total order (agreement).
    let key = |m: &SequencedMessage| {
        (m.sequence, m.sender.clone(), m.envelopes.iter().map(|e| e.payload.clone()).collect::<Vec<_>>())
    };
    assert_eq!(
        va.iter().map(key).collect::<Vec<_>>(),
        vb.iter().map(key).collect::<Vec<_>>(),
        "both subscribers must observe the identical total order"
    );
    // Criteria 2 + 3: gap-free 0..6, every submission delivered to every subscriber.
    assert_eq!(
        va.iter().map(|m| m.sequence).collect::<Vec<_>>(),
        (0..6).collect::<Vec<u64>>()
    );
}

#[tokio::test]
async fn participant_client_submit_delivered_over_grpc() {
    let addr = start_server().await;

    // A subscriber via the generated client.
    let mut ca = SequencerClient::connect(addr.clone()).await.unwrap();
    let mut a = ca
        .subscribe(SubscribeRequest { subscriber: "A".into() })
        .await
        .unwrap()
        .into_inner();

    // A participant submits the way the participant crate does, through `Orderer`
    // on its connected client — exercises the participant Submit path over real
    // gRPC (spec §5). The trait by its full path: imported, it would capture
    // `cs.submit(SubmitRequest { .. })` above.
    let pc = participant::connect(addr.clone()).await.unwrap();
    let seq = altcanton_chain::Orderer::submit(&pc, "P".into(), vec![Envelope::broadcast(vec![42])])
        .await
        .unwrap();
    assert_eq!(seq, 0);

    let m = a.message().await.unwrap().unwrap();
    assert_eq!(m.sequence, 0);
    assert_eq!(m.sender, "P");
    assert_eq!(m.envelopes.len(), 1);
    assert_eq!(m.envelopes[0].payload, vec![42]);
}

/// **The service answers a stopped sequencer with `Unavailable`**, where the
/// handle used to panic. The service is called directly rather than over a socket:
/// the stopped actor needs a dropped runtime, and a server on that runtime would be
/// dropped with it.
#[test]
fn a_stopped_sequencer_answers_submit_with_unavailable() {
    use altcanton_proto::Sequencer;
    let doomed = tokio::runtime::Runtime::new().unwrap();
    let handle = doomed.block_on(async { SequencerHandle::spawn(8) });
    drop(doomed);
    let svc = SequencerService::new(handle);
    let rt = tokio::runtime::Runtime::new().unwrap();

    let status = rt
        .block_on(svc.submit(tonic::Request::new(SubmitRequest {
            sender: "p1".into(),
            envelopes: vec![Envelope::broadcast(vec![1])],
            nullifiers: vec![],
            release: None, max_record_time: None
        })))
        .expect_err("a stopped sequencer assigns nothing");

    assert_eq!(status.code(), tonic::Code::Unavailable, "{status}");
}

/// Piece 4 over the wire. A refusal crosses gRPC as the same `OrderError` the
/// in-process sequencer returns, and it takes no sequence: the plain batch after
/// it is still sequence 1.
#[tokio::test]
async fn the_lock_set_refuses_over_grpc_and_the_refusal_keeps_its_variant() {
    use altcanton_chain::{OrderError, OrderItem, Orderer, Release};
    use altcanton_validation::Hash;
    let addr = start_server().await;
    let pc = participant::connect(addr.clone()).await.unwrap();
    let take = |n: u8| OrderItem { sender: "P".into(), envelopes: vec![], nullifiers: vec![Hash([n; 32])],
        release: None, max_record_time: None };

    assert_eq!(Orderer::order(&pc, take(7)).await.unwrap(), 0);
    match Orderer::order(&pc, take(7)).await {
        Err(OrderError::Conflict { nullifier }) => assert_eq!(nullifier, Hash([7; 32])),
        other => panic!("expected a conflict, got {other:?}"),
    }
    let mut dup = take(8);
    dup.nullifiers.push(Hash([8; 32]));
    assert!(matches!(Orderer::order(&pc, dup).await,
        Err(OrderError::DuplicateNullifier { nullifier }) if nullifier == Hash([8; 32])));
    let not_mediator = OrderItem { sender: "P".into(), envelopes: vec![], nullifiers: vec![],
        release: Some(Release { holder: 0, nullifiers: vec![] }), max_record_time: None };
    assert!(matches!(Orderer::order(&pc, not_mediator).await,
        Err(OrderError::NotTheMediator { sender }) if sender == "P"));
    let stale = OrderItem { sender: "mediator".into(), envelopes: vec![], nullifiers: vec![],
        release: Some(Release { holder: 5, nullifiers: vec![] }), max_record_time: None };
    assert!(matches!(Orderer::order(&pc, stale).await, Err(OrderError::StaleRelease { release: 5 })));
    // Four refusals, and not one of them took a sequence.
    assert_eq!(Orderer::submit(&pc, "P".into(), vec![]).await.unwrap(), 1);
}

/// The ledger time design, L8, over the wire. An item whose `max_record_time` has passed is
/// refused as `OrderedTooLate`, naming its maximum, takes no sequence, and takes no lock: a
/// later item consuming the same contract is ordered. One whose maximum is still ahead is
/// ordered as any other.
#[tokio::test]
async fn an_item_past_its_max_record_time_is_refused_over_grpc_and_takes_nothing() {
    use altcanton_chain::{OrderError, OrderItem, Orderer};
    use altcanton_validation::Hash;
    let addr = start_server().await;
    let pc = participant::connect(addr.clone()).await.unwrap();
    let now = altcanton_chain::wall_clock_micros();
    let take = |max: i64| OrderItem { sender: "P".into(), envelopes: vec![], nullifiers: vec![Hash([7; 32])],
        release: None, max_record_time: Some(max) };
    let past = now - 1_000_000;
    match Orderer::order(&pc, take(past)).await {
        Err(OrderError::OrderedTooLate { max_record_time }) => assert_eq!(max_record_time, past),
        other => panic!("expected a late refusal, got {other:?}"),
    }
    assert_eq!(Orderer::order(&pc, take(now + 3_600_000_000)).await.unwrap(), 0,
        "the refused item took neither a sequence nor the lock");
}

/// Piece 4, N6: a subscriber reads the item's nullifiers and release whatever its
/// envelopes, because the mediator's N15 tracking reads them off every sequence.
#[tokio::test]
async fn every_subscriber_receives_the_items_nullifiers_and_release() {
    use altcanton_chain::{OrderItem, Orderer, Release};
    use altcanton_proto::order::nullifiers_from_wire;
    use altcanton_validation::Hash;
    let addr = start_server().await;
    let mut ca = SequencerClient::connect(addr.clone()).await.unwrap();
    let mut a = ca.subscribe(SubscribeRequest { subscriber: "A".into() }).await.unwrap().into_inner();
    let pc = participant::connect(addr.clone()).await.unwrap();
    let three = vec![Hash([1; 32]), Hash([2; 32]), Hash([3; 32])];
    Orderer::order(&pc, OrderItem { sender: "P".into(), envelopes: vec![Envelope::to(vec!["B".into()], vec![1])],
        nullifiers: three.clone(), release: None, max_record_time: None }).await.unwrap();
    Orderer::order(&pc, OrderItem { sender: "mediator".into(), envelopes: vec![], nullifiers: vec![],
        release: Some(Release { holder: 0, nullifiers: vec![] }), max_record_time: None }).await.unwrap();
    let first = a.message().await.unwrap().unwrap();
    assert!(first.envelopes.is_empty(), "the envelope was addressed to B");
    assert_eq!(nullifiers_from_wire(&first.nullifiers).unwrap(), three);
    assert_eq!(first.release, None);
    let second = a.message().await.unwrap().unwrap();
    assert_eq!(second.release, Some(0));
}
