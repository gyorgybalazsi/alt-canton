use altcanton_view::ParticipantStore;
use testcontainers_modules::{neo4j::Neo4j, testcontainers::runners::AsyncRunner};

/// The domain a node runs when its configuration names none, which is every
/// node these tests start.
fn dom() -> altcanton_model::DomainId { altcanton_model::DomainId::default_domain() }

async fn start() -> (impl Sized, ParticipantStore) {
    let container = Neo4j::default().with_password("password").start().await.unwrap();
    let uri = format!("neo4j://127.0.0.1:{}", container.get_host_port_ipv4(7687).await.unwrap());
    let store = ParticipantStore::connect("p1", &uri, "neo4j", "password").await.unwrap();
    store.bootstrap().await.unwrap();
    (container, store)
}

#[tokio::test]
async fn fresh_store_has_no_applied_watermark() {
    let (_c, store) = start().await;
    assert_eq!(store.applied_seq(&dom()).await.unwrap(), -1);
}
