//! #260's reads: the participant's ledger as a client sees it, through Canton's
//! `StateService` and `UpdateService` shapes (`docs/design/260-read-api.md`).
//!
//! **Every read is a query over immutable facts.** Each `transaction` and `reassignment`
//! record carries the participant offset its write took (R2), and so does every event
//! record it wrote. Nothing here reads `created.domain` or `reassigned_to`, which a
//! reassignment rewrites, so the answer for an offset never changes (R6).
//!
//! **Values are decoded strictly from their canonical bytes** (R12), never from
//! SurrealDB's projection beside them.

use crate::store::ParticipantStore;
use altcanton_model::fieldmap::FieldMap;
use altcanton_model::{CodeRef, ContractId, DomainId, PackageId, PartyId, Value};
use altcanton_store::script::{self, fieldmap_from_canon, int, string, value_from_canon, Row, Script};
use altcanton_validation::StoreError;
use std::collections::{BTreeMap, BTreeSet};

fn backend(e: impl std::fmt::Display) -> StoreError { StoreError::Backend(e.to_string()) }

// ---------------------------------------------------------------------------------------
// What a read returns

/// A contract's creation, as Canton's `CreatedEvent` (field names are Canton's).
#[derive(Clone, Debug, PartialEq)]
pub struct CreatedEvent {
    pub offset: i64,
    pub node_id: i32,
    pub contract_id: ContractId,
    pub package: PackageId,
    pub template: CodeRef,
    pub create_arguments: FieldMap,
    /// The requested parties that see this event, as Canton limits `witness_parties`.
    pub witness_parties: Vec<PartyId>,
    pub signatories: Vec<PartyId>,
    pub observers: Vec<PartyId>,
    /// The contract's creation time, microseconds since the epoch.
    pub created_at: i64,
    /// The salt its id commits to, with the fields above (the ledger time design, L4).
    pub salt: altcanton_model::Salt,
    /// Whether a filter that matched this event asked for its disclosable form (#316,
    /// D2). The wire then carries [`CreatedEvent::disclosable`] as `created_event_blob`.
    pub include_blob: bool,
}

/// A consuming exercise, under `ACS_DELTA`.
#[derive(Clone, Debug, PartialEq)]
pub struct ArchivedEvent {
    pub offset: i64,
    pub node_id: i32,
    pub contract_id: ContractId,
    pub package: Option<PackageId>,
    pub template: Option<CodeRef>,
    pub witness_parties: Vec<PartyId>,
}

/// An exercise, under `LEDGER_EFFECTS`, with its result (R3).
#[derive(Clone, Debug, PartialEq)]
pub struct ExercisedEvent {
    pub offset: i64,
    pub node_id: i32,
    pub contract_id: ContractId,
    pub package: Option<PackageId>,
    pub template: Option<CodeRef>,
    pub choice: String,
    pub choice_argument: FieldMap,
    pub acting_parties: Vec<PartyId>,
    pub consuming: bool,
    pub witness_parties: Vec<PartyId>,
    pub last_descendant_node_id: i32,
    /// `None` only for an exercise written without one, which no participant path does.
    pub exercise_result: Option<Value>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Created(CreatedEvent),
    Archived(ArchivedEvent),
    Exercised(ExercisedEvent),
}

