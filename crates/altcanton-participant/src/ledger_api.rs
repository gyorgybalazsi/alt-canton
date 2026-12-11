//! #260's read API on the wire: Canton's `StateService` and `UpdateService`, served on the
//! participant's `--listen` address beside `Submission` (R1), over the store reads in
//! `altcanton_view::reads`.
//!
//! **Every call checks the caller's rights** (issue #317's A2, D6), as Canton's
//! `StateServiceAuthorization` and `UpdateServiceAuthorization` do: `CanReadAs` for every
//! party a format names, `CanReadAsAnyParty` for a format that reads for any party, and only an
//! authenticated user for `GetLedgerEnd`. A running stream is re-checked (D9, `crate::auth`).
//! Under `--auth none` every caller holds every right. Every read names its parties, and a party
//! this participant does not host sees nothing, because an event's witnesses hold only
//! hosted parties (R5).

use crate::auth::{event_format_needs, update_format_needs, Guard};
use crate::interface_views::ServedViews;
use crate::run::ReportedOutcome;
use altcanton_auth::rights::Need;
use altcanton_model::{CodeRef, DomainId, PartyId};
use altcanton_proto::ledger as pb;
use altcanton_proto::transaction as tx;
use altcanton_view::reads::{self, EventFormat, Filters, Shape, TransactionFormat, UpdateFormat};
use altcanton_view::ParticipantStore;
use std::pin::Pin;
use std::sync::Arc;
use tokio::sync::broadcast::Receiver;
use tokio_stream::Stream;
use tonic::{Request, Response, Status};

/// How many offsets one store read covers, and how many contracts one ACS page holds.
pub const PAGE: usize = 100;

fn store_status(e: altcanton_validation::StoreError) -> Status {
    Status::unavailable(format!("the participant's store failed: {e:?}"))
}

/// A read that failed: a pruned offset is Canton's `PARTICIPANT_PRUNED_DATA_ACCESSED`
/// (`FAILED_PRECONDITION`, the earliest offset the request may name in `earliest_offset`,
/// `RequestValidationErrors.scala` and `LedgerApiErrors.scala` at `3694e3f`, read
/// 2026-12-10); anything else is the store's. The context travels as Canton's does, in a
/// `google.rpc.ErrorInfo` in the status details, and as a header beside it.
pub fn read_status(e: reads::ReadError) -> Status {
    match e {
        reads::ReadError::Pruned { earliest } => coded_status(
            "PARTICIPANT_PRUNED_DATA_ACCESSED",
            format!("the requested offset is pruned; the earliest offset to read from is {earliest}"),
            &[("earliest_offset", earliest.to_string())]),
        reads::ReadError::Store(e) => store_status(e),
    }
}

