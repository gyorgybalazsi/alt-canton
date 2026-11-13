pub mod commit;
pub mod reads;
pub mod schema;

pub use commit::Committed;
pub use reads::{ContractRow, SnapshotStore};

use altcanton_validation::StoreError;
use neo4rs::{Graph, query};

/// `Clone` shares the connection pool: `neo4rs::Graph` is reference-counted, so a
/// clone is a handle rather than a second connection. The 3c submission service
/// relies on that, because `Neo4jReader` needs an owned `Arc<Neo4jStore>` per request.
#[derive(Clone)]
pub struct Neo4jStore {
    pub graph: Graph,
}

impl Neo4jStore {
    pub async fn connect(uri: &str, user: &str, pass: &str) -> Result<Self, StoreError> {
        // neo4rs 0.8 `Graph::new` is async (returns a Future<Output = Result<..>>),
        // not synchronous as originally assumed — must be awaited.
        let graph = Graph::new(uri, user, pass)
            .await
            .map_err(|e| StoreError::Backend(e.to_string()))?;
        Ok(Self { graph })
    }

    pub async fn bootstrap(&self) -> Result<(), StoreError> {
        // Before piece 2a an offset was unique store-wide. Left in place, that
        // constraint refuses the second domain's sequence 0.
        self.graph
            .run(query("DROP CONSTRAINT tx_offset_unique IF EXISTS"))
            .await
            .map_err(|e| StoreError::Backend(e.to_string()))?;
        for ddl in schema::CONSTRAINTS {
            self.graph
                .run(query(ddl))
                .await
                .map_err(|e| StoreError::Backend(e.to_string()))?;
        }
        Ok(())
    }
}
