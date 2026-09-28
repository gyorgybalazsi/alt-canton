//! The Solana submitter's refusals that happen before any network call. No validator, no relay.

use altcanton_chain::relay::{MemberKeys, MemberView};
use altcanton_chain::solana::{self, SolanaOrderer, Timing};
use altcanton_chain::{OrderError, Orderer};
use altcanton_proto::relay_proto::relay_client::RelayClient;
use altcanton_proto::Envelope;
use solana_client::nonblocking::rpc_client::RpcClient;
use solana_keypair::Keypair;
use solana_signer::Signer;
use solana_transaction_status_client_types::{UiReturnDataEncoding, UiTransactionReturnData};
use std::time::Duration;

const TIMING: Timing = Timing { finality_timeout: Duration::from_secs(5), poll_interval: Duration::from_millis(50) };

/// Nothing listens at either address, and no test here reaches a call that would dial one.
fn nowhere() -> (RelayClient<tonic::transport::Channel>, RpcClient) {
    (RelayClient::new(tonic::transport::Endpoint::from_static("http://127.0.0.1:9").connect_lazy()),
        RpcClient::new("http://127.0.0.1:9".into()))
}

/// **Piece 3 checks membership at each submit**, against the topology the batch is built over,
/// because a node admitted later starts before it is a member.
#[tokio::test]
async fn a_submitter_whose_id_the_topology_does_not_name_is_refused() {
    let key = Keypair::new();
    let keys = MemberKeys::new([("p2", Keypair::new().pubkey())]).unwrap();
    let (relay, rpc) = nowhere();
    let err = SolanaOrderer::new("p1".into(), key, Keypair::new().pubkey(), MemberView::fixed(keys), relay, rpc,
        TIMING).unwrap().submit("p1".into(), vec![Envelope::broadcast(b"x".to_vec())]).await.unwrap_err();
    assert!(matches!(&err, OrderError::NotAMember(m) if m.contains("p1 is not a member")), "{err}");
}

#[tokio::test]
async fn a_submitter_whose_keypair_is_not_its_ids_key_is_refused() {
    let keys = MemberKeys::new([("p1", Keypair::new().pubkey())]).unwrap();
    let (relay, rpc) = nowhere();
    let err = SolanaOrderer::new("p1".into(), Keypair::new(), Keypair::new().pubkey(), MemberView::fixed(keys),
        relay, rpc, TIMING).unwrap().submit("p1".into(), vec![Envelope::broadcast(b"x".to_vec())]).await
        .unwrap_err();
    assert!(matches!(&err, OrderError::NotAMember(m) if m.contains("not this keypair's")), "{err}");
}

fn orderer_with(relay: RelayClient<tonic::transport::Channel>, timing: Timing) -> SolanaOrderer {
    let key = Keypair::new();
    let keys = MemberKeys::new([("p1", key.pubkey()), ("p2", Keypair::new().pubkey())]).unwrap();
    SolanaOrderer::new("p1".into(), key, Keypair::new().pubkey(), MemberView::fixed(keys), relay, nowhere().1,
        timing).unwrap()
}

fn orderer() -> SolanaOrderer { orderer_with(nowhere().0, TIMING) }

#[tokio::test]
async fn a_submit_under_another_members_name_is_refused() {
    let err = orderer().submit("p2".into(), vec![Envelope::broadcast(b"x".to_vec())]).await.unwrap_err();
    assert!(matches!(&err, OrderError::WrongSender { sender, id } if sender == "p2" && id == "p1"), "{err}");
}

#[tokio::test]
async fn a_batch_naming_a_recipient_outside_the_map_is_refused_before_the_relay_is_called() {
    let err = orderer().submit("p1".into(), vec![Envelope::to(vec!["p9".into()], b"x".to_vec())])
        .await.unwrap_err();
    assert!(matches!(err, OrderError::Batch(_)), "{err}");
}

#[tokio::test]
async fn an_unreachable_relay_is_a_relay_error_and_nothing_is_sent() {
    let err = orderer().submit("p1".into(), vec![Envelope::broadcast(b"x".to_vec())]).await.unwrap_err();
    assert!(matches!(err, OrderError::Relay(_)), "{err}");
}