/// A `FAILED_PRECONDITION` naming a Canton error id: the message starts with the id, and
/// the status details carry a `google.rpc.ErrorInfo` whose `reason` is the id and whose
/// metadata is `context`, which also goes out as headers. Canton's message also carries a
/// category and a correlation id, `ID(9,abc):`; this one carries the id alone.
pub fn coded_status(id: &str, message: String, context: &[(&'static str, String)]) -> Status {
    coded_status_as(tonic::Code::FailedPrecondition, id, message, context)
}

/// [`coded_status`], under another gRPC code.
pub fn coded_status_as(code: tonic::Code, id: &str, message: String, context: &[(&'static str, String)]) -> Status {
    use tonic_types::{ErrorDetails, StatusExt};
    let info: std::collections::HashMap<String, String> =
        context.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
    let mut s = Status::with_error_details(code, format!("{id}: {message}"),
        ErrorDetails::with_error_info(id, "altcanton", info));
    for (k, v) in context {
        if let Ok(v) = v.parse() { s.metadata_mut().insert(*k, v); }
    }
    s
}

// ---------------------------------------------------------------------------------------
// Wire to model

fn filters_of(f: &pb::Filters) -> Result<Filters, Status> {
    use pb::cumulative_filter::IdentifierFilter;
    let mut out = Filters::default();
    for c in &f.cumulative {
        match &c.identifier_filter {
            None => out.wildcard = true,
            Some(IdentifierFilter::WildcardFilter(w)) => {
                out.wildcard = true;
                out.wildcard_blob |= w.include_created_event_blob;
            }
            Some(IdentifierFilter::TemplateFilter(t)) => {
                let id = t.template_id.as_ref()
                    .ok_or_else(|| Status::invalid_argument("a template filter names no template"))?;
                let id = CodeRef::new(&id.module, &id.name);
                if t.include_created_event_blob && !out.template_blobs.contains(&id) { out.template_blobs.push(id.clone()); }
                out.templates.push(id);
            }
            // #264 (I11): the builds that implement the interface are found by `resolve_*`,
            // once the caller is authorized, so a caller without rights learns nothing of
            // which interfaces this participant loaded.
            Some(IdentifierFilter::InterfaceFilter(i)) => {
                let id = i.interface_id.as_ref()
                    .ok_or_else(|| Status::invalid_argument("an interface filter names no interface"))?;
                out.interfaces.push(reads::InterfaceFilter { implementers: Default::default(),
                    interface: CodeRef::new(&id.module, &id.name),
                    include_view: i.include_interface_view, include_blob: i.include_created_event_blob });
            }
        }
    }
    Ok(out)
}

/// Finds the builds every interface filter in `f` matches (#264, I11), among those `views`
/// loaded. Called after the caller is authorized. An interface no loaded build declares is
/// refused `NOT_FOUND`; without `views`, any interface filter is refused.
pub fn resolve_event_format(f: &mut EventFormat, views: Option<&ServedViews>) -> Result<(), Status> {
    for filters in f.by_party.values_mut().chain(f.any_party.as_mut()) {
        for i in &mut filters.interfaces {
            let views = views.ok_or_else(|| Status::failed_precondition(
                "this service was built without interface views, so it serves no interface filter"))?;
            i.implementers = views.implementers(&i.interface)?;
        }
    }
    Ok(())
}

/// [`resolve_event_format`] for both halves of an update format.
pub fn resolve_update_format(f: &mut UpdateFormat, views: Option<&ServedViews>) -> Result<(), Status> {
    if let Some(t) = &mut f.transactions { resolve_event_format(&mut t.event_format, views)?; }
    if let Some(e) = &mut f.reassignments { resolve_event_format(e, views)?; }
    Ok(())
}

/// A wire event format. It must name a party or use `filters_for_any_party` (R14). Its
/// interface filters match nothing until [`resolve_event_format`] runs.
pub fn event_format_of(f: Option<&pb::EventFormat>) -> Result<EventFormat, Status> {
    let f = f.ok_or_else(|| Status::invalid_argument("event_format is not set"))?;
    let mut out = EventFormat::default();
    for (party, filters) in &f.filters_by_party {
        if party.is_empty() { return Err(Status::invalid_argument("a filter names an empty party")); }
        out.by_party.insert(PartyId(party.clone()), filters_of(filters)?);
    }
    out.any_party = f.filters_for_any_party.as_ref().map(filters_of).transpose()?;
    if out.is_empty() {
        return Err(Status::invalid_argument("an event format must name a party or use filters_for_any_party"));
    }
    Ok(out)
}

fn shape_of(s: i32) -> Result<Shape, Status> {
    match pb::TransactionShape::try_from(s) {
        Ok(pb::TransactionShape::Unspecified) | Ok(pb::TransactionShape::AcsDelta) => Ok(Shape::AcsDelta),
        Ok(pb::TransactionShape::LedgerEffects) => Ok(Shape::LedgerEffects),
        Err(_) => Err(Status::invalid_argument(format!("unknown transaction shape {s}"))),
    }
}

pub fn transaction_format_of(f: &pb::TransactionFormat) -> Result<TransactionFormat, Status> {
    Ok(TransactionFormat { event_format: event_format_of(f.event_format.as_ref())?,
        shape: shape_of(f.transaction_shape)? })
}

pub fn update_format_of(f: Option<&pb::UpdateFormat>) -> Result<UpdateFormat, Status> {
    let f = f.ok_or_else(|| Status::invalid_argument("update_format is not set"))?;
    let out = UpdateFormat {
        transactions: f.include_transactions.as_ref().map(transaction_format_of).transpose()?,
        reassignments: f.include_reassignments.as_ref().map(|e| event_format_of(Some(e))).transpose()?,
    };
    if out.transactions.is_none() && out.reassignments.is_none() {
        return Err(Status::invalid_argument("an update format must include transactions or reassignments"));
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------
// Model to wire

fn code_ref(c: &CodeRef) -> tx::CodeRef { tx::CodeRef { module: c.module.clone(), name: c.name.clone() } }

fn names(ps: &[PartyId]) -> Vec<String> { ps.iter().map(|p| p.0.clone()).collect() }

fn record(fm: &altcanton_model::fieldmap::FieldMap) -> tx::Value {
    altcanton_proto::codec::value_to_proto(&altcanton_model::Value::Record(fm.0.clone()))
}

/// `e` on the wire, with the interface views its filters asked for, computed for a contract
/// on `domain` (#264, I11). A view never fails the event.
pub async fn created_event(e: &reads::CreatedEvent, domain: &DomainId, views: Option<&ServedViews>) -> pb::CreatedEvent {
    let mut interface_views = Vec::with_capacity(e.interface_views.len());
    if let Some(v) = views {
        for i in &e.interface_views { interface_views.push(v.view(e, domain, i).await); }
    }
    pb::CreatedEvent {
        offset: e.offset,
        node_id: e.node_id,
        contract_id: e.contract_id.0.clone(),
        package: e.package.0.to_vec(),
        template_id: Some(code_ref(&e.template)),
        create_arguments: Some(record(&e.create_arguments)),
        witness_parties: names(&e.witness_parties),
        signatories: names(&e.signatories),
        observers: names(&e.observers),
        created_at: e.created_at,
        // #316 (D2): only when a matching filter asked for it, as in Canton.
        created_event_blob: if e.include_blob {
            altcanton_proto::confirmation::encode_contract_blob(&e.disclosable())
        } else { Vec::new() },
        interface_views,
    }
}

async fn event(e: &reads::Event, domain: &DomainId, views: Option<&ServedViews>) -> pb::Event {
    use pb::event::Event as E;
    pb::Event { event: Some(match e {
        reads::Event::Created(c) => E::Created(created_event(c, domain, views).await),
        reads::Event::Archived(a) => E::Archived(pb::ArchivedEvent {
            offset: a.offset, node_id: a.node_id, contract_id: a.contract_id.0.clone(),
            package: a.package.map(|p| p.0.to_vec()).unwrap_or_default(),
            template_id: a.template.as_ref().map(code_ref), witness_parties: names(&a.witness_parties),
            implemented_interfaces: a.implemented_interfaces.iter().map(code_ref).collect() }),
        reads::Event::Exercised(x) => E::Exercised(pb::ExercisedEvent {
            offset: x.offset, node_id: x.node_id, contract_id: x.contract_id.0.clone(),
            package: x.package.map(|p| p.0.to_vec()).unwrap_or_default(),
            template_id: x.template.as_ref().map(code_ref), choice: x.choice.clone(),
            choice_argument: Some(record(&x.choice_argument)), acting_parties: names(&x.acting_parties),
            consuming: x.consuming, witness_parties: names(&x.witness_parties),
            last_descendant_node_id: x.last_descendant_node_id,
            exercise_result: x.exercise_result.as_ref().map(altcanton_proto::codec::value_to_proto),
            interface_id: x.interface.as_ref().map(code_ref),
            implemented_interfaces: x.implemented_interfaces.iter().map(code_ref).collect() }),
    }) }
}

pub async fn transaction(t: &reads::Transaction, views: Option<&ServedViews>) -> pb::Transaction {
    let mut events = Vec::with_capacity(t.events.len());
    for e in &t.events { events.push(event(e, &t.domain, views).await); }
    pb::Transaction {
        update_id: t.update_id.clone(),
        command_id: t.command_id.clone().unwrap_or_default(),
        effective_at: t.effective_at.unwrap_or_default(),
        events,
        offset: t.offset,
        domain: t.domain.as_str().to_string(),
        record_time: t.record_time.unwrap_or_default(),
        transaction_hash: t.transaction_hash.map(|h| h.to_vec()).unwrap_or_default(),
    }
}

async fn reassignment(r: &reads::Reassignment, views: Option<&ServedViews>) -> pb::Reassignment {
    use pb::reassignment::Event as E;
    let event = match &r.event {
        reads::ReassignmentEvent::Unassigned { contract_id, source, target, counter, reassignment_id,
            package, template, witness_parties } => E::Unassigned(pb::UnassignedEvent {
            reassignment_id: reassignment_id.to_vec(), contract_id: contract_id.0.clone(),
            package: package.map(|p| p.0.to_vec()).unwrap_or_default(),
            template_id: template.as_ref().map(code_ref), source: source.as_str().to_string(),
            target: target.as_str().to_string(), reassignment_counter: *counter,
            witness_parties: names(witness_parties) }),
        reads::ReassignmentEvent::Assigned { source, target, counter, reassignment_id, created_event: c } =>
            E::Assigned(pb::AssignedEvent { reassignment_id: reassignment_id.to_vec(),
                source: source.as_str().to_string(), target: target.as_str().to_string(),
                reassignment_counter: *counter, created_event: Some(created_event(c, target, views).await) }),
    };
    pb::Reassignment { update_id: r.update_id.clone(), offset: r.offset, domain: r.domain.as_str().to_string(),
        record_time: r.record_time.unwrap_or_default(),
        submitter: r.submitter.as_ref().map(|p| p.0.clone()).unwrap_or_default(), event: Some(event) }
}

async fn update(u: &reads::Update, views: Option<&ServedViews>) -> pb::get_updates_response::Update {
    match u {
        reads::Update::Transaction(t) => pb::get_updates_response::Update::Transaction(transaction(t, views).await),
        reads::Update::Reassignment(r) => pb::get_updates_response::Update::Reassignment(reassignment(r, views).await),
    }
}

// ---------------------------------------------------------------------------------------
// The services

/// Both read services over one participant's store. `outcomes` is the apply loop's
/// broadcast: every write that takes an offset is followed by one message on it, so a
/// stream with no end waits on it rather than polling the store (R7).
pub struct LedgerApi {
    store: ParticipantStore,
    outcomes: Receiver<ReportedOutcome>,
    /// Set only behind the `testing` feature: awaited by `GetUpdates` right after each read
    /// of the ledger end, so a test can land an update between that read and the wait (R7).
    after_read: Option<AfterRead>,
    /// Who may read what (#317). Wildcard unless [`LedgerApi::with_guard`] says otherwise.
    guard: Arc<Guard>,
    /// Interface filters and views (#264, I11). Without it, an interface filter is refused.
    views: Option<Arc<ServedViews>>,
}

/// What a test runs between a live stream's read and its wait.
pub type AfterRead = Arc<dyn Fn() -> Pin<Box<dyn std::future::Future<Output = ()> + Send>> + Send + Sync>;

impl LedgerApi {
    pub fn new(store: ParticipantStore, outcomes: Receiver<ReportedOutcome>) -> LedgerApi {
        LedgerApi { store, outcomes, after_read: None, guard: Arc::new(Guard::wildcard()), views: None }
    }

    /// The same service, serving interface filters and views through `views` (#264, I11).
    pub fn with_views(mut self, views: Arc<ServedViews>) -> LedgerApi {
        self.views = Some(views);
        self
    }

    /// The same service, checking every caller through `guard` (#317, D6).
    pub fn with_guard(mut self, guard: Arc<Guard>) -> LedgerApi {
        self.guard = guard;
        self
    }

    /// The `testing` feature's seam into R7's race: `hook` runs after every read of the
    /// ledger end in `GetUpdates`, before the stream reads up to it and waits.
    #[cfg(feature = "testing")]
    pub fn with_after_read(mut self, hook: AfterRead) -> LedgerApi {
        self.after_read = Some(hook);
        self
    }

    fn store(&self) -> ParticipantStore {
        ParticipantStore { inner: self.store.inner.clone(), node: self.store.node.clone() }
    }

    /// Refuses at once a stream that starts below the pruned offset (#254). Each page checks
    /// again in its own transaction, which is the guarantee; this only answers the common
    /// case before a stream opens.
    async fn check_pruned(&self, offset: i64) -> Result<(), Status> {
        let m = altcanton_view::prune::marks(&self.store).await.map_err(store_status)?;
        if offset < m.started { return Err(read_status(reads::ReadError::Pruned { earliest: m.started })); }
        Ok(())
    }

    async fn check_offset(&self, offset: i64, what: &str) -> Result<i64, Status> {
        if offset < 0 { return Err(Status::invalid_argument(format!("{what} is negative"))); }
        let end = self.store.ledger_end().await.map_err(store_status)?;
        if offset > end {
            return Err(Status::out_of_range(format!("{what} {offset} is after the ledger end {end}")));
        }
        Ok(end)
    }
}

type BoxStream<T> = Pin<Box<dyn Stream<Item = Result<T, Status>> + Send>>;

#[tonic::async_trait]
impl pb::state_service_server::StateService for LedgerApi {
    type GetActiveContractsStream = BoxStream<pb::GetActiveContractsResponse>;

    async fn get_active_contracts(&self, request: Request<pb::GetActiveContractsRequest>)
        -> Result<Response<Self::GetActiveContractsStream>, Status>
    {
        let mut format = event_format_of(request.get_ref().event_format.as_ref())?;
        let needs = event_format_needs(&format);
        let caller = self.guard.authorize(request.extensions(), &needs).await?;
        resolve_event_format(&mut format, self.views.as_deref())?;
        let r = request.into_inner();
        if r.include_incomplete_reassignments {
            return Err(Status::unimplemented("contracts in transit are not returned yet (#260, Q4)"));
        }
        self.check_offset(r.active_at_offset, "active_at_offset").await?;
        self.check_pruned(r.active_at_offset).await?;
        let store = self.store();
        let views = self.views.clone();
        let at = r.active_at_offset;
        let (tx, rx) = tokio::sync::mpsc::channel(PAGE);
        let watch_tx = tx.clone();
        let producer = tokio::spawn(async move {
            let mut after = None;
            loop {
                let page = reads::active_contracts(&store, at, &format, after.as_ref(), PAGE).await;
                let (entries, next) = match page {
                    Ok(p) => p,
                    Err(e) => { let _ = tx.send(Err(read_status(e))).await; return; }
                };
                for c in entries {
                    let entry = pb::GetActiveContractsResponse { contract_entry: Some(
                        pb::get_active_contracts_response::ContractEntry::ActiveContract(pb::ActiveContract {
                            created_event: Some(created_event(&c.created_event, &c.domain, views.as_deref()).await),
                            domain: c.domain.as_str().to_string(),
                            reassignment_counter: c.reassignment_counter })) };
                    if tx.send(Ok(entry)).await.is_err() { return; }
                }
                match next { Some(n) => after = Some(n), None => return }
            }
        });
        crate::auth::watch(self.guard.clone(), caller, needs, producer, watch_tx);
        Ok(Response::new(Box::pin(tokio_stream::wrappers::ReceiverStream::new(rx))))
    }

    async fn get_ledger_end(&self, request: Request<pb::GetLedgerEndRequest>)
        -> Result<Response<pb::GetLedgerEndResponse>, Status>
    {
        self.guard.authorize(request.extensions(), &[Need::Authenticated]).await?;
        let (offset, times) = reads::ledger_end(&self.store).await.map_err(store_status)?;
        Ok(Response::new(pb::GetLedgerEndResponse { offset, domain_times: times.into_iter()
            .map(|(d, t)| pb::DomainTime { domain: d.as_str().to_string(), record_time: t }).collect() }))
    }

    async fn get_latest_pruned_offsets(&self, _: Request<pb::GetLatestPrunedOffsetsRequest>)
        -> Result<Response<pb::GetLatestPrunedOffsetsResponse>, Status>
    {
        let m = altcanton_view::prune::marks(&self.store).await.map_err(store_status)?;
        Ok(Response::new(pb::GetLatestPrunedOffsetsResponse { participant_pruned_up_to_inclusive: m.started,
            all_divulged_contracts_pruned_up_to_inclusive: m.started }))
    }
}

#[tonic::async_trait]
impl pb::update_service_server::UpdateService for LedgerApi {
    type GetUpdatesStream = BoxStream<pb::GetUpdatesResponse>;

    async fn get_updates(&self, request: Request<pb::GetUpdatesRequest>)
        -> Result<Response<Self::GetUpdatesStream>, Status>
    {
        let mut format = update_format_of(request.get_ref().update_format.as_ref())?;
        let needs = update_format_needs(&format);
        let caller = self.guard.authorize(request.extensions(), &needs).await?;
        resolve_update_format(&mut format, self.views.as_deref())?;
        let r = request.into_inner();
        // The race rule (R7): the receiver is taken before the first read, so a write
        // that lands between a read and the wait is seen as a message.
        let mut wake = self.outcomes.resubscribe();
        self.check_offset(r.begin_exclusive, "begin_exclusive").await?;
        self.check_pruned(r.begin_exclusive).await?;
        if let Some(end) = r.end_inclusive {
            self.check_offset(end, "end_inclusive").await?;
            if end < r.begin_exclusive {
                return Err(Status::invalid_argument("end_inclusive is before begin_exclusive"));
            }
        }
        let store = self.store();
        let views = self.views.clone();
        let (tx, rx) = tokio::sync::mpsc::channel(PAGE);
        let end_inclusive = r.end_inclusive;
        let after_read = self.after_read.clone();
        let watch_tx = tx.clone();
        let producer = tokio::spawn(async move {
            let mut cursor = r.begin_exclusive;
            loop {
                let end = match store.ledger_end().await {
                    Ok(e) => end_inclusive.map_or(e, |x| x.min(e)),
                    Err(e) => { let _ = tx.send(Err(store_status(e))).await; return; }
                };
                // The race's gap opens here: a write after this read of the end is seen
                // only through the receiver taken before it.
                if let Some(hook) = &after_read { hook().await; }
                // Bounded by the end it observed: one worker commits offsets in order, so
                // nothing at or below it is still missing (R2).
                while cursor < end {
                    match reads::updates(&store, cursor, end, PAGE, &format).await {
                        Ok((found, next)) => {
                            for u in &found {
                                let m = pb::GetUpdatesResponse { update: Some(update(u, views.as_deref()).await) };
                                if tx.send(Ok(m)).await.is_err() { return; }
                            }
                            cursor = next;
                        }
                        Err(e) => { let _ = tx.send(Err(read_status(e))).await; return; }
                    }
                }
                if end_inclusive.is_some_and(|x| cursor >= x) { return; }
                use tokio::sync::broadcast::error::RecvError;
                tokio::select! {
                    m = wake.recv() => match m {
                        // A lag only means several writes landed: the next read covers them.
                        Ok(_) | Err(RecvError::Lagged(_)) => {}
                        Err(RecvError::Closed) => {
                            let _ = tx.send(Err(Status::aborted("the apply loop stopped"))).await;
                            return;
                        }
                    },
                    _ = tx.closed() => return,
                }
            }
        });
        crate::auth::watch(self.guard.clone(), caller, needs, producer, watch_tx);
        Ok(Response::new(Box::pin(tokio_stream::wrappers::ReceiverStream::new(rx))))
    }

    async fn get_update_by_offset(&self, request: Request<pb::GetUpdateByOffsetRequest>)
        -> Result<Response<pb::GetUpdateResponse>, Status>
    {
        let mut format = update_format_of(request.get_ref().update_format.as_ref())?;
        self.guard.authorize(request.extensions(), &update_format_needs(&format)).await?;
        resolve_update_format(&mut format, self.views.as_deref())?;
        let r = request.into_inner();
        let found = reads::update_at(&self.store, r.offset, &format).await.map_err(read_status)?;
        let u = found.ok_or_else(|| Status::not_found(format!("no visible update at offset {}", r.offset)))?;
        Ok(Response::new(one(&u, self.views.as_deref()).await))
    }

    async fn get_update_by_id(&self, request: Request<pb::GetUpdateByIdRequest>)
        -> Result<Response<pb::GetUpdateResponse>, Status>
    {
        let mut format = update_format_of(request.get_ref().update_format.as_ref())?;
        self.guard.authorize(request.extensions(), &update_format_needs(&format)).await?;
        resolve_update_format(&mut format, self.views.as_deref())?;
        let r = request.into_inner();
        let found = reads::update_by_id(&self.store, &r.update_id, &format).await.map_err(read_status)?;
        let u = found.ok_or_else(|| Status::not_found(format!("no visible update {}", r.update_id)))?;
        Ok(Response::new(one(&u, self.views.as_deref()).await))
    }
}

async fn one(u: &reads::Update, views: Option<&ServedViews>) -> pb::GetUpdateResponse {
    use pb::get_update_response::Update as U;
    pb::GetUpdateResponse { update: Some(match u {
        reads::Update::Transaction(t) => U::Transaction(transaction(t, views).await),
        reads::Update::Reassignment(r) => U::Reassignment(reassignment(r, views).await),
    }) }
}

/// The format a submission waits for its transaction under (R10). Without one, Canton's
/// default: `ACS_DELTA`, wildcard for every `act_as`. Parsed before anything is submitted,
/// so a malformed format never answers an error for a command that committed.
pub fn submission_format(format: Option<&pb::TransactionFormat>, act_as: &[String])
    -> Result<TransactionFormat, Status>
{
    match format {
        Some(f) => transaction_format_of(f),
        None => Ok(TransactionFormat { event_format: EventFormat::wildcard_for(act_as.iter().cloned().map(PartyId)),
            shape: Shape::AcsDelta }),
    }
}

/// The transaction a submission applied here, read back by its offset under `format`
/// (R10). Without a format, Canton's default: `ACS_DELTA`, wildcard for every `act_as`.
pub async fn applied_transaction(store: &ParticipantStore, offset: i64, format: &TransactionFormat,
    views: Option<&ServedViews>) -> Result<Option<pb::Transaction>, Status>
{
    let t = reads::transaction_by(store, reads::TransactionKey::Offset(offset), format).await
        .map_err(read_status)?;
    Ok(match t { Some(t) => Some(transaction(&t, views).await), None => None })
}

/// `<domain>:<sequence>`'s parts, for a caller that has an update id.
pub fn parse_update_id(id: &str) -> Option<(DomainId, i64)> {
    let (d, q) = id.rsplit_once(':')?;
    Some((DomainId::new(d).ok()?, q.parse().ok()?))
}
