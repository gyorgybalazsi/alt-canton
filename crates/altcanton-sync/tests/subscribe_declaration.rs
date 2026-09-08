//! §19 point 14's subscribe check, over a real gRPC service.
//!
//! The comparison is over sets, so two of these six declare the same set in a
//! shape a list comparison would refuse. **No test here asserts anything about
//! the mediator's own subscription.** It subscribes on the actor directly
//! (`altcanton-sync/src/main.rs`), never through `SequencerService`, so an
//! assertion about it would exercise a path it does not take.

use altcanton_model::Topology;
use altcanton_proto::{SequencerClient, SequencerServer, SubscribeRequest};
use altcanton_sync::{SequencerHandle, SequencerService};
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tonic::transport::Server;

/// A synchronizer whose map places alice and carol on p1, and bob on p2.
async fn start() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = SequencerHandle::spawn(1024);
    let svc = SequencerService::new(handle, Topology::parse("alice=p1,carol=p1,bob=p2").unwrap());
    tokio::spawn(async move {
        Server::builder()
            .add_service(SequencerServer::new(svc))
            .serve_with_incoming(TcpListenerStream::new(listener))
            .await
            .unwrap();
    });
    format!("http://{addr}")
}

async fn subscribe(addr: &str, id: &str, parties: &[&str]) -> Result<(), tonic::Status> {
    let mut c = SequencerClient::connect(addr.to_string()).await.unwrap();
    c.subscribe(SubscribeRequest {
        subscriber: id.to_string(),
        parties: parties.iter().map(|s| s.to_string()).collect(),
    })
    .await
    .map(|_| ())
}

#[tokio::test]
async fn a_node_declaring_another_participants_party_is_refused() {
    let addr = start().await;
    let err = subscribe(&addr, "p1", &["alice", "carol", "bob"]).await.unwrap_err();
    assert_eq!(err.code(), tonic::Code::FailedPrecondition);
}

/// A subset is the silent-witness failure §13 names: the node subscribes, and
/// every view for the party it forgot goes to it and is never applied.
#[tokio::test]
async fn a_node_declaring_a_subset_of_its_own_row_is_refused() {
    let addr = start().await;
    let err = subscribe(&addr, "p1", &["alice"]).await.unwrap_err();
    assert_eq!(err.code(), tonic::Code::FailedPrecondition);
}

#[tokio::test]
async fn a_node_declaring_exactly_its_row_subscribes() {
    let addr = start().await;
    subscribe(&addr, "p1", &["alice", "carol"]).await.unwrap();
}

/// `--parties` is a comma-split string that does not sort, so the comparison
/// is over sets. A list comparison reddens this test and no other.
#[tokio::test]
async fn a_node_declaring_its_row_in_another_order_subscribes() {
    let addr = start().await;
    subscribe(&addr, "p1", &["carol", "alice"]).await.unwrap();
}

/// `--parties` does not deduplicate either.
#[tokio::test]
async fn a_node_naming_one_party_twice_subscribes() {
    let addr = start().await;
    subscribe(&addr, "p1", &["alice", "carol", "alice"]).await.unwrap();
}

/// 3a's transport-only mode, which §19 point 14 keeps on purpose.
#[tokio::test]
async fn a_node_declaring_no_parties_subscribes() {
    let addr = start().await;
    subscribe(&addr, "observer", &[]).await.unwrap();
}

/// **Half of the accept in §19 point 14.** Only the declaring participant's
/// own row is checked, so a node whose map is wrong about *another*
/// participant still subscribes clean. The map that matters here is p1's own,
/// which the synchronizer never sees — this side can only show the admission.
///
/// **The other half is `a_wrong_row_for_another_participant_misroutes_its_view`**
/// in `crates/altcanton-participant/tests/request_envelopes.rs`, which shows
/// the misrouting the admission permits. Neither test is the accept on its
/// own: this one alone is indistinguishable from
/// `a_node_declaring_exactly_its_row_subscribes` above.
#[tokio::test]
async fn a_node_whose_own_row_is_right_subscribes_whatever_else_its_map_says() {
    let addr = start().await;
    subscribe(&addr, "p1", &["alice", "carol"]).await.unwrap();
}
