//! A participant's store as lists a person can read: its domains, contracts, transactions,
//! topology and parties. The optional desktop UI under `desktop/` is the one caller.
//!
//! **Read-only, and outside the apply path.** Nothing here writes, and nothing the pipeline runs
//! reads it. A reader in another process against the same database is allowed by the
//! one-process-one-store rule on [`ParticipantStore`], because that rule is about writers.
//!
//! **Each list is its own autocommit read.** An apply that lands between two of them shows in the
//! second and not the first, so a screen built from several lists can be one sequence apart. The
//! next refresh carries both.

use crate::store::ParticipantStore;
use altcanton_model::{CodeRef, ContractId, FieldMap};
use altcanton_store::commit::RESERVED_CREATED;
use altcanton_store::reads::bolt_to_scalar;
use altcanton_validation::StoreError;
use neo4rs::{query, BoltType, Query, Row};
use std::collections::{BTreeMap, HashMap};

fn backend(e: impl std::fmt::Display) -> StoreError { StoreError::Backend(e.to_string()) }

/// `Row::get` names no column in its error, so every read here goes through this, which does.
fn col<T: serde::de::DeserializeOwned>(r: &Row, name: &str) -> Result<T, StoreError> {
    r.get(name).map_err(|e| backend(format!("{name}: {e}")))
}

async fn rows(store: &ParticipantStore, q: Query) -> Result<Vec<Row>, StoreError> {
    let mut stream = store.inner.graph.execute(q).await.map_err(backend)?;
    let mut out = Vec::new();
    while let Some(r) = stream.next().await.map_err(backend)? { out.push(r); }
    Ok(out)
}

/// One domain this store has applied anything from, and the last sequence it applied there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DomainCursor {
    pub domain: String,
    pub applied_seq: i64,
}

/// Every domain with a watermark, by name. A domain appears with its first write, so one this
/// participant is configured for and has applied nothing from is absent.
pub async fn domains(store: &ParticipantStore) -> Result<Vec<DomainCursor>, StoreError> {
    rows(store, query(
        "MATCH (c:Counter {name:'applied_seq'}) WHERE c.domain IS NOT NULL \
         RETURN c.domain AS d, c.value AS v ORDER BY d"
    )).await?.iter().map(|r| Ok(DomainCursor {
        domain: col(r, "d")?,
        // The counter stores the next expected sequence; see `ParticipantStore::applied_seq`.
        applied_seq: col::<i64>(r, "v")? - 1,
    })).collect()
}

/// Where a contract stands in this store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContractState {
    Active,
    Archived,
    /// Unassigned from its domain, and not yet assigned on `target` as far as this store knows.
    InTransit { target: String },
}

/// One `Created` node, with its payload read back as leaves.
#[derive(Debug, Clone, PartialEq)]
pub struct ContractSummary {
    pub contract_id: ContractId,
    pub code_ref: CodeRef,
    /// `None` only for a node written before piece 2a.
    pub domain: Option<String>,
    /// The sequence at which this participant applied the transaction that created it.
    pub offset: i64,
    pub state: ContractState,
    pub signatories: Vec<String>,
    pub observers: Vec<String>,
    pub arguments: FieldMap,
}

/// Every contract this store holds, oldest first. `include_archived` false leaves out the
/// archived ones and keeps those in transit, which are not archived.
pub async fn contracts(store: &ParticipantStore, include_archived: bool)
    -> Result<Vec<ContractSummary>, StoreError>
{
    let found = rows(store, query(
        "MATCH (c:Created) \
         WITH c, EXISTS { (c)<-[:CONSUMES]-() } AS archived \
         WHERE $all OR NOT archived \
         OPTIONAL MATCH (c)-[:SIGNATORY]->(s:Party) \
         OPTIONAL MATCH (c)-[:OBSERVER]->(o:Party) \
         RETURN c.contract_id AS id, c.template_module AS module, c.template_name AS name, \
                c.domain AS domain, c.offset AS offset, c.reassigned_to AS reassigned_to, \
                archived, properties(c) AS props, \
                collect(DISTINCT s.party_id) AS sigs, collect(DISTINCT o.party_id) AS obs \
         ORDER BY offset, id"
    ).param("all", include_archived)).await?;
    found.iter().map(|r| {
        let props: HashMap<String, BoltType> = col(r, "props")?;
        let arguments = FieldMap(props.iter()
            .filter(|(k, _)| !RESERVED_CREATED.contains(&k.as_str()))
            .filter_map(|(k, v)| bolt_to_scalar(v).map(|s| (k.clone(), s)))
            .collect::<BTreeMap<_, _>>());
        let state = match (col::<bool>(r, "archived")?, col::<Option<String>>(r, "reassigned_to")?) {
            (true, _) => ContractState::Archived,
            (false, Some(target)) => ContractState::InTransit { target },
            (false, None) => ContractState::Active,
        };
        let mut signatories: Vec<String> = col(r, "sigs")?;
        let mut observers: Vec<String> = col(r, "obs")?;
        signatories.sort();
        observers.sort();
        Ok(ContractSummary {
            contract_id: ContractId(col(r, "id")?),
            code_ref: CodeRef::new(col::<String>(r, "module")?, col::<String>(r, "name")?),
            domain: col(r, "domain")?,
            offset: col(r, "offset")?,
            state,
            signatories,
            observers,
            arguments,
        })
    }).collect()
}

