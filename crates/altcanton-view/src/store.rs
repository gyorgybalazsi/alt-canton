//! Per-participant Neo4j store. Reuses altcanton-store's connection, schema, and
//! snapshot reads; adds an `applied_seq` watermark (last sequence applied). There
//! is NO shared graph across participants — each ParticipantStore is its own DB.
//!
//! The `Counter {name:'applied_seq'}` node stores the *next expected* sequence,
//! so 0 means nothing is applied yet and the stored value is never negative.
//! `applied_seq()` subtracts one and reports -1 for a fresh store. The offset is
//! not cosmetic: neo4rs 0.8.0 decodes Bolt tiny negative integers (-16..-1) as
//! 240..255, so a stored -1 reads back as 255 (fixed upstream in 0.9.0-rc.8).
//! Sequence numbers start at 0, so 0 cannot itself mean "nothing applied".

use altcanton_model::ContractId;
use altcanton_store::{Neo4jStore, SnapshotStore};
use altcanton_validation::StoreError;
use neo4rs::query;

pub struct ParticipantStore {
    pub inner: Neo4jStore,
}

impl ParticipantStore {
    pub async fn connect(uri: &str, user: &str, pass: &str) -> Result<Self, StoreError> {
        Ok(Self { inner: Neo4jStore::connect(uri, user, pass).await? })
    }

    pub async fn bootstrap(&self) -> Result<(), StoreError> {
        self.inner.bootstrap().await?;
        self.inner
            .graph
            .run(query("MERGE (c:Counter {name:'applied_seq'}) ON CREATE SET c.value = 0"))
            .await
            .map_err(|e| StoreError::Backend(e.to_string()))?;
        Ok(())
    }

    pub async fn snapshot_for(&self, ids: &[ContractId]) -> Result<SnapshotStore, StoreError> {
        self.inner.snapshot_for(ids).await
    }

    /// The last sequence applied, or -1 when nothing is applied yet. Reads the
    /// stored next-expected value and subtracts one (see the module docs).
    pub async fn applied_seq(&self) -> Result<i64, StoreError> {
        let mut rows = self
            .inner
            .graph
            .execute(query("MERGE (c:Counter {name:'applied_seq'}) ON CREATE SET c.value = 0 RETURN c.value AS v"))
            .await
            .map_err(|e| StoreError::Backend(e.to_string()))?;
        let row = rows.next().await.map_err(|e| StoreError::Backend(e.to_string()))?;
        match row {
            Some(r) => {
                let next = r.get::<i64>("v").map_err(|e| StoreError::Backend(e.to_string()))?;
                Ok(next - 1)
            }
            None => Ok(-1),
        }
    }
}
