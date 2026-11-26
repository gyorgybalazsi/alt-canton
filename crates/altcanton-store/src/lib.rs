//! A participant's or a Layer 1 ledger's store: a SurrealDB 4 server, reached over the
//! network as a database user.
//!
//! The approach is the one canton-event-graph-syncer took when it left Neo4j (its PR #1):
//! a Neo4j label becomes a table, a relationship type becomes a relation table, and a
//! record's id is its natural key, so a uniqueness constraint becomes the id itself.
//! [`schema::SCHEMA`] lists them.
//!
//! **A store write is one SurrealQL script, sent once.** The server runs the whole
//! `BEGIN … COMMIT` and answers once, so nothing the script needs can come back to Rust
//! half way: a value the write depends on, such as Layer 1's next offset, is computed by
//! the script itself. [`Script`] builds one, and every value in it is a bound parameter,
//! never text inside the query.

pub mod commit;
pub mod reads;
pub mod schema;
pub mod script;
#[cfg(feature = "testing")]
pub mod testing;

pub use commit::Committed;
pub use reads::{ContractRow, SnapshotStore};
pub use script::Script;

use altcanton_validation::StoreError;
use surrealdb::engine::any::{self, Any};
use surrealdb::opt::auth::Database;
use surrealdb::Surreal;
use std::time::Duration;

/// Where a store lives and who signs in to it.
///
/// **The store signs in as a database user, never as root**, as the syncer does: an
/// administrator defines the namespace, the database and the user once, and the node
/// touches nothing outside its own database. Each participant owns one database.
#[derive(Clone, PartialEq, Eq)]
pub struct StoreConfig {
    /// `ws://host:port`, or `wss://` for TLS.
    pub url: String,
    pub namespace: String,
    pub database: String,
    pub username: String,
    pub password: String,
}

/// The password never reaches a log line.
impl std::fmt::Debug for StoreConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoreConfig")
            .field("url", &self.url)
            .field("namespace", &self.namespace)
            .field("database", &self.database)
            .field("username", &self.username)
            .finish_non_exhaustive()
    }
}

pub(crate) fn backend(e: impl std::fmt::Display) -> StoreError {
    StoreError::Backend(e.to_string())
}

/// `Clone` shares the connection: `Surreal<Any>` is a handle onto one client, so a clone
/// is not a second connection. The 3c submission service relies on that, because
/// `StoreReader` needs an owned `Arc<SurrealStore>` per request.
#[derive(Clone)]
pub struct SurrealStore {
    pub db: Surreal<Any>,
    timeout: Duration,
}

/// How long one store call may wait for its answer.
///
/// **A server that stops answering leaves a call waiting with no end.** A killed server
/// refuses the connection, and the call fails at once (measured: `a_store_failure_stops_the_loop`
/// passes in 0.44 s with no bound). A frozen one, or a network that drops packets, does not, and
/// without a bound the node would hang with nothing in its log. The bound turns that wait into
/// a store error, which stops the apply loop. canton-event-graph-syncer bounds its writes the
/// same way, at the same 30 s. A store that is merely slow still answers inside it.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(30);

impl SurrealStore {
    pub async fn connect(cfg: &StoreConfig) -> Result<Self, StoreError> {
        let bounded = tokio::time::timeout(CALL_TIMEOUT, async {
            let db = any::connect(cfg.url.as_str())
                .await
                .map_err(|e| backend(format!("cannot reach SurrealDB at {}: {e}", cfg.url)))?;
            db.signin(Database {
                namespace: cfg.namespace.clone(),
                database: cfg.database.clone(),
                username: cfg.username.clone(),
                password: cfg.password.clone(),
            })
            .await
            .map_err(|e| backend(format!(
                "cannot sign in to {}/{} as {}: {e}", cfg.namespace, cfg.database, cfg.username)))?;
            db.use_ns(&cfg.namespace).use_db(&cfg.database).await.map_err(backend)?;
            Ok::<_, StoreError>(db)
        });
        let db = bounded.await.map_err(|_| backend(format!(
            "no answer from SurrealDB at {} within {CALL_TIMEOUT:?}", cfg.url)))??;
        Ok(Self { db, timeout: CALL_TIMEOUT })
    }

    /// The same store with another bound on each call. Tests use it to see a dead store
    /// fail without waiting out [`CALL_TIMEOUT`].
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Defines every table, relation and index. Every statement is idempotent.
    pub async fn bootstrap(&self) -> Result<(), StoreError> {
        let mut response = self.bounded(self.db.query(schema::SCHEMA).into_future()).await?;
        script::check_errors(&mut response)
    }

    /// Runs `script`, and reports the statement that failed if one did. A script built
    /// with [`Script::transaction`] commits here, or rolls back whole.
    pub async fn run(&self, script: Script) -> Result<surrealdb::IndexedResults, StoreError> {
        let (text, vars) = script.finish();
        let mut q = self.db.query(text);
        for var in vars {
            q = q.bind(var);
        }
        let mut response = self.bounded(q.into_future()).await?;
        script::check_errors(&mut response)?;
        Ok(response)
    }

    async fn bounded<F>(&self, call: F) -> Result<surrealdb::IndexedResults, StoreError>
    where
        F: std::future::Future<Output = surrealdb::Result<surrealdb::IndexedResults>>,
    {
        tokio::time::timeout(self.timeout, call)
            .await
            .map_err(|_| backend(format!("no answer from SurrealDB within {:?}", self.timeout)))?
            .map_err(backend)
    }
}
