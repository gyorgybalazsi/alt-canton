use altcanton_store::testing::TestServer;
use altcanton_store::SurrealStore;

/// A bootstrapped store on its own throwaway SurrealDB server, used by every integration
/// test in this crate. The server handle comes back so the test keeps it alive.
pub async fn start() -> (TestServer, SurrealStore) {
    let server = TestServer::start().await;
    let store = server.store("ledger").await;
    (server, store)
}

/// The number of records `sql`'s last statement returns.
#[allow(dead_code)]
pub async fn count(store: &SurrealStore, sql: &str) -> usize {
    let mut r = store.db.query(sql).await.unwrap();
    let errors = r.take_errors();
    assert!(errors.is_empty(), "{sql}: {errors:?}");
    let last = r.num_statements() - 1;
    match r.take::<surrealdb::types::Value>(last).unwrap() {
        surrealdb::types::Value::Array(a) => a.len(),
        other => panic!("{sql}: expected rows, got {other:?}"),
    }
}
