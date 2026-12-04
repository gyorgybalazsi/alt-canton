use altcanton_view::ParticipantStore;
use altcanton_store::testing::TestServer;

/// The domain a node runs when its configuration names none, which is every
/// node these tests start.
fn dom() -> altcanton_model::DomainId { altcanton_model::DomainId::default_domain() }

async fn start() -> (impl Sized, ParticipantStore) {
    let container = TestServer::start().await;
    let uri = container.database("store").await;
    let store = ParticipantStore::connect("p1", &uri).await.unwrap();
    store.bootstrap().await.unwrap();
    (container, store)
}

#[tokio::test]
async fn fresh_store_has_no_applied_watermark() {
    let (_c, store) = start().await;
    assert_eq!(store.applied_seq(&dom()).await.unwrap(), -1);
}