/// One transaction as this participant applied it, as Canton's `Transaction`.
#[derive(Clone, Debug, PartialEq)]
pub struct Transaction {
    /// `<domain>:<sequence>`, the sequence its verdict landed at (R8).
    pub update_id: String,
    /// Set only when the requested parties include a submitter, and only on the
    /// participant that submitted it (R9).
    pub command_id: Option<String>,
    /// The ledger time, microseconds since the epoch.
    pub effective_at: Option<i64>,
    pub events: Vec<Event>,
    pub offset: i64,
    pub domain: DomainId,
    pub record_time: Option<i64>,
    /// The root hash, which every transaction carries here (R9).
    pub transaction_hash: Option<[u8; 32]>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ReassignmentEvent {
    Unassigned { contract_id: ContractId, source: DomainId, target: DomainId, counter: u64,
        reassignment_id: [u8; 32], package: Option<PackageId>, template: Option<CodeRef>,
        witness_parties: Vec<PartyId> },
    Assigned { source: DomainId, target: DomainId, counter: u64, reassignment_id: [u8; 32],
        created_event: CreatedEvent },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Reassignment {
    pub update_id: String,
    pub offset: i64,
    pub domain: DomainId,
    pub record_time: Option<i64>,
    pub submitter: Option<PartyId>,
    pub event: ReassignmentEvent,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Update {
    Transaction(Transaction),
    Reassignment(Box<Reassignment>),
}

impl Update {
    pub fn offset(&self) -> i64 {
        match self { Update::Transaction(t) => t.offset, Update::Reassignment(r) => r.offset }
    }
}

/// One entry of the active contract set (R6).
#[derive(Clone, Debug, PartialEq)]
pub struct ActiveContract {
    /// Its offset and node id are those of the contract's latest activation on `domain`.
    pub created_event: CreatedEvent,
    pub domain: DomainId,
    pub reassignment_counter: u64,
}

// ---------------------------------------------------------------------------------------
// Filters (R5, R13, R14)

/// Canton's `TransactionShape`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Shape {
    /// Creates and archives, seen by stakeholders. Canton's default.
    #[default]
    AcsDelta,
    /// Creates and exercises, seen by witnesses.
    LedgerEffects,
}

/// One party's filters: a wildcard, or templates by code ref across packages (R13). No
/// filter at all is a wildcard, as in Canton.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filters {
    pub wildcard: bool,
    pub templates: Vec<CodeRef>,
    /// A wildcard filter asked for `created_event_blob` (#316, D2).
    pub wildcard_blob: bool,
    /// The templates whose filter asked for `created_event_blob`, each also in `templates`.
    pub template_blobs: Vec<CodeRef>,
}

impl Filters {
    pub fn wildcard() -> Filters { Filters { wildcard: true, ..Filters::default() } }

    /// A wildcard that also asks for every created event's blob.
    pub fn wildcard_with_blobs() -> Filters { Filters { wildcard: true, wildcard_blob: true, ..Filters::default() } }

    fn matches(&self, template: Option<&CodeRef>) -> bool {
        if self.wildcard || self.templates.is_empty() { return true; }
        template.is_some_and(|t| self.templates.contains(t))
    }

    /// Whether a filter here that matches `template` asks for the blob. The flags of every
    /// matching filter are ORed, as Canton's are. "No filter at all" is a wildcard without
    /// one.
    fn blob(&self, template: &CodeRef) -> bool {
        (self.wildcard && self.wildcard_blob) || self.template_blobs.contains(template)
    }
}

/// Canton's `EventFormat`. Must name a party or carry `any_party` (R14).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EventFormat {
    pub by_party: BTreeMap<PartyId, Filters>,
    pub any_party: Option<Filters>,
}

impl EventFormat {
    /// Every party in `parties`, wildcard.
    pub fn wildcard_for(parties: impl IntoIterator<Item = PartyId>) -> EventFormat {
        EventFormat { by_party: parties.into_iter().map(|p| (p, Filters::wildcard())).collect(), any_party: None }
    }

    pub fn is_empty(&self) -> bool { self.by_party.is_empty() && self.any_party.is_none() }

    /// The parties among `seers` this format shows an event of `template` to.
    fn visible(&self, seers: &[PartyId], template: Option<&CodeRef>) -> Vec<PartyId> {
        let mut out: BTreeSet<PartyId> = BTreeSet::new();
        for p in seers {
            let by = self.by_party.get(p).is_some_and(|f| f.matches(template));
            let any = self.any_party.as_ref().is_some_and(|f| f.matches(template));
            if by || any { out.insert(p.clone()); }
        }
        out.into_iter().collect()
    }

    /// Whether a created event of `template`, which `seen` (from [`EventFormat::visible`])
    /// see, carries its blob: some filter of a party in `seen`, or of `any_party`, that
    /// matches it asks for one (#316, D2). An event no requested party sees is left out
    /// before this is asked.
    fn blob(&self, seen: &[PartyId], template: &CodeRef) -> bool {
        self.any_party.as_ref().is_some_and(|f| f.blob(template))
            || seen.iter().any(|p| self.by_party.get(p).is_some_and(|f| f.blob(template)))
    }