/// One root action of a transaction, as a line of text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RootAction {
    Create { code_ref: CodeRef, contract_id: String },
    /// `target` is `None` when this participant never witnessed the contract's creation.
    /// `archives` is whether the exercise archived its target in this store. A participant's
    /// `Exercised` node carries no consuming flag, only a `CONSUMES` edge to a target it holds,
    /// so a consuming exercise on an unseen target reads `false`.
    Exercise { choice: String, archives: bool, target: Option<String> },
    Fetch { target: Option<String> },
}

/// One `Transaction` node and its root actions, in their order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransactionSummary {
    pub domain: Option<String>,
    pub offset: i64,
    /// §6.6's identity. Absent on a Layer 1 or 2 node, which carries its seed instead.
    pub root_hash: Option<Vec<u8>>,
    pub submitters: Vec<String>,
    pub roots: Vec<RootAction>,
}

/// Every transaction this store applied, newest first, at most `limit` of them.
pub async fn transactions(store: &ParticipantStore, limit: i64)
    -> Result<Vec<TransactionSummary>, StoreError>
{
    let found = rows(store, query(
        "MATCH (t:Transaction) \
         WITH t ORDER BY t.offset DESC, t.domain LIMIT $limit \
         OPTIONAL MATCH (p:Party)-[:REQUESTED]->(t) \
         WITH t, collect(DISTINCT p.party_id) AS subs \
         OPTIONAL MATCH (t)-[a:ACTION]->(n) \
         OPTIONAL MATCH (n)-[:TARGET]->(c:Created) \
         WITH t, subs, a, n, c ORDER BY a.index \
         RETURN t.domain AS domain, t.offset AS offset, t.root_hash AS rh, subs, \
                collect(CASE WHEN n IS NULL THEN NULL ELSE { \
                  kind: labels(n)[0], module: n.template_module, name: n.template_name, \
                  cid: n.contract_id, choice: n.choice_name, archives: EXISTS { (n)-[:CONSUMES]->() }, \
                  target: c.contract_id } END) AS roots \
         ORDER BY offset DESC, domain"
    ).param("limit", limit)).await?;
    found.iter().map(|r| {
        let mut submitters: Vec<String> = col(r, "subs")?;
        submitters.sort();
        let roots: Vec<HashMap<String, BoltType>> = col(r, "roots")?;
        Ok(TransactionSummary {
            domain: col(r, "domain")?,
            offset: col(r, "offset")?,
            root_hash: match col::<BoltType>(r, "rh")? {
                BoltType::Bytes(b) => Some(b.value.to_vec()),
                _ => None,
            },
            submitters,
            roots: roots.iter().map(root_action).collect::<Result<_, _>>()?,
        })
    }).collect()
}

fn text(m: &HashMap<String, BoltType>, k: &str) -> Option<String> {
    match m.get(k) { Some(BoltType::String(s)) => Some(s.value.clone()), _ => None }
}

fn root_action(m: &HashMap<String, BoltType>) -> Result<RootAction, StoreError> {
    let kind = text(m, "kind").ok_or_else(|| backend("a root action has no label"))?;
    Ok(match kind.as_str() {
        "Created" => RootAction::Create {
            code_ref: CodeRef::new(text(m, "module").unwrap_or_default(), text(m, "name").unwrap_or_default()),
            contract_id: text(m, "cid").unwrap_or_default(),
        },
        "Exercised" => RootAction::Exercise {
            choice: text(m, "choice").unwrap_or_default(),
            archives: matches!(m.get("archives"), Some(BoltType::Boolean(b)) if b.value),
            target: text(m, "target"),
        },
        "Fetched" => RootAction::Fetch { target: text(m, "target") },
        other => return Err(backend(format!("a root action is labelled {other}"))),
    })
}

/// One stored topology transaction. The keys and signatures are left out: a reader checks
/// none of them, and `rebuild_topology` is what does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopologyEntry {
    pub domain: String,
    pub offset: i64,
    pub position: i64,
    pub op: String,
    pub serial: i64,
    /// `member`, `hosting` or `party_key`.
    pub mapping: String,
    pub member_id: Option<String>,
    pub party: Option<String>,
    pub participant: Option<String>,
}

/// Every topology transaction this store accepted, in the order each domain folded them.
pub async fn topology(store: &ParticipantStore) -> Result<Vec<TopologyEntry>, StoreError> {
    rows(store, query(
        "MATCH (t:TopologyTransaction) \
         RETURN t.domain AS domain, t.offset AS offset, t.position AS position, t.op AS op, \
                t.serial AS serial, t.mapping AS mapping, t.member_id AS member_id, \
                t.party AS party, t.participant AS participant \
         ORDER BY domain, offset, position"
    )).await?.iter().map(|r| Ok(TopologyEntry {
        domain: col(r, "domain")?,
        offset: col(r, "offset")?,
        position: col(r, "position")?,
        op: col(r, "op")?,
        serial: col(r, "serial")?,
        mapping: col(r, "mapping")?,
        member_id: col(r, "member_id")?,
        party: col(r, "party")?,
        participant: col(r, "participant")?,
    })).collect()
}

/// Every party this store names, by id: a submitter, a stakeholder, an actor, or a party a
/// topology transaction placed.
pub async fn parties(store: &ParticipantStore) -> Result<Vec<String>, StoreError> {
    rows(store, query("MATCH (p:Party) RETURN p.party_id AS id ORDER BY id"))
        .await?.iter().map(|r| col(r, "id")).collect()
}