#[tokio::test]
async fn a_relay_that_never_answers_is_unresolved_before_any_transaction_exists() {
    // Accepts every connection and never writes a byte, so `Store` hangs until the deadline.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((socket, _)) = listener.accept().await { held.push(socket); }
    });
    let relay = RelayClient::new(tonic::transport::Endpoint::from_shared(format!("http://{addr}")).unwrap().connect_lazy());
    let timing = Timing { finality_timeout: Duration::from_millis(300), ..TIMING };
    // The outer timeout turns a missing deadline into a failure instead of a hang.
    let err = tokio::time::timeout(Duration::from_secs(5),
        orderer_with(relay, timing).submit("p1".into(), vec![Envelope::broadcast(b"x".to_vec())]))
        .await.expect("the finality timeout must bound a relay that never answers").unwrap_err();
    assert!(matches!(err, OrderError::Unresolved { signature: None }), "{err}");
}

fn return_data(program_id: &str, bytes: &[u8]) -> UiTransactionReturnData {
    use base64::Engine;
    UiTransactionReturnData { program_id: program_id.into(),
        data: (base64::engine::general_purpose::STANDARD.encode(bytes), UiReturnDataEncoding::Base64) }
}

#[test]
fn a_sequence_is_eight_little_endian_bytes_from_the_ordering_program() {
    let id = altcanton_chain::ORDERING_PROGRAM_ID;
    assert_eq!(solana::sequence_from_return_data(&return_data(id, &258u64.to_le_bytes())), Some(258));
    assert_eq!(solana::sequence_from_return_data(&return_data(id, &[0; 8])), Some(0));
}

#[test]
fn return_data_from_another_program_or_of_another_length_is_no_sequence() {
    let id = altcanton_chain::ORDERING_PROGRAM_ID;
    let other = Keypair::new().pubkey().to_string();
    assert_eq!(solana::sequence_from_return_data(&return_data(&other, &258u64.to_le_bytes())), None);
    assert_eq!(solana::sequence_from_return_data(&return_data(id, &[1; 7])), None);
    assert_eq!(solana::sequence_from_return_data(&return_data(id, &[1; 9])), None);
    let mut garbled = return_data(id, &[1; 8]);
    garbled.data.0 = "not base64!".into();
    assert_eq!(solana::sequence_from_return_data(&garbled), None);
}

/// A relay that has not folded any topology: every store answers `FailedPrecondition`.
struct Behind(std::sync::Arc<std::sync::atomic::AtomicUsize>);

#[tonic::async_trait]
impl altcanton_proto::relay_proto::relay_server::Relay for Behind {
    async fn store(&self, _: tonic::Request<altcanton_proto::relay_proto::StoreRequest>)
        -> Result<tonic::Response<altcanton_proto::relay_proto::StoreResponse>, tonic::Status>
    {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Err(tonic::Status::failed_precondition("the topology has not folded through sequence 0"))
    }
    async fn fetch(&self, _: tonic::Request<altcanton_proto::relay_proto::FetchRequest>)
        -> Result<tonic::Response<altcanton_proto::relay_proto::FetchResponse>, tonic::Status>
    {
        Err(tonic::Status::unimplemented("not in this test"))
    }
}

/// **A relay behind this node's topology is waited for, not reported** (piece 3, T8): it
/// catches up by reading the chain, so the submitter retries its store until the order's
/// deadline, and a timeout then proves nothing was sent.
#[tokio::test]
async fn a_relay_behind_the_topology_is_retried_until_the_deadline() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let stores = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let relay = altcanton_proto::relay_proto::relay_server::RelayServer::new(Behind(stores.clone()));
    tokio::spawn(tonic::transport::Server::builder().add_service(relay)
        .serve_with_incoming(tokio_stream::wrappers::TcpListenerStream::new(listener)));
    let client = RelayClient::new(tonic::transport::Endpoint::from_shared(format!("http://{addr}")).unwrap().connect_lazy());
    let timing = Timing { finality_timeout: Duration::from_millis(500), ..TIMING };
    let err = tokio::time::timeout(Duration::from_secs(5),
        orderer_with(client, timing).submit("p1".into(), vec![Envelope::broadcast(b"x".to_vec())]))
        .await.expect("the finality timeout bounds the retries").unwrap_err();
    assert!(matches!(err, OrderError::Unresolved { signature: None }), "{err}");
    assert!(stores.load(std::sync::atomic::Ordering::SeqCst) >= 3, "the store was retried");
}