    /// The created event `c` as the parties in `seen` read it, under this format.
    fn created(&self, c: &CreatedEvent, seen: Vec<PartyId>) -> CreatedEvent {
        let include_blob = self.blob(&seen, &c.template);
        CreatedEvent { witness_parties: seen, include_blob, ..c.clone() }
    }

    /// Whether any party named here is among `parties`, for `command_id` (R9).
    fn names_any(&self, parties: &[PartyId]) -> bool {
        self.any_party.is_some() || parties.iter().any(|p| self.by_party.contains_key(p))
    }
}

/// Canton's `TransactionFormat`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TransactionFormat {
    pub event_format: EventFormat,
    pub shape: Shape,
}

/// Canton's `UpdateFormat`: `None` leaves that kind of update out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UpdateFormat {
    pub transactions: Option<TransactionFormat>,
    pub reassignments: Option<EventFormat>,
}

// ---------------------------------------------------------------------------------------
// The ledger end

/// Canton's `GetLedgerEnd`: the last offset applied, and each domain's latest record time.
pub async fn ledger_end(store: &ParticipantStore) -> Result<(i64, Vec<(DomainId, i64)>), StoreError> {
    // One script, so the offset and the domain times are read in one transaction.
    let mut s = Script::new();
    let e = s.stmt("RETURN type::record('counter', ['ledger_offset']).value ?? 0");
    let i = s.stmt("SELECT domain, record_time FROM counter WHERE name = 'applied_seq' AND record_time != NONE \
        ORDER BY domain");
    let mut r = store.inner.run(s).await?;
    let end = match script::take(&mut r, e)? {
        surrealdb::types::Value::Number(surrealdb::types::Number::Int(n)) => n,
        other => return Err(backend(format!("ledger end {other:?}"))),
    };
    let v = script::take(&mut r, i)?;
    let mut times = Vec::new();
    for row in script::rows(&v)? {
        times.push((DomainId::new(row.str("domain")?).map_err(backend)?, row.i64("record_time")?));
    }
    Ok((end, times))
}

// ---------------------------------------------------------------------------------------
// Rows to events

fn parties(r: &Row<'_>, f: &str) -> Result<Vec<PartyId>, StoreError> {
    let mut v: Vec<PartyId> = r.strs(f)?.into_iter().map(PartyId).collect();
    v.sort();
    v.dedup();
    Ok(v)
}

fn package_of(r: &Row<'_>) -> Result<Option<PackageId>, StoreError> {
    r.opt_str("package")?.map(|h| PackageId::from_hex(&h).ok_or_else(|| backend(format!("package: not hex: {h}")))).transpose()
}

fn template_of(r: &Row<'_>) -> Result<Option<CodeRef>, StoreError> {
    Ok(match (r.opt_str("template_module")?, r.opt_str("template_name")?) {
        (Some(m), Some(n)) => Some(CodeRef::new(&m, &n)),
        _ => None,
    })
}

fn domain_of(r: &Row<'_>, f: &str) -> Result<DomainId, StoreError> {
    DomainId::new(r.str(f)?).map_err(backend)
}

/// The fields a created row is selected with.
const CREATED_FIELDS: &str = "contract_id, package, template_module, template_name, create_arguments_canon, \
    ledger_offset, node_id, witnesses, created_at_micros, salt, first_domain, \
    array::distinct(->signatory->party.party_id) AS signatories, \
    array::distinct(->observer->party.party_id) AS observers";

const EXERCISED_FIELDS: &str = "domain, offset, contract_id, package, template_module, template_name, choice_name, \
    choice_argument_canon, acting_parties, consuming, witnesses, node_id, last_descendant_node_id, \
    exercise_result_canon, target_stakeholders, ledger_offset";

/// A created row, before a filter names who sees it.
struct CreatedRow { event: CreatedEvent, witnesses: Vec<PartyId>, first_domain: Option<DomainId> }

