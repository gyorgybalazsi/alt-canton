use altcanton_proto::{Envelope, SequencerClient, SequencerServer, SubmitRequest, SubscribeRequest};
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
async fn submit_then_receive_over_grpc() {
    let addr = start_server().await;
    let mut client = SequencerClient::connect(addr).await.unwrap();

    // Subscribe first (live-only); registration-before-response makes this
    // race-free. `into_inner()` drops the borrow of `client`, so the subsequent
    // `submit` on the same client needs no clone.
    let mut stream = client
        .subscribe(SubscribeRequest { subscriber: "p1".into(), parties: vec![] })
        .await
        .unwrap()
        .into_inner();

    let resp = client
        .submit(SubmitRequest { sender: "p1".into(), envelopes: vec![Envelope::broadcast(vec![9])] })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(resp.sequence, 0);

    let msg = stream.message().await.unwrap().unwrap();
    assert_eq!(msg.sequence, 0);
    assert_eq!(msg.sender, "p1");
    assert_eq!(msg.envelopes.len(), 1);
    assert_eq!(msg.envelopes[0].payload, vec![9]);
}
