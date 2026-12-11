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

/// Why a read failed: the offset it names is pruned (#254, design section 7), or the
/// store failed.
#[derive(Debug)]
pub enum ReadError {
    /// Canton's `PARTICIPANT_PRUNED_DATA_ACCESSED`: `earliest` is the earliest offset the
    /// same request may name.
    Pruned { earliest: i64 },
    Store(StoreError),
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ReadError::Pruned { earliest } =>
                write!(f, "the offset is pruned; the earliest offset to read from is {earliest}"),
            ReadError::Store(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ReadError {}

impl From<StoreError> for ReadError {
    fn from(e: StoreError) -> ReadError { ReadError::Store(e) }
}

/// The store's `pruned_up_to.started` mark, as a statement of `s`: **every read reads it in
/// the same transaction as the data it guards** (design section 7), so it sees either a
/// batch's mark or every record the batch deletes, never a half-pruned range.
fn pruned_mark(s: &mut Script) -> usize {
    s.stmt(format!("RETURN {}.started ?? 0", crate::prune::MARKS))
}

fn take_mark(r: &mut surrealdb::IndexedResults, i: usize) -> Result<i64, StoreError> {
    match script::take(r, i)? {
        surrealdb::types::Value::Number(surrealdb::types::Number::Int(n)) => Ok(n),
        other => Err(backend(format!("the pruning mark is {other:?}"))),
    }
}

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
    /// The interfaces whose matching filter asked for the contract's view (#264, I11), sorted
    /// by interface. The participant computes each view as it serves the event.
    pub interface_views: Vec<CodeRef>,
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
    /// Canton's `implemented_interfaces`: the interfaces of matching filters that asked for a
    /// view, which the contract's build implements (#264, I11).
    pub implemented_interfaces: Vec<CodeRef>,
}

/// An exercise, under `LEDGER_EFFECTS`, with its result (R3).
#[derive(Clone, Debug, PartialEq)]
pub struct ExercisedEvent {
    pub offset: i64,
    pub node_id: i32,
    pub contract_id: ContractId,
    pub package: Option<PackageId>,
    pub template: Option<CodeRef>,
    /// The interface the choice was exercised through, Canton's `interface_id` (#264, I11).
    pub interface: Option<CodeRef>,
    pub choice: String,
    pub choice_argument: FieldMap,
    pub acting_parties: Vec<PartyId>,
    pub consuming: bool,
    pub witness_parties: Vec<PartyId>,
    pub last_descendant_node_id: i32,
    /// `None` only for an exercise written without one, which no participant path does.
    pub exercise_result: Option<Value>,
    /// As [`ArchivedEvent::implemented_interfaces`], for a consuming exercise only, as Canton's.
    pub implemented_interfaces: Vec<CodeRef>,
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

/// One party's filters: a wildcard, templates by code ref across packages (R13), or
/// interfaces (#264, I11). No filter at all is a wildcard, as in Canton.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filters {
    pub wildcard: bool,
    pub templates: Vec<CodeRef>,
    /// A wildcard filter asked for `created_event_blob` (#316, D2).
    pub wildcard_blob: bool,
    /// The templates whose filter asked for `created_event_blob`, each also in `templates`.
    pub template_blobs: Vec<CodeRef>,
    pub interfaces: Vec<InterfaceFilter>,
}

/// Canton's `InterfaceFilter`, with the template builds that implement the interface already
/// found: a read store knows no schema, so the participant resolves them from the builds it
/// loaded, as Canton resolves an interface filter through its package metadata.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InterfaceFilter {
    pub interface: CodeRef,
    /// Every `(package, template)` whose build declares an instance of `interface`. A contract
    /// matches when its creation build and template are here.
    pub implementers: BTreeSet<(PackageId, CodeRef)>,
    pub include_view: bool,
    pub include_blob: bool,
}

