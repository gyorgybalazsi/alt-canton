use altcanton_participant::client as participant;
use altcanton_proto::{
    Envelope, SequencedMessage, SequencerClient, SequencerServer, SubmitRequest, SubscribeRequest,
};
use altcanton_model::Topology;
use altcanton_sync::{SequencerHandle, SequencerService};
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tonic::transport::Server;

async fn start_server() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = SequencerHandle::spawn(1024);
    let svc = SequencerService::new(handle, Topology::parse("alice=p1").unwrap());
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
        .subscribe(SubscribeRequest { subscriber: "A".into(), parties: vec![] })
        .await
        .unwrap()
        .into_inner();
    let mut b = cb
        .subscribe(SubscribeRequest { subscriber: "B".into(), parties: vec![] })
        .await
        .unwrap()
        .into_inner();

    // Submit 6 messages from a separate client.
    let mut cs = SequencerClient::connect(addr.clone()).await.unwrap();
    for i in 0..6u8 {
        let resp = cs
            .submit(SubmitRequest { sender: "S".into(), envelopes: vec![Envelope::broadcast(vec![i])] })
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
        .subscribe(SubscribeRequest { subscriber: "A".into(), parties: vec![] })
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
    let svc = SequencerService::new(handle, Topology::parse("alice=p1").unwrap());
    let rt = tokio::runtime::Runtime::new().unwrap();

    let status = rt
        .block_on(svc.submit(tonic::Request::new(SubmitRequest {
            sender: "p1".into(),
            envelopes: vec![Envelope::broadcast(vec![1])],
        })))
        .expect_err("a stopped sequencer assigns nothing");

    assert_eq!(status.code(), tonic::Code::Unavailable, "{status}");
}