fn created_row(r: &Row<'_>) -> Result<CreatedRow, StoreError> {
    let event = CreatedEvent {
        offset: r.i64("ledger_offset")?,
        // -1 marks a contract that entered this store by assignment: no create of it was
        // witnessed here, so it has no node.
        node_id: r.opt_i64("node_id")?.unwrap_or(-1) as i32,
        contract_id: ContractId(r.str("contract_id")?),
        package: package_of(r)?.ok_or_else(|| backend("package: absent"))?,
        template: template_of(r)?.ok_or_else(|| backend("template: absent"))?,
        create_arguments: fieldmap_from_canon("create_arguments_canon", r.get("create_arguments_canon"))?,
        witness_parties: Vec::new(),
        signatories: parties(r, "signatories")?,
        observers: parties(r, "observers")?,
        created_at: r.i64("created_at_micros")?,
        salt: r.bytes("salt")?.try_into().map(altcanton_model::Salt)
            .map_err(|b: Vec<u8>| backend(format!("salt: {} bytes, not 32", b.len())))?,
        include_blob: false,
    };
    let first_domain = r.opt_str("first_domain")?.map(|d| DomainId::new(d).map_err(backend)).transpose()?;
    Ok(CreatedRow { event, witnesses: parties(r, "witnesses")?, first_domain })
}

struct ExercisedRow { event: ExercisedEvent, witnesses: Vec<PartyId>, stakeholders: Vec<PartyId> }

fn exercised_row(r: &Row<'_>) -> Result<ExercisedRow, StoreError> {
    Ok(ExercisedRow {
        event: ExercisedEvent {
            offset: r.i64("ledger_offset")?,
            node_id: r.i64("node_id")? as i32,
            contract_id: ContractId(r.str("contract_id")?),
            package: package_of(r)?,
            template: template_of(r)?,
            choice: r.str("choice_name")?,
            choice_argument: fieldmap_from_canon("choice_argument_canon", r.get("choice_argument_canon"))?,
            acting_parties: parties(r, "acting_parties")?,
            consuming: r.bool("consuming")?,
            witness_parties: Vec::new(),
            last_descendant_node_id: r.i64("last_descendant_node_id")? as i32,
            exercise_result: value_from_canon("exercise_result_canon", r.get("exercise_result_canon"))?,
        },
        witnesses: parties(r, "witnesses")?,
        stakeholders: parties(r, "target_stakeholders")?,
    })
}

fn stakeholders_of(e: &CreatedEvent) -> BTreeSet<PartyId> {
    e.signatories.iter().chain(&e.observers).cloned().collect()
}

fn intersect(a: &[PartyId], b: &BTreeSet<PartyId>) -> Vec<PartyId> {
    a.iter().filter(|p| b.contains(*p)).cloned().collect()
}

/// One transaction's events, in node order, under `format` (R5, R10). An event no
/// requested party sees is left out, and so is a transaction left with none, except for
/// [`transaction_by`]'s callers, which ask for it whole.
fn build_transaction(t: &Row<'_>, created: &[&CreatedRow], exercised: &[&ExercisedRow],
    format: &TransactionFormat) -> Result<Transaction, StoreError>
{
    let domain = domain_of(t, "domain")?;
    let seq = t.i64("offset")?;
    let mut nodes: Vec<(i32, Event)> = Vec::new();
    let ef = &format.event_format;
    match format.shape {
        Shape::LedgerEffects => {
            for c in created {
                let seen = ef.visible(&c.witnesses, Some(&c.event.template));
                if seen.is_empty() { continue; }
                nodes.push((c.event.node_id, Event::Created(ef.created(&c.event, seen))));
            }
            for x in exercised {
                let seen = ef.visible(&x.witnesses, x.event.template.as_ref());
                if seen.is_empty() { continue; }
                nodes.push((x.event.node_id, Event::Exercised(ExercisedEvent { witness_parties: seen, ..x.event.clone() })));
            }
        }
        Shape::AcsDelta => {
            // A transient contract, created and archived in this transaction, leaves no
            // trace in the delta (R5), as Canton's `acs_delta` flag marks.
            let archived_here: BTreeSet<&ContractId> = exercised.iter()
                .filter(|x| x.event.consuming).map(|x| &x.event.contract_id).collect();
            let created_here: BTreeSet<&ContractId> = created.iter().map(|c| &c.event.contract_id).collect();
            for c in created {
                if archived_here.contains(&c.event.contract_id) { continue; }
                let seers = intersect(&c.witnesses, &stakeholders_of(&c.event));
                let seen = ef.visible(&seers, Some(&c.event.template));
                if seen.is_empty() { continue; }
                nodes.push((c.event.node_id, Event::Created(ef.created(&c.event, seen))));
            }
            for x in exercised.iter().filter(|x| x.event.consuming) {
                if created_here.contains(&x.event.contract_id) { continue; }
                let seers = intersect(&x.witnesses, &x.stakeholders.iter().cloned().collect());
                let seen = ef.visible(&seers, x.event.template.as_ref());
                if seen.is_empty() { continue; }
                nodes.push((x.event.node_id, Event::Archived(ArchivedEvent {
                    offset: x.event.offset, node_id: x.event.node_id,
                    contract_id: x.event.contract_id.clone(), package: x.event.package,
                    template: x.event.template.clone(), witness_parties: seen })));
            }
        }
    }
    nodes.sort_by_key(|(n, _)| *n);
    let submitters: Vec<PartyId> = t.strs("submitters")?.into_iter().map(PartyId).collect();
    let command_id = if ef.names_any(&submitters) { t.opt_str("command_id")? } else { None };
    let transaction_hash = match t.opt_bytes("root_hash")? {
        Some(b) => Some(b.as_slice().try_into().map_err(|_| backend("root_hash: not 32 bytes"))?),
        None => None,
    };
    Ok(Transaction {
        update_id: format!("{domain}:{seq}"),
        command_id,
        effective_at: t.opt_i64("ledger_time")?,
        events: nodes.into_iter().map(|(_, e)| e).collect(),
        offset: t.i64("ledger_offset")?,
        domain,
        record_time: t.opt_i64("record_time")?,
        transaction_hash,
    })
}