impl InterfaceFilter {
    fn matches(&self, template: Option<&CodeRef>, package: Option<&PackageId>) -> bool {
        match (package, template) {
            (Some(p), Some(t)) => self.implementers.contains(&(*p, t.clone())),
            _ => false,
        }
    }
}

impl Filters {
    pub fn wildcard() -> Filters { Filters { wildcard: true, ..Filters::default() } }

    /// A wildcard that also asks for every created event's blob.
    pub fn wildcard_with_blobs() -> Filters { Filters { wildcard: true, wildcard_blob: true, ..Filters::default() } }

    fn matches(&self, template: Option<&CodeRef>, package: Option<&PackageId>) -> bool {
        if self.wildcard || (self.templates.is_empty() && self.interfaces.is_empty()) { return true; }
        template.is_some_and(|t| self.templates.contains(t))
            || self.interfaces.iter().any(|i| i.matches(template, package))
    }

    /// Whether a filter here that matches `template` asks for the blob. The flags of every
    /// matching filter are ORed, as Canton's are. "No filter at all" is a wildcard without
    /// one.
    fn blob(&self, template: &CodeRef, package: &PackageId) -> bool {
        (self.wildcard && self.wildcard_blob) || self.template_blobs.contains(template)
            || self.interfaces.iter().any(|i| i.include_blob && i.matches(Some(template), Some(package)))
    }

