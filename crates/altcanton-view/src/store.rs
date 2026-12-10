//! Per-participant SurrealDB store. Reuses altcanton-store's connection, schema, and
//! snapshot reads; adds an `applied_seq` watermark (last sequence applied). There is
//! NO shared graph across participants — each ParticipantStore is its own database.
//!
//! **One watermark per domain.** A participant reading several ordering
//! authorities holds each one's position separately, because every authority
//! numbers its sequences from 0 and they share no order. The record is
//! `counter:['applied_seq', <domain>]`, and the chain cursor sits beside it.
//!
//! Each watermark record stores the *next expected* sequence, so 0 means nothing is
//! applied yet and the stored value is never negative. `applied_seq()` subtracts one
//! and reports -1 for a fresh store. Sequence numbers start at 0, so 0 cannot itself
//! mean "nothing applied".

use altcanton_model::{ContractId, DomainId};
use altcanton_store::script::{self, string, Row, Script};
use altcanton_store::{SnapshotStore, StoreConfig, SurrealStore};
use altcanton_validation::StoreError;

/// The watermark record of `domain`, as a SurrealQL expression over a bound name.
pub(crate) fn watermark(s: &mut Script, domain: &DomainId) -> String {
    let d = s.bind(string(domain.as_str()));
    format!("type::record('counter', ['applied_seq', {d}])")
}

/// A participant's own store.
///
/// **One process owns one store.** The write path leans on that: it applies
/// strictly in sequence order and drops Layer 1's target-active re-lock, because
/// nothing can change the store between its read and its write. Two processes
/// pointed at the same database break that assumption — two archivals of one
/// contract could both race past the apply pipeline's checks, and only
/// `consumes`' unique index then stops the second, as a store error. Nothing else
/// enforces the rule; running one participant per database is the operator's job.
pub struct ParticipantStore {
    pub inner: SurrealStore,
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
    pub async fn connect(node: &str, cfg: &StoreConfig) -> Result<Self, StoreError> {
        Ok(Self {
            inner: SurrealStore::connect(cfg).await?,
            node: node.to_string(),
        })
    }

    /// The schema, and nothing else. **A domain's watermark is created by its
    /// first write**, since a store does not know in advance which domains it
    /// will read, and an absent watermark reads as "nothing applied".
    ///
    /// **A store written before #260 is refused** (its Q5): a `transaction` or
    /// `reassignment` record without a participant offset has no place in the read API's
    /// order, and inventing one would invent an order across domains the store never
    /// recorded. Start such a participant from an empty database. **So is a store that
    /// applied updates before #338's activation facts**, for the reason given at that check.
    pub async fn bootstrap(&self) -> Result<(), StoreError> {
        self.inner.bootstrap().await?;
        let mut s = Script::new();
        let i = s.stmt("RETURN array::len((SELECT VALUE id FROM transaction WHERE ledger_offset = NONE LIMIT 1)) \
            + array::len((SELECT VALUE id FROM reassignment WHERE ledger_offset = NONE LIMIT 1))");
        let mut r = self.inner.run(s).await?;
        match script::take(&mut r, i)? {
            surrealdb::types::Value::Number(surrealdb::types::Number::Int(0)) => {}
            _ => return Err(StoreError::Backend(format!(
                "the store of {} holds records written before participant offsets (#260); \
                 start this participant from an empty database", self.node))),
        }
        // #338: the ACS is read from activation facts. A store that applied updates before
        // they were written has none for its contracts, and would read an empty ACS, so it is
        // refused as above. The mark goes on the first start, while the store is empty.
        let mut s = Script::transaction();
        let mark = "type::record('counter', ['acs_facts'])";
        let old = s.let_var(format!("{mark}.value = NONE AND \
            (array::len((SELECT VALUE id FROM transaction LIMIT 1)) \
            + array::len((SELECT VALUE id FROM reassignment LIMIT 1))) > 0"));
        s.stmt(format!("IF !{old} {{ UPSERT {mark} SET name = 'acs_facts', value = 1 RETURN NONE; }}"));
        let i = s.stmt(format!("RETURN {old}"));
        let mut r = self.inner.run(s).await?;
        match script::take(&mut r, i)? {
            surrealdb::types::Value::Bool(false) => Ok(()),
            _ => Err(StoreError::Backend(format!(
                "the store of {} holds updates applied before the ACS's activation facts (#338); \
                 start this participant from an empty database", self.node))),
        }
    }

    /// The participant offset of the last update this store applied, 0 when none (#260, R2).
    pub async fn ledger_end(&self) -> Result<i64, StoreError> {
        let mut s = Script::new();
        let i = s.stmt("RETURN type::record('counter', ['ledger_offset']).value ?? 0");
        let mut r = self.inner.run(s).await?;
        match script::take(&mut r, i)? {
            surrealdb::types::Value::Number(surrealdb::types::Number::Int(n)) => Ok(n),
            other => Err(StoreError::Backend(format!("the ledger offset is {other:?}"))),
        }
    }

    pub async fn snapshot_for(&self, ids: &[ContractId]) -> Result<SnapshotStore, StoreError> {
        self.inner.snapshot_for(ids).await
    }

    /// The last sequence applied on `domain`, or -1 when nothing is applied
    /// there yet. Reads the stored next-expected value and subtracts one (see the
    /// module docs).
    ///
    /// This only ever reads. The first write creates the record; an absent one
    /// reads as "nothing applied".
    pub async fn applied_seq(&self, domain: &DomainId) -> Result<i64, StoreError> {
        let mut s = Script::new();
        let w = watermark(&mut s, domain);
        let i = s.stmt(format!("RETURN {w}.value"));
        let mut r = self.inner.run(s).await?;
        match script::take(&mut r, i)? {
            surrealdb::types::Value::None | surrealdb::types::Value::Null => Ok(-1),
            surrealdb::types::Value::Number(surrealdb::types::Number::Int(next)) => Ok(next - 1),
            other => Err(StoreError::Backend(format!("the watermark of {domain} is {other:?}"))),
        }
    }

    /// The chain signature that ordered the last sequence applied, or `None` when
    /// the watermark was last moved off the chain or nothing is applied yet. The
    /// Solana ordering design's reader resumes from it after a restart.
    ///
    /// Only ever reads, for the reason `applied_seq` gives.
    pub async fn last_signature(&self, domain: &DomainId) -> Result<Option<String>, StoreError> {
        let mut s = Script::new();
        let w = watermark(&mut s, domain);
        let i = s.stmt(format!("RETURN {{ s: {w}.last_signature }}"));
        let mut r = self.inner.run(s).await?;
        let v = script::take(&mut r, i)?;
        Row::of(&v)?.opt_str("s")
    }
}