fn build_reassignment(r: &Row<'_>, contract: Option<&CreatedRow>, format: &EventFormat)
    -> Result<Option<Reassignment>, StoreError>
{
    let domain = domain_of(r, "domain")?;
    let seq = r.i64("offset")?;
    let witnesses = parties(r, "witnesses")?;
    let template = contract.map(|c| c.event.template.clone());
    let seen = format.visible(&witnesses, template.as_ref());
    if seen.is_empty() { return Ok(None); }
    let counter = r.i64("counter")? as u64;
    let rid: [u8; 32] = r.bytes("reassignment_id")?.as_slice().try_into()
        .map_err(|_| backend("reassignment_id: not 32 bytes"))?;
    let source = domain_of(r, "source")?;
    let target = domain_of(r, "target")?;
    let offset = r.i64("ledger_offset")?;
    let event = if r.str("kind")? == "unassign" {
        ReassignmentEvent::Unassigned { contract_id: ContractId(r.str("contract_id")?), source, target,
            counter, reassignment_id: rid, package: contract.map(|c| c.event.package), template,
            witness_parties: seen }
    } else {
        let Some(c) = contract else {
            return Err(backend(format!("assignment {domain}:{seq} names a contract this store does not hold")));
        };
        ReassignmentEvent::Assigned { source, target, counter, reassignment_id: rid,
            created_event: CreatedEvent { offset, node_id: 0, ..format.created(&c.event, seen) } }
    };
    Ok(Some(Reassignment {
        update_id: format!("{domain}:{seq}"),
        offset,
        domain,
        record_time: r.opt_i64("record_time")?,
        submitter: r.opt_str("submitter")?.map(PartyId),
        event,
    }))
}

// ---------------------------------------------------------------------------------------
// Updates (R7, R8)

/// The updates with `after < offset <= until`, in offset order, under `format`, each one
/// filtered and an update left empty skipped, as Canton's `GetUpdates` does. At most
/// `limit` offsets are read, so a caller pages by calling again from the last offset read,
/// which this returns beside the updates.
pub async fn updates(store: &ParticipantStore, after: i64, until: i64, limit: usize, format: &UpdateFormat)
    -> Result<(Vec<Update>, i64), StoreError>
{
    let hi = until.min(after.saturating_add(limit as i64));
    if hi <= after { return Ok((Vec::new(), after)); }
    let mut s = Script::new();
    let a = s.bind(int(after));
    let b = s.bind(int(hi));
    let txs = s.stmt(format!("SELECT * FROM transaction WHERE ledger_offset > {a} AND ledger_offset <= {b} \
        ORDER BY ledger_offset"));
    let rs = s.stmt(format!("SELECT * FROM reassignment WHERE ledger_offset > {a} AND ledger_offset <= {b} \
        ORDER BY ledger_offset"));
    let cs = s.stmt(format!("SELECT {CREATED_FIELDS} FROM created WHERE ledger_offset > {a} AND ledger_offset <= {b} \
        AND node_id != NONE"));
    let xs = s.stmt(format!("SELECT {EXERCISED_FIELDS} FROM exercised WHERE ledger_offset > {a} AND ledger_offset <= {b}"));
    // The contracts the page's assignments carry, which an older offset created.
    let ac = s.stmt(format!("SELECT {CREATED_FIELDS} FROM created WHERE contract_id IN \
        (SELECT VALUE contract_id FROM reassignment WHERE ledger_offset > {a} AND ledger_offset <= {b})"));
    let mut response = store.inner.run(s).await?;
    let txs = script::take(&mut response, txs)?;
    let rs = script::take(&mut response, rs)?;
    let cs = script::take(&mut response, cs)?;
    let xs = script::take(&mut response, xs)?;
    let ac = script::take(&mut response, ac)?;
    let created: Vec<CreatedRow> = script::rows(&cs)?.iter().map(created_row).collect::<Result<_, _>>()?;
    let exercised: Vec<ExercisedRow> = script::rows(&xs)?.iter().map(exercised_row).collect::<Result<_, _>>()?;
    let contracts: BTreeMap<ContractId, CreatedRow> = script::rows(&ac)?.iter().map(created_row)
        .map(|r| r.map(|c| (c.event.contract_id.clone(), c))).collect::<Result<_, _>>()?;
    let mut out: Vec<Update> = Vec::new();
    if let Some(tf) = &format.transactions {
        for t in script::rows(&txs)? {
            let lo = t.i64("ledger_offset")?;
            let c: Vec<&CreatedRow> = created.iter().filter(|c| c.event.offset == lo).collect();
            let x: Vec<&ExercisedRow> = exercised.iter().filter(|x| x.event.offset == lo).collect();
            let tx = build_transaction(&t, &c, &x, tf)?;
            if !tx.events.is_empty() { out.push(Update::Transaction(tx)); }
        }
    }
    if let Some(rf) = &format.reassignments {
        for r in script::rows(&rs)? {
            let cid = ContractId(r.str("contract_id")?);
            if let Some(u) = build_reassignment(&r, contracts.get(&cid), rf)? {
                out.push(Update::Reassignment(Box::new(u)));
            }
        }
    }
    out.sort_by_key(Update::offset);
    Ok((out, hi))
}

/// One transaction by its participant offset or its update id, whole, under `format`.
/// `None` when no transaction has that offset or id. Its events are filtered, and it may
/// hold none: R10's `SubmitAndWaitForTransaction` returns it so.
pub async fn transaction_by(store: &ParticipantStore, at: TransactionKey<'_>, format: &TransactionFormat)
    -> Result<Option<Transaction>, StoreError>
{
    let mut s = Script::new();
    let t = match at {
        TransactionKey::Offset(o) => {
            let o = s.bind(int(o));
            s.let_var(format!("(SELECT * FROM transaction WHERE ledger_offset = {o})[0]"))
        }
        TransactionKey::Update { domain, sequence } => {
            let d = s.bind(string(domain.as_str()));
            let q = s.bind(int(sequence));
            s.let_var(format!("type::record('transaction', [{d}, {q}]).*"))
        }
    };
    let ti = s.stmt(format!("RETURN {t}"));
    let cs = s.stmt(format!("SELECT {CREATED_FIELDS} FROM created WHERE {t} != NONE \
        AND ledger_offset = {t}.ledger_offset AND node_id != NONE"));
    let xs = s.stmt(format!("SELECT {EXERCISED_FIELDS} FROM exercised WHERE {t} != NONE \
        AND ledger_offset = {t}.ledger_offset"));
    let mut response = store.inner.run(s).await?;
    let tv = script::take(&mut response, ti)?;
    if matches!(tv, surrealdb::types::Value::None | surrealdb::types::Value::Null) { return Ok(None); }
    let cs = script::take(&mut response, cs)?;
    let xs = script::take(&mut response, xs)?;
    let created: Vec<CreatedRow> = script::rows(&cs)?.iter().map(created_row).collect::<Result<_, _>>()?;
    let exercised: Vec<ExercisedRow> = script::rows(&xs)?.iter().map(exercised_row).collect::<Result<_, _>>()?;
    let row = Row::of(&tv)?;
    if row.get("ledger_offset").is_none() { return Ok(None); }
    let c: Vec<&CreatedRow> = created.iter().collect();
    let x: Vec<&ExercisedRow> = exercised.iter().collect();
    build_transaction(&row, &c, &x, format).map(Some)
}

/// Which transaction [`transaction_by`] reads.
#[derive(Clone, Copy, Debug)]
pub enum TransactionKey<'a> {
    Offset(i64),
    /// The update id's parts (R8): the domain and the sequence its verdict landed at.
    Update { domain: &'a DomainId, sequence: i64 },
}

/// One update by offset, under `format`: a transaction, or a reassignment. `None` when
/// nothing has that offset or the filter leaves it empty, as Canton's `GetUpdateByOffset`
/// answers `NOT_FOUND` then.
pub async fn update_at(store: &ParticipantStore, offset: i64, format: &UpdateFormat)
    -> Result<Option<Update>, StoreError>
{
    if offset <= 0 { return Ok(None); }
    let (mut found, _) = updates(store, offset - 1, offset, 1, format).await?;
    Ok(found.pop())
}

/// One update by its id, `<domain>:<sequence>` (R8). A malformed id is `None`.
pub async fn update_by_id(store: &ParticipantStore, id: &str, format: &UpdateFormat)
    -> Result<Option<Update>, StoreError>
{
    let Some(offset) = offset_of_update_id(store, id).await? else { return Ok(None) };
    update_at(store, offset, format).await
}

/// The participant offset of the update named `id`, if this store applied one.
pub async fn offset_of_update_id(store: &ParticipantStore, id: &str) -> Result<Option<i64>, StoreError> {
    let Some((d, q)) = id.rsplit_once(':') else { return Ok(None) };
    let (Ok(domain), Ok(sequence)) = (DomainId::new(d), q.parse::<i64>()) else { return Ok(None) };
    let mut s = Script::new();
    let d = s.bind(string(domain.as_str()));
    let q = s.bind(int(sequence));
    let i = s.stmt(format!("RETURN type::record('transaction', [{d}, {q}]).ledger_offset \
        ?? type::record('reassignment', [{d}, {q}]).ledger_offset"));
    let mut r = store.inner.run(s).await?;
    Ok(match script::take(&mut r, i)? {
        surrealdb::types::Value::Number(surrealdb::types::Number::Int(n)) => Some(n),
        _ => None,
    })
}

// ---------------------------------------------------------------------------------------
// The active contract set (R6)

/// One page of the active contract set at `at`, under `format`, in `(contract id,
/// domain)` order after `after`. Returns the entries and where the next page starts,
/// `None` after the last.
///
/// A contract is active on domain D at X when its last activation on D at or before X
/// (its create, or an assignment to D) has no later deactivation on D at or before X (an
/// archive there, or an unassignment from D). A party sees it when it is a stakeholder,
/// hosted here when the contract reached this store, and requested.
pub async fn active_contracts(store: &ParticipantStore, at: i64, format: &EventFormat,
    after: Option<&ContractId>, limit: usize) -> Result<(Vec<ActiveContract>, Option<ContractId>), StoreError>
{
    let mut s = Script::new();
    let x = s.bind(int(at));
    let after_id = s.bind(string(after.map(|c| c.0.clone()).unwrap_or_default()));
    let l = s.bind(int(limit as i64));
    let ids = s.let_var(format!("(SELECT VALUE contract_id FROM created WHERE ledger_offset <= {x} \
        AND contract_id > {after_id} ORDER BY contract_id LIMIT {l})"));
    let cs = s.stmt(format!("SELECT {CREATED_FIELDS} FROM created WHERE contract_id IN {ids}"));
    let rs = s.stmt(format!("SELECT contract_id, kind, source, target, ledger_offset, counter FROM reassignment \
        WHERE contract_id IN {ids} AND ledger_offset <= {x}"));
    let xs = s.stmt(format!("SELECT contract_id, domain, ledger_offset FROM exercised \
        WHERE consuming = true AND contract_id IN {ids} AND ledger_offset <= {x}"));
    let n = s.stmt(format!("RETURN array::len({ids})"));
    let mut response = store.inner.run(s).await?;
    let cs = script::take(&mut response, cs)?;
    let rs = script::take(&mut response, rs)?;
    let xs = script::take(&mut response, xs)?;
    let n = match script::take(&mut response, n)? {
        surrealdb::types::Value::Number(surrealdb::types::Number::Int(n)) => n as usize,
        other => return Err(backend(format!("page length {other:?}"))),
    };
    let mut created: Vec<CreatedRow> = script::rows(&cs)?.iter().map(created_row).collect::<Result<_, _>>()?;
    created.sort_by(|a, b| a.event.contract_id.cmp(&b.event.contract_id));
    // (contract, domain) -> (activation offset, counter), and deactivations.
    type Key = (ContractId, DomainId);
    let mut activated: BTreeMap<Key, (i64, u64, bool)> = BTreeMap::new();
    let mut deactivated: BTreeMap<Key, Vec<i64>> = BTreeMap::new();
    let mut activate = |k: Key, off: i64, counter: u64, assigned: bool| {
        let e = activated.entry(k).or_insert((off, counter, assigned));
        if off > e.0 { *e = (off, counter, assigned); }
    };
    for c in &created {
        // A contract that entered this store by assignment has no node id; its
        // assignment record activates it below.
        if let (Some(d), true) = (&c.first_domain, c.event.node_id_set()) {
            activate((c.event.contract_id.clone(), d.clone()), c.event.offset, 0, false);
        }
    }
    for r in script::rows(&rs)? {
        let cid = ContractId(r.str("contract_id")?);
        let off = r.i64("ledger_offset")?;
        if r.str("kind")? == "assign" {
            activate((cid, domain_of(&r, "target")?), off, r.i64("counter")? as u64, true);
        } else {
            deactivated.entry((cid, domain_of(&r, "source")?)).or_default().push(off);
        }
    }
    for r in script::rows(&xs)? {
        let cid = ContractId(r.str("contract_id")?);
        deactivated.entry((cid, domain_of(&r, "domain")?)).or_default().push(r.i64("ledger_offset")?);
    }
    let rows: BTreeMap<&ContractId, &CreatedRow> = created.iter().map(|c| (&c.event.contract_id, c)).collect();
    let mut out = Vec::new();
    for ((cid, domain), (off, counter, assigned)) in &activated {
        let gone = deactivated.get(&(cid.clone(), domain.clone()))
            .is_some_and(|ds| ds.iter().any(|d| d >= off));
        if gone { continue; }
        let Some(c) = rows.get(cid) else { continue };
        let seers = intersect(&c.witnesses, &stakeholders_of(&c.event));
        let seen = format.visible(&seers, Some(&c.event.template));
        if seen.is_empty() { continue; }
        out.push(ActiveContract {
            created_event: CreatedEvent { offset: *off, node_id: if *assigned { 0 } else { c.event.node_id },
                ..format.created(&c.event, seen) },
            domain: domain.clone(),
            reassignment_counter: *counter,
        });
    }
    let next = (n >= limit).then(|| created.last().map(|c| c.event.contract_id.clone())).flatten();
    Ok((out, next))
}

impl CreatedEvent {
    /// Whether this row came from a transaction's create, which records its node.
    fn node_id_set(&self) -> bool { self.node_id >= 0 }

    /// The contract's disclosable form (#316, D1): every field its id commits to, which
    /// the wire encodes as `created_event_blob`. Read from the stored creation, so it
    /// recomputes the contract's id.
    pub fn disclosable(&self) -> altcanton_validation::InputContract {
        altcanton_validation::InputContract {
            contract_id: self.contract_id.clone(),
            salt: self.salt,
            created_at: self.created_at,
            package: self.package,
            code_ref: self.template.clone(),
            signatories: self.signatories.clone(),
            observers: self.observers.clone(),
            arguments: self.create_arguments.clone(),
        }
    }
}

/// The parties named in a list of strings, for a caller building a format.
pub fn party_list(names: impl IntoIterator<Item = String>) -> Vec<PartyId> {
    names.into_iter().map(PartyId).collect()
}
