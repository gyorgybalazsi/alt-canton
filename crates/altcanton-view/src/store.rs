//! Per-participant Neo4j store. Reuses altcanton-store's connection, schema, and
//! snapshot reads; adds an `applied_seq` watermark (last sequence applied). There
//! is NO shared graph across participants — each ParticipantStore is its own DB.
//!
//! **One watermark per domain.** A participant reading several ordering
//! authorities holds each one's position separately, because every authority
//! numbers its sequences from 0 and they share no order. The node is
//! `Counter {name:'applied_seq', domain:$d}`, and the chain cursor sits beside it.
//! A store bootstrapped before piece 2a holds one counter with no domain, and
//! `bootstrap` refuses it rather than guess which domain it counted.
//!
//! Each `Counter {name:'applied_seq', domain:$d}` node stores the *next expected* sequence,
//! so 0 means nothing is applied yet and the stored value is never negative.
//! `applied_seq()` subtracts one and reports -1 for a fresh store. The offset is
//! not cosmetic: neo4rs 0.8.0 decodes Bolt tiny negative integers (-16..-1) as
//! 240..255, so a stored -1 reads back as 255 (fixed upstream in 0.9.0-rc.8).
//! Sequence numbers start at 0, so 0 cannot itself mean "nothing applied".

use altcanton_model::{ContractId, DomainId};
use altcanton_store::{Neo4jStore, SnapshotStore};
use altcanton_validation::StoreError;
use neo4rs::query;

/// A participant's own store.
///
/// **One process owns one store.** The write path leans on that: it applies
/// strictly in sequence order and drops Layer 1's target-active re-lock, because
/// nothing can change the store between its read and its write. Two processes
/// pointed at the same database break that assumption — two archivals of one
/// contract could both land, since `CONSUMES` is written with a plain `MERGE`
/// and no active-check. Nothing enforces the rule today; running one participant
/// per database is the operator's job.
pub struct ParticipantStore {
    pub inner: Neo4jStore,
    /// Which participant this store belongs to, carried so that the pipeline's
    /// events can name it.
    ///
    /// `apply_sequenced` took no node and had none of its own, so its events named
    /// one only through the apply loop's span. That held only while the reader's
    /// filter kept that span: `RUST_LOG=altcanton_view=debug` names a target and so
    /// disables every target it does not name, span included, and the events then
    /// arrived anonymous. The Layer 3 demo runs two participants in one process, so
    /// anonymous is unreadable. Storage and identity sitting together is the price;
    /// one process owns one store, per the type's own rule above.
    pub node: String,
}

impl ParticipantStore {
    pub async fn connect(
        node: &str,
        uri: &str,
        user: &str,
        pass: &str,
    ) -> Result<Self, StoreError> {
        Ok(Self {
            inner: Neo4jStore::connect(uri, user, pass).await?,
            node: node.to_string(),
        })
    }

    /// The schema, and nothing else. **A domain's counter is created by its
    /// first write**, since a store does not know in advance which domains it
    /// will read, and an absent counter reads as "nothing applied".
    ///
    /// **A store from before piece 2a is refused.** Its single counter has no
    /// domain, so nothing can say which authority's sequences it counted, and
    /// its `Created` nodes carry no domain for the domain check to read.
    pub async fn bootstrap(&self) -> Result<(), StoreError> {
        self.inner.bootstrap().await?;
        let mut rows = self
            .inner
            .graph
            .execute(query("MATCH (c:Counter {name:'applied_seq'}) WHERE c.domain IS NULL RETURN count(c) AS n"))
            .await
            .map_err(|e| StoreError::Backend(e.to_string()))?;
        let legacy: i64 = match rows.next().await.map_err(|e| StoreError::Backend(e.to_string()))? {
            Some(r) => r.get("n").map_err(|e| StoreError::Backend(e.to_string()))?,
            None => 0,
        };
        if legacy > 0 {
            return Err(StoreError::Backend(
                "this store was written before per-domain watermarks and holds a watermark with \
                 no domain; point this participant at a fresh database"
                    .to_string(),
            ));
        }
        Ok(())
    }

    pub async fn snapshot_for(&self, ids: &[ContractId]) -> Result<SnapshotStore, StoreError> {
        self.inner.snapshot_for(ids).await
    }

    /// The last sequence applied on `domain`, or -1 when nothing is applied
    /// there yet. Reads the stored next-expected value and subtracts one (see the
    /// module docs).
    ///
    /// This only ever reads. A `MERGE` here would write-lock the domain's
    /// counter node, which `apply_sequenced` holds for the length of its write
    /// transaction, so every progress read would block behind an apply — and a
    /// rollback that failed to land would block them for good. The first write
    /// creates the node; an absent one reads as "nothing applied".
    pub async fn applied_seq(&self, domain: &DomainId) -> Result<i64, StoreError> {
        let mut rows = self
            .inner
            .graph
            .execute(query("MATCH (c:Counter {name:'applied_seq', domain:$d}) RETURN c.value AS v")
                .param("d", domain.as_str()))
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

    /// The chain signature that ordered the last sequence applied, or `None` when
    /// the watermark was last moved off the chain or nothing is applied yet. The
    /// Solana ordering design's reader resumes from it after a restart.
    ///
    /// Only ever reads, for the reason `applied_seq` gives.
    pub async fn last_signature(&self, domain: &DomainId) -> Result<Option<String>, StoreError> {
        let mut rows = self
            .inner
            .graph
            .execute(query("MATCH (c:Counter {name:'applied_seq', domain:$d}) RETURN c.last_signature AS s")
                .param("d", domain.as_str()))
            .await
            .map_err(|e| StoreError::Backend(e.to_string()))?;
        let row = rows.next().await.map_err(|e| StoreError::Backend(e.to_string()))?;
        match row {
            Some(r) => r.get::<Option<String>>("s").map_err(|e| StoreError::Backend(e.to_string())),
            None => Ok(None),
        }
    }
}
