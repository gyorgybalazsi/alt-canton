use altcanton_store::Neo4jStore;
use testcontainers_modules::{neo4j::Neo4j, testcontainers::runners::AsyncRunner};

/// Shared testcontainers bring-up, used by every integration test in this crate.
pub async fn start() -> (impl Sized, Neo4jStore) {
    let container = Neo4j::default().with_password("password").start().await.unwrap();
    let uri = format!("neo4j://127.0.0.1:{}", container.get_host_port_ipv4(7687).await.unwrap());
    let store = Neo4jStore::connect(&uri, "neo4j", "password").await.unwrap();
    store.bootstrap().await.unwrap();
    (container, store)
}
