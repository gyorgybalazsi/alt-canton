//! `Orderer` for the synchronizer's gRPC client, against a real synchronizer.

use altcanton_chain::{OrderError, Orderer};
use altcanton_model::Topology;
use altcanton_proto::{Envelope, SequencerClient, SequencerServer};
use altcanton_sync::{SequencerHandle, SequencerService};
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tonic::transport::{Endpoint, Server};

/// A synchronizer on a free port. The handle comes back too, so a test can watch the order it
/// delivers as well as the sequence the client reads.
async fn start_synchronizer() -> (String, SequencerHandle) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = SequencerHandle::spawn(64);
    let svc = SequencerService::new(handle.clone(), Topology::parse("alice=p1").unwrap());
    tokio::spawn(async move {
        Server::builder()
            .add_service(SequencerServer::new(svc))
            .serve_with_incoming(TcpListenerStream::new(listener))
            .await
            .unwrap();
    });
    (format!("http://{addr}"), handle)
}

/// **Two submits, so a constant cannot pass.** An implementation returning the first sequence
/// for every call reads 0 twice. The watcher proves the sequence returned is the one delivered,
/// under the sender the caller named.
#[tokio::test]
async fn the_grpc_client_returns_the_sequence_the_synchronizer_delivers() {
    let (addr, handle) = start_synchronizer().await;
    let mut watcher = handle.subscribe("watcher".into()).await;
    let client = SequencerClient::connect(addr).await.unwrap();

    let first = Orderer::submit(&client, "p1".into(), vec![Envelope::broadcast(vec![1])]).await.unwrap();
    let second = Orderer::submit(&client, "p1".into(), vec![Envelope::broadcast(vec![2])]).await.unwrap();

    assert_eq!((first, second), (0, 1));
    for (expected, payload) in [(0u64, vec![1u8]), (1, vec![2])] {
        let m = watcher.recv().await.unwrap();
        assert_eq!(m.sequence, expected);
        assert_eq!(m.sender, "p1");
        assert_eq!(m.envelopes[0].payload, payload);
    }
}

/// **A port bound and released, so nothing listens there.** `connect_lazy` defers the dial to the
/// first call, which is what makes the failure land in `submit` rather than in the connect.
#[tokio::test]
async fn an_unreachable_synchronizer_is_an_rpc_error() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);
    let channel = Endpoint::from_shared(format!("http://{addr}")).unwrap().connect_lazy();
    let client = SequencerClient::new(channel);

    let err = Orderer::submit(&client, "p1".into(), vec![Envelope::broadcast(vec![1])])
        .await
        .expect_err("nothing listens at that address");

    match err {
        OrderError::Rpc(status) => assert_eq!(status.code(), tonic::Code::Unavailable, "{status}"),
        other => panic!("expected an RPC error, got {other:?}"),
    }
}