    /// The interfaces of the filters here that match and ask for a view.
    fn views<'a>(&'a self, template: Option<&'a CodeRef>, package: Option<&'a PackageId>)
        -> impl Iterator<Item = &'a CodeRef> + 'a
    {
        self.interfaces.iter().filter(move |i| i.include_view && i.matches(template, package)).map(|i| &i.interface)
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

    /// The parties among `seers` this format shows an event of `template`, created under
    /// `package`, to.
    fn visible(&self, seers: &[PartyId], template: Option<&CodeRef>, package: Option<&PackageId>) -> Vec<PartyId> {
        let mut out: BTreeSet<PartyId> = BTreeSet::new();
        for p in seers {
            let by = self.by_party.get(p).is_some_and(|f| f.matches(template, package));
            let any = self.any_party.as_ref().is_some_and(|f| f.matches(template, package));
            if by || any { out.insert(p.clone()); }
        }
        out.into_iter().collect()
    }

    /// Whether a created event of `template`, which `seen` (from [`EventFormat::visible`])
    /// see, carries its blob: some filter of a party in `seen`, or of `any_party`, that
    /// matches it asks for one (#316, D2). An event no requested party sees is left out
    /// before this is asked.
    fn blob(&self, seen: &[PartyId], template: &CodeRef, package: &PackageId) -> bool {
        self.any_party.as_ref().is_some_and(|f| f.blob(template, package))
            || seen.iter().any(|p| self.by_party.get(p).is_some_and(|f| f.blob(template, package)))
    }

    /// The interfaces whose view a filter of a party in `seen`, or of `any_party`, that matches
    /// the event asks for, each once, in order (#264, I11). Canton ORs the flags as it ORs the
    /// blob's.
    fn views(&self, seen: &[PartyId], template: Option<&CodeRef>, package: Option<&PackageId>) -> Vec<CodeRef> {
        let mut out: BTreeSet<CodeRef> = BTreeSet::new();
        if let Some(f) = &self.any_party { out.extend(f.views(template, package).cloned()); }
        for p in seen {
            if let Some(f) = self.by_party.get(p) { out.extend(f.views(template, package).cloned()); }
        }
        out.into_iter().collect()
    }

    /// The created event `c` as the parties in `seen` read it, under this format.
    fn created(&self, c: &CreatedEvent, seen: Vec<PartyId>) -> CreatedEvent {
        let include_blob = self.blob(&seen, &c.template, &c.package);
        let interface_views = self.views(&seen, Some(&c.template), Some(&c.package));
        CreatedEvent { witness_parties: seen, include_blob, interface_views, ..c.clone() }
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
    ledger_offset, node_id, witnesses, created_at_micros, salt, \
    array::distinct(->signatory->party.party_id) AS signatories, \
    array::distinct(->observer->party.party_id) AS observers";

const EXERCISED_FIELDS: &str = "domain, offset, contract_id, package, template_module, template_name, \
    interface_module, interface_name, choice_name, \
    choice_argument_canon, acting_parties, consuming, witnesses, node_id, last_descendant_node_id, \
    exercise_result_canon, target_stakeholders, ledger_offset";

/// A created row, before a filter names who sees it.
#[derive(Clone)]
struct CreatedRow { event: CreatedEvent, witnesses: Vec<PartyId> }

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
        interface_views: Vec::new(),
    };
    Ok(CreatedRow { event, witnesses: parties(r, "witnesses")? })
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
            interface: match (r.opt_str("interface_module")?, r.opt_str("interface_name")?) {
                (Some(m), Some(n)) => Some(CodeRef::new(&m, &n)),
                _ => None,
            },
            choice: r.str("choice_name")?,
            choice_argument: fieldmap_from_canon("choice_argument_canon", r.get("choice_argument_canon"))?,
            acting_parties: parties(r, "acting_parties")?,
            consuming: r.bool("consuming")?,
            witness_parties: Vec::new(),
            last_descendant_node_id: r.i64("last_descendant_node_id")? as i32,
            exercise_result: value_from_canon("exercise_result_canon", r.get("exercise_result_canon"))?,
            implemented_interfaces: Vec::new(),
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
                let seen = ef.visible(&c.witnesses, Some(&c.event.template), Some(&c.event.package));
                if seen.is_empty() { continue; }
                nodes.push((c.event.node_id, Event::Created(ef.created(&c.event, seen))));
            }
            for x in exercised {
                let seen = ef.visible(&x.witnesses, x.event.template.as_ref(), x.event.package.as_ref());
                if seen.is_empty() { continue; }
                let implemented_interfaces = if x.event.consuming {
                    ef.views(&seen, x.event.template.as_ref(), x.event.package.as_ref())
                } else { Vec::new() };
                nodes.push((x.event.node_id, Event::Exercised(ExercisedEvent { witness_parties: seen,
                    implemented_interfaces, ..x.event.clone() })));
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
                let seen = ef.visible(&seers, Some(&c.event.template), Some(&c.event.package));
                if seen.is_empty() { continue; }
                nodes.push((c.event.node_id, Event::Created(ef.created(&c.event, seen))));
            }
            for x in exercised.iter().filter(|x| x.event.consuming) {
                if created_here.contains(&x.event.contract_id) { continue; }
                let seers = intersect(&x.witnesses, &x.stakeholders.iter().cloned().collect());
                let seen = ef.visible(&seers, x.event.template.as_ref(), x.event.package.as_ref());
                if seen.is_empty() { continue; }
                let implemented_interfaces = ef.views(&seen, x.event.template.as_ref(), x.event.package.as_ref());
                nodes.push((x.event.node_id, Event::Archived(ArchivedEvent {
                    offset: x.event.offset, node_id: x.event.node_id,
                    contract_id: x.event.contract_id.clone(), package: x.event.package,
                    template: x.event.template.clone(), witness_parties: seen, implemented_interfaces })));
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
    let seen = format.visible(&witnesses, template.as_ref(), contract.map(|c| &c.event.package));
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
///
/// **Fails [`ReadError::Pruned`] when `after` is below the store's pruned offset**, checked
/// in the page's own transaction: a page that a prune overtook fails rather than skip what
/// it deleted.
pub async fn updates(store: &ParticipantStore, after: i64, until: i64, limit: usize, format: &UpdateFormat)
    -> Result<(Vec<Update>, i64), ReadError>
{
    let hi = until.min(after.saturating_add(limit as i64));
    let mut s = Script::transaction();
    let mark = pruned_mark(&mut s);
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
    let started = take_mark(&mut response, mark)?;
    if after < started { return Err(ReadError::Pruned { earliest: started }); }
    if hi <= after { return Ok((Vec::new(), after)); }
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
///
/// A transaction at or below the store's pruned offset fails [`ReadError::Pruned`], read
/// in the same transaction; one a prune deleted, named by its update id, is `None`.
pub async fn transaction_by(store: &ParticipantStore, at: TransactionKey<'_>, format: &TransactionFormat)
    -> Result<Option<Transaction>, ReadError>
{
    let mut s = Script::transaction();
    let mark = pruned_mark(&mut s);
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
    let started = take_mark(&mut response, mark)?;
    if let TransactionKey::Offset(o) = at && o <= started {
        return Err(ReadError::Pruned { earliest: started + 1 });
    }
    let tv = script::take(&mut response, ti)?;
    if matches!(tv, surrealdb::types::Value::None | surrealdb::types::Value::Null) { return Ok(None); }
    let cs = script::take(&mut response, cs)?;
    let xs = script::take(&mut response, xs)?;
    let created: Vec<CreatedRow> = script::rows(&cs)?.iter().map(created_row).collect::<Result<_, _>>()?;
    let exercised: Vec<ExercisedRow> = script::rows(&xs)?.iter().map(exercised_row).collect::<Result<_, _>>()?;
    let row = Row::of(&tv)?;
    if row.get("ledger_offset").is_none() { return Ok(None); }
    // A tree a prune kept, below the mark, is not served either.
    if row.i64("ledger_offset")? <= started { return Err(ReadError::Pruned { earliest: started + 1 }); }
    let c: Vec<&CreatedRow> = created.iter().collect();
    let x: Vec<&ExercisedRow> = exercised.iter().collect();
    Ok(Some(build_transaction(&row, &c, &x, format)?))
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
///
/// An offset at or below the store's pruned offset fails [`ReadError::Pruned`].
pub async fn update_at(store: &ParticipantStore, offset: i64, format: &UpdateFormat)
    -> Result<Option<Update>, ReadError>
{
    if offset <= 0 { return Ok(None); }
    match updates(store, offset - 1, offset, 1, format).await {
        Ok((mut found, _)) => Ok(found.pop()),
        Err(ReadError::Pruned { earliest }) => Err(ReadError::Pruned { earliest: earliest + 1 }),
        Err(e) => Err(e),
    }
}

/// One update by its id, `<domain>:<sequence>` (R8). A malformed id is `None`, and so is
/// one a prune deleted: nothing maps its id to an offset any more (design section 7). One
/// a prune kept below its mark fails [`ReadError::Pruned`].
pub async fn update_by_id(store: &ParticipantStore, id: &str, format: &UpdateFormat)
    -> Result<Option<Update>, ReadError>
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

/// Where the next page of an active contract set starts (#338).
///
/// The set is read in two parts, both as they stood at `end`, the ledger end when the
/// stream's first page was read, so that updates applied while the stream is open change
/// nothing it returns (R6: the answer for an offset never changes):
///
/// - **open at `end`**: the records in `active`, in `(contract id, domain, activation
///   offset)` key order, together with those an update after `end` has since moved to
///   `deactivation`. A page takes them in one transaction, so each record is in exactly
///   one of the two tables, and the page covers one key range of both.
/// - **closed in (`at`, `end`]**: the key range of `deactivation` between the two, which
///   no later update can add to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AcsCursor { end: i64, part: AcsPart }

#[derive(Clone, Debug, PartialEq, Eq)]
enum AcsPart {
    /// After this `active` key, or from the start.
    Open(Option<(String, String, i64)>),
    /// After this `deactivation` key, or from the start.
    Closed(Option<(i64, String, String, i64)>),
}

/// One page of the active contract set at `at`, under `format`, from `after`. Returns the
/// entries and where the next page starts, `None` after the last. A page holds at most
/// `limit` records, plus any that updates applied since the stream began moved out of
/// `active` within its key range. A page whose records `format` hides all returns no
/// entries and a cursor.
///
/// A contract is active on domain D at X when its last activation on D at or before X
/// (its create, or an assignment to D) has no later deactivation on D at or before X (an
/// archive there, or an unassignment from D). A party sees it when it is a stakeholder,
/// hosted here when the contract reached this store, and requested.
///
/// **The read costs the ACS at the ledger end plus the updates after `at`** (#338), not the
/// store's history before `at`. The open records are the ACS at the end; one opened after
/// `at` is walked and skipped. The records closed after `at` are a key range of
/// `deactivation`; one that also opened after `at` is walked and skipped. So a read at an
/// old offset pays for everything that changed since it. `crate::acs_facts` says how the
/// records are written.
///
/// **`at` below the store's pruned offset fails [`ReadError::Pruned`]**, checked in each
/// page's own transaction, so a stream that a prune overtakes fails rather than miss the
/// deactivations the prune deleted.
pub async fn active_contracts(store: &ParticipantStore, at: i64, format: &EventFormat,
    after: Option<&AcsCursor>, limit: usize) -> Result<(Vec<ActiveContract>, Option<AcsCursor>), ReadError>
{
    let (page, end, next) = acs_page(store, at, after, limit).await?;
    let mut out = Vec::new();
    for (r, c) in &page {
        let seers = intersect(&c.witnesses, &stakeholders_of(&c.event));
        let seen = format.visible(&seers, Some(&c.event.template), Some(&c.event.package));
        if seen.is_empty() { continue; }
        out.push(ActiveContract {
            created_event: CreatedEvent { offset: r.activated,
                node_id: if r.assigned { 0 } else { c.event.node_id },
                ..format.created(&c.event, seen) },
            domain: r.domain.clone(),
            reassignment_counter: r.counter,
        });
    }
    Ok((out, next.map(|part| AcsCursor { end, part })))
}

impl CreatedEvent {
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

/// An activation record, as a page reads it.
struct ActivationRow { contract_id: String, domain: DomainId, activated: i64, counter: u64, assigned: bool,
    deactivated: Option<i64> }

fn activation_row(r: &Row<'_>) -> Result<ActivationRow, StoreError> {
    Ok(ActivationRow { contract_id: r.str("contract_id")?, domain: domain_of(r, "domain")?,
        activated: r.i64("activated")?, counter: r.i64("counter")? as u64, assigned: r.bool("assigned")?,
        deactivated: r.opt_i64("deactivated")? })
}

const ACTIVATION_FIELDS: &str = "contract_id, domain, activated, counter, assigned, deactivated";

/// The key range one page of `part` scans, as a SurrealQL `FROM` target. `x` and `e` are
/// the script's variables for `at` and the stream's end.
fn acs_range(s: &mut Script, part: &AcsPart, x: &str, e: &str) -> String {
    match part {
        AcsPart::Open(None) => "active:..".to_string(),
        AcsPart::Open(Some((c, d, o))) => {
            let (c, d, o) = (s.bind(string(c.clone())), s.bind(string(d.clone())), s.bind(int(*o)));
            format!("active:[{c}, {d}, {o}]>..")
        }
        // Closed in (at, end]: the keys from `[at + 1]` up to, not including, `[end + 1]`.
        AcsPart::Closed(None) => format!("deactivation:[{x} + 1]..[{e} + 1]"),
        AcsPart::Closed(Some((y, c, d, o))) => {
            let (y, c, d, o) = (s.bind(int(*y)), s.bind(string(c.clone())), s.bind(string(d.clone())), s.bind(int(*o)));
            format!("deactivation:[{y}, {c}, {d}, {o}]>..[{e} + 1]")
        }
    }
}

/// Reads one page, in one transaction: its activation records, each with its created
/// record, the stream's end, and the next part.
#[allow(clippy::type_complexity)]
async fn acs_page(store: &ParticipantStore, at: i64, after: Option<&AcsCursor>, limit: usize)
    -> Result<(Vec<(ActivationRow, CreatedRow)>, i64, Option<AcsPart>), ReadError>
{
    let limit = limit.max(1);
    let part = after.map(|c| c.part.clone()).unwrap_or(AcsPart::Open(None));
    let mut s = Script::transaction();
    let mark = pruned_mark(&mut s);
    let x = s.bind(int(at));
    let l = s.bind(int(limit as i64));
    let e = match after {
        Some(c) => s.bind(int(c.end)),
        None => s.let_var("(type::record('counter', ['ledger_offset']).value ?? 0)"),
    };
    let ei = s.stmt(format!("RETURN {e}"));
    let from = acs_range(&mut s, &part, &x, &e);
    let taken = s.let_var(format!("(SELECT {ACTIVATION_FIELDS} FROM {from} WHERE activated <= {x} LIMIT {l})"));
    let rows = match &part {
        AcsPart::Closed(_) => taken.clone(),
        AcsPart::Open(cursor) => {
            // The records open at `end` that an update since has moved out of `active`,
            // within this page's key range: after the cursor and, when the page is full,
            // up to its last key.
            let key = "[contract_id, domain, activated]";
            let lower = match cursor {
                None => String::new(),
                Some((c, d, o)) => {
                    let (c, d, o) = (s.bind(string(c.clone())), s.bind(string(d.clone())), s.bind(int(*o)));
                    format!(" AND {key} > [{c}, {d}, {o}]")
                }
            };
            let last = s.let_var(format!("(IF array::len({taken}) = {l} {{ \
                LET $z = {taken}[{l} - 1]; [$z.contract_id, $z.domain, $z.activated] }} ELSE {{ NONE }})"));
            let moved = s.let_var(format!("(SELECT {ACTIVATION_FIELDS} FROM deactivation:[{e} + 1].. \
                WHERE activated <= {x}{lower} AND ({last} = NONE OR {key} <= {last}))"));
            s.let_var(format!("array::concat({taken}, {moved})"))
        }
    };
    let ti = s.stmt(format!("RETURN array::len({taken})"));
    let ri = s.stmt(format!("RETURN {rows}"));
    let ci = s.stmt(format!("SELECT {CREATED_FIELDS} FROM \
        array::distinct(array::map({rows}, |$r| type::record('created', $r.contract_id)))"));
    let mut response = store.inner.run(s).await?;
    let started = take_mark(&mut response, mark)?;
    if at < started { return Err(ReadError::Pruned { earliest: started }); }
    let end = match script::take(&mut response, ei)? {
        surrealdb::types::Value::Number(surrealdb::types::Number::Int(n)) => n,
        other => return Err(backend(format!("the ledger end is {other:?}")).into()),
    };
    let taken = match script::take(&mut response, ti)? {
        surrealdb::types::Value::Number(surrealdb::types::Number::Int(n)) => n as usize,
        other => return Err(backend(format!("page length {other:?}")).into()),
    };
    let rows_v = script::take(&mut response, ri)?;
    let cs = script::take(&mut response, ci)?;
    let created: BTreeMap<String, CreatedRow> = script::rows(&cs)?.iter().map(created_row)
        .map(|r| r.map(|c| (c.event.contract_id.0.clone(), c))).collect::<Result<_, _>>()?;
    let rows: Vec<ActivationRow> = script::rows(&rows_v)?.iter().map(activation_row).collect::<Result<_, _>>()?;
    // The cursor follows the last record the page's own scan took, the first `taken`.
    let next = match (&part, taken >= limit) {
        (AcsPart::Open(_), true) => {
            let r = &rows[taken - 1];
            Some(AcsPart::Open(Some((r.contract_id.clone(), r.domain.as_str().to_string(), r.activated))))
        }
        (AcsPart::Open(_), false) => Some(AcsPart::Closed(None)),
        (AcsPart::Closed(_), true) => {
            let r = &rows[taken - 1];
            let y = r.deactivated.ok_or_else(|| backend("a closed record without its offset"))?;
            Some(AcsPart::Closed(Some((y, r.contract_id.clone(), r.domain.as_str().to_string(), r.activated))))
        }
        (AcsPart::Closed(_), false) => None,
    };
    let mut page = Vec::with_capacity(rows.len());
    for r in rows {
        // One contract may have two records in a page (active on two domains).
        let c = created.get(&r.contract_id).cloned()
            .ok_or_else(|| backend(format!("no created record for {}", r.contract_id)))?;
        page.push((r, c));
    }
    Ok((page, end, next))
}

/// The activation records the ACS read at `at` walks, in pages of `limit`, for #338's
/// measurement and its test. Counted, not observed: SurrealDB's `EXPLAIN FULL` (4.0.1, and
/// 4.1.0 as measured on 2026-12-10) reports the rows a plan's filter passes, not the rows its
/// scan reads. A page's scan
/// walks its key range in order and stops at its `limit`th match (its plan is
/// `Limit`, `Filter`, `RecordIdScan`), so it walks every record from where it starts to the
/// last one it takes, or to the end of the range when it takes fewer; an open page also
/// walks every record closed after the stream's end, so a stream open while many updates
/// apply pays for those once per page. This counts those records. Each page
/// then reads as many created records, by id, as it returns.
#[doc(hidden)]
pub async fn active_contracts_rows_read(store: &ParticipantStore, at: i64, limit: usize)
    -> Result<u64, StoreError>
{
    let everyone = EventFormat { by_party: BTreeMap::new(), any_party: Some(Filters::wildcard()) };
    let mut cursor: Option<AcsCursor> = None;
    let mut total = 0;
    loop {
        let (_, next) = active_contracts(store, at, &everyone, cursor.as_ref(), limit).await.map_err(backend)?;
        let end = match (&next, &cursor) {
            (Some(n), _) => n.end,
            (None, Some(c)) => c.end,
            (None, None) => store.ledger_end().await?,
        };
        let part = cursor.as_ref().map(|c| c.part.clone()).unwrap_or(AcsPart::Open(None));
        let mut s = Script::new();
        let x = s.bind(int(at));
        let e = s.bind(int(end));
        let from = acs_range(&mut s, &part, &x, &e);
        let upto = match next.as_ref().map(|n| &n.part) {
            Some(AcsPart::Open(Some((c, d, o)))) => {
                let (c, d, o) = (s.bind(string(c.clone())), s.bind(string(d.clone())), s.bind(int(*o)));
                format!(" WHERE id <= type::record('active', [{c}, {d}, {o}])")
            }
            Some(AcsPart::Closed(Some((y, c, d, o)))) => {
                let (y, c, d, o) = (s.bind(int(*y)), s.bind(string(c.clone())), s.bind(string(d.clone())), s.bind(int(*o)));
                format!(" WHERE id <= type::record('deactivation', [{y}, {c}, {d}, {o}])")
            }
            _ => String::new(),
        };
        let moved = match part {
            AcsPart::Open(_) => format!(" + array::len((SELECT VALUE id FROM deactivation:[{e} + 1]..))"),
            AcsPart::Closed(_) => String::new(),
        };
        let i = s.stmt(format!("RETURN array::len((SELECT VALUE id FROM {from}{upto})){moved}"));
        let mut response = store.inner.run(s).await?;
        match script::take(&mut response, i)? {
            surrealdb::types::Value::Number(surrealdb::types::Number::Int(n)) => total += n as u64,
            other => return Err(backend(format!("walked {other:?}"))),
        }
        match next { Some(n) => cursor = Some(n), None => return Ok(total) }
    }
}

/// The parties named in a list of strings, for a caller building a format.
pub fn party_list(names: impl IntoIterator<Item = String>) -> Vec<PartyId> {
    names.into_iter().map(PartyId).collect()
}
