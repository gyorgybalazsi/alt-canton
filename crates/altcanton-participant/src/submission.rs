//! The 3c submission service: one tonic server on `--listen`, serving `Submission`.
//!
//! **A request writes events on its own path, and never waits on the reader.**
//! The binary's subscriber (`crate::logging`) queues each line for a background
//! thread and drops it when the queue is full (issue #62), so a stalled reader
//! costs events, not requests. Issue #63 carries the volume a client can drive
//! through it.
//!
//! *The service* is that server. *A request* is one in-flight `SubmitCommands`
//! exchange inside it — tonic's own noun. A request is not a process and not a
//! thread: tonic serves it inside a tokio task, and the runtime may move that task
//! between worker threads at any await. The interpreter's lifetime turns on that.

use crate::run::ReportedOutcome;
use crate::topology::{Topologies, LATEST};
use altcanton_model::DomainId;
use altcanton_validation::Hash;
use altcanton_view::ApplyOutcome;
use tokio::sync::broadcast::Receiver;
use tonic::Status;

/// Wait for the verdict on one request, by domain and root hash.
///
/// **Not by sequence.** A verdict is a later sequenced message than the request
/// it settles, so a wait keyed on the request's sequence would never resolve.
/// §6.6 makes the root hash the transaction's identity, and the submitter
/// computed it itself.
///
/// **And by domain, because a root hash names none.** The same request is valid
/// on every domain, so a copy replayed on another domain settles under the same
/// root, and that answer is not this request's.
///
/// A free function rather than code inside the service, so both failure paths have
/// tests: code inlined into a request method cannot be driven past a channel's
/// capacity from a test.
pub async fn wait_for_outcome(
    rx: &mut Receiver<ReportedOutcome>,
    domain: &DomainId,
    root: Hash,
) -> Result<(u64, ApplyOutcome, Option<i64>), Status> {
    use tokio::sync::broadcast::error::RecvError;
    loop {
        match rx.recv().await {
            Ok((d, h, seq, outcome, offset)) if h == root && d == *domain => return Ok((seq, outcome, offset)),
            Ok(_) => continue,
            // The apply loop stopped, so nothing will ever report this sequence.
            Err(RecvError::Closed) => {
                return Err(Status::aborted(
                    "the apply loop stopped before it reported this submission",
                ))
            }
            // Outcomes were dropped and this sequence may be among them. Reading on
            // would answer with a later message's verdict.
            Err(RecvError::Lagged(n)) => {
                return Err(Status::internal(format!(
                    "the outcome stream lagged past {n} messages; this submission's verdict may be among them"
                )))
            }
        }
    }
}

use altcanton_execution::interp::{Command, ExErr, Interpreter, Through};
use altcanton_execution::reader::{ContractReader, Layered};
use altcanton_execution::store_reader::StoreReader;
use crate::disclosure::{DisclosedReader, Disclosures};
use altcanton_model::{CodeRef, ContractId, PartyId, Seed};
use std::collections::{BTreeMap, BTreeSet};
use altcanton_proto::participant::{
    submission_server::Submission, Arguments, AssignRequest, Command as ProtoCommand, HalfOutcome, Outcome,
    ExecuteRequest, PrepareReassignResponse, PrepareResponse, ReassignRequest, ReassignResponse, SubmitCommandsRequest,
    SubmitCommandsResponse,
};
use altcanton_proto::confirmation::{encode_informee_tree_bytes, encode_reassignment_envelope_bytes};
use altcanton_proto::Envelope;
use altcanton_validation::reassignment::{stakeholder_informees, ReassignmentEnvelope,
    ReassignmentKind, ReassignmentView};
use altcanton_validation::{ContractStatus, ReasonCode};
use altcanton_chain::{OrderError, OrderItem, Orderer};
use altcanton_proto::{codec, transaction as tx};
use altcanton_store::SurrealStore;
use std::sync::Arc;
use altcanton_validation::topology::SigningKey;
use tonic::{Request, Response};
use tracing::Instrument;
use altcanton_auth::rights::{Caller, Need};

/// Six faults, five statuses. Collapsing them tells a client its request was wrong
/// when the participant is misconfigured, or when a contract trapped.
pub fn status_of(e: ExErr) -> Status {
    match e {
        ExErr::Reject(m) => Status::invalid_argument(m),
        ExErr::NotFound(m) => Status::not_found(m),
        ExErr::MissingModule(m) => {
            Status::failed_precondition(format!("this participant has no component for package {m}"))
        }
        ExErr::Trap(e) => Status::internal(format!("{e:#}")),
        ExErr::Store(m) => Status::unavailable(format!("the contract store failed: {m}")),
        // Canton's `UpgradeValidationFailed` is `InvalidGivenCurrentSystemStateOther`, which
        // its error codes map to FAILED_PRECONDITION: the command may succeed under other builds.
        ExErr::Upgrade(m) => Status::failed_precondition(format!("upgrade validation failed: {m}")),
    }
}

fn code_ref_of(c: Option<tx::CodeRef>, field: &str) -> Result<CodeRef, Status> {
    let c = c.ok_or_else(|| Status::invalid_argument(format!("{field} is not set")))?;
    Ok(CodeRef::new(&c.module, &c.name))
}

fn args_of(a: Option<Arguments>) -> Result<altcanton_model::fieldmap::FieldMap, Status> {
    // An absent `Arguments` is a payload with no fields, which is what a fieldless
    // choice sends. `proto_to_args` rejects an empty or repeated field name here,
    // before `check_field_map` applies the remaining rules inside `run_commands`.
    let entries = a.map(|a| a.fields).unwrap_or_default();
    codec::proto_to_args(&entries)
        .map_err(|e| Status::invalid_argument(format!("bad arguments: {e:?}")))
}

fn command_of(c: ProtoCommand) -> Result<Command, Status> {
    use altcanton_proto::participant::command::Kind;
    match c.kind.ok_or_else(|| Status::invalid_argument("a command has no kind set"))? {
        Kind::Create(x) => Ok(Command::Create {
            code_ref: code_ref_of(x.code_ref, "CreateCommand.code_ref")?,
            args: args_of(x.arguments)?,
        }),
        // #264 (I11): an interface command knows no template, so a template claim beside it
        // could only be a mistake; refused rather than ignored.
        Kind::Exercise(x) if x.code_ref.is_some() && x.interface.is_some() => Err(Status::invalid_argument(
            "an exercise command names a template in code_ref and an interface in interface; name one")),
        Kind::Exercise(x) => Ok(Command::Exercise {
            target: x.target,
            // A claim of `None` asserts nothing, and the target's own code ref
            // stands. A claim that is set gets compared against it.
            code_ref: x.code_ref.map(|c| CodeRef::new(&c.module, &c.name)),
            choice: x.choice,
            arg: args_of(x.argument)?,
            // #264 (I11): a client names the interface only; this participant resolves its
            // build through its own vettings, as it resolves a create's.
            interface: x.interface.map(|i| Through::interface(CodeRef::new(&i.module, &i.name))),
        }),
        // No actors: a fetch's actors are the submitters who are stakeholders of the
        // target, which the interpreter derives (design A2).
        Kind::Fetch(x) => Ok(Command::Fetch { target: x.target,
            interface: x.interface.map(|i| Through::interface(CodeRef::new(&i.module, &i.name))) }),
    }
}

/// The change a request makes: its user, its command id and the parties it acts as
/// (Canton's `ChangeId`). The handler has already set `user_id` to the caller's user
/// (issue #317, D7). An empty command id is refused, as Canton refuses one.
pub fn change_of(req: &SubmitCommandsRequest) -> Result<crate::dedup::ChangeId, Status> {
    if req.command_id.is_empty() {
        return Err(Status::invalid_argument("command_id is empty: name the change this request makes"));
    }
    Ok(crate::dedup::ChangeId::new(&req.user_id, &req.command_id, &req.act_as))
}

/// Everything checkable before the interpreter runs. `hosted` is every party
/// the topology ledger places on this node, on any domain (T7).
pub fn validate_request(
    req: SubmitCommandsRequest,
    hosted: &[&str],
) -> Result<(Vec<PartyId>, Seed, Vec<Command>), Status> {
    if req.act_as.is_empty() {
        return Err(Status::invalid_argument("act_as is empty: name at least one party"));
    }
    for p in &req.act_as {
        // A participant that acted for a party it does not host would build a
        // transaction it cannot then witness.
        if !hosted.iter().any(|h| h == p) {
            return Err(Status::invalid_argument(format!(
                "this participant does not host party {p}"
            )));
        }
    }
    let seed: [u8; 32] = req.seed.as_slice().try_into().map_err(|_| {
        Status::invalid_argument(format!("seed must be 32 bytes, got {}", req.seed.len()))
    })?;
    if req.commands.is_empty() {
        return Err(Status::invalid_argument("commands is empty: send at least one"));
    }
    let commands =
        req.commands.into_iter().map(command_of).collect::<Result<Vec<_>, Status>>()?;
    Ok((req.act_as.into_iter().map(PartyId).collect(), Seed(seed), commands))
}

/// Records a definite answer for a deduplicated change: an accepted request
/// keeps it refused for the window, and a rejected one frees it for a retry.
/// An accepted request's transaction is applied at its verdict's sequence.
/// A skipped request may have committed elsewhere (the network approved it, and
/// this node was addressed no verdict), so it keeps the change refused.
async fn settle(pending: crate::dedup::Pending<'_>, response: &SubmitCommandsResponse) {
    match ending_of(response.outcome) {
        Ending::Accepted => pending.accepted(response.verdict_sequence).await,
        Ending::Rejected => pending.rejected().await,
        Ending::Unknown => pending.unknown(response.sequence).await,
    }
}

/// What an answered request leaves its change as.
#[derive(Debug, PartialEq, Eq)]
enum Ending { Accepted, Rejected, Unknown }

fn ending_of(outcome: i32) -> Ending {
    match Outcome::try_from(outcome) {
        Ok(Outcome::Applied | Outcome::PartiallyApplied) => Ending::Accepted,
        Ok(Outcome::Rejected) => Ending::Rejected,
        _ => Ending::Unknown,
    }
}

fn prepare_response(p: &Prepared) -> PrepareResponse {
    PrepareResponse {
        root_hash: p.root_hash.0.to_vec(),
        domain: p.domain.as_str().to_string(),
        submitters: p.submitters.iter().map(|s| s.0.clone()).collect(),
        views: p.views.iter().map(altcanton_proto::confirmation::encode_full_view).collect(),
        ledger_time: Some(p.ledger_time),
    }
}

/// §7.3. The response names which verdict settled this request and where that
/// verdict landed in the order, beside the sequence the request itself was
/// given. A client can pair either.
fn response_of(domain: &DomainId, sequence: u64, root_hash: Hash, verdict_sequence: u64,
    outcome: ApplyOutcome) -> SubmitCommandsResponse
{
    let (o, reason) = match outcome {
        ApplyOutcome::Applied => (Outcome::Applied, String::new()),
        ApplyOutcome::PartiallyApplied { .. } => (Outcome::PartiallyApplied, String::new()),
        ApplyOutcome::Skipped => (Outcome::Skipped, String::new()),
        ApplyOutcome::Rejected(r) => (Outcome::Rejected, r.to_string()),
    };
    SubmitCommandsResponse {
        sequence,
        outcome: o as i32,
        reason,
        root_hash: root_hash.0.to_vec(),
        verdict_sequence,
        domain: domain.as_str().to_string(),
        // Filled by `with_update` from the offset the apply loop reports (#260, R10).
        update_id: String::new(),
        ledger_offset: 0,
    }
}

/// One domain this node submits on: the orderer its requests go through and
/// the mediator its informee trees are addressed to (piece 2a). **The map a
/// request is addressed by is the domain's topology** (piece 3), which the
/// service reads from its [`Topologies`] at this node's applied head.
///
/// **`signer` is this node's member key on the domain** (piece 5-2, K2), and it
/// signs every request this node orders there.
#[derive(Clone)]
pub struct SubmitRoute<O> {
    pub orderer: O,
    pub mediator: String,
    pub signer: Arc<SigningKey>,
}

/// The routes of a node that submits on one domain.
pub fn one_route<O>(domain: DomainId, mediator: String, orderer: O, signer: Arc<SigningKey>)
    -> BTreeMap<DomainId, SubmitRoute<O>>
{
    BTreeMap::from([(domain, SubmitRoute { orderer, mediator, signer })])
}

/// A client's named domain, read before anything runs. A name this node does
/// not order on is the client's error, so it costs no interpretation.
pub fn named_domain<O>(named: Option<String>, routes: &BTreeMap<DomainId, SubmitRoute<O>>)
    -> Result<Option<DomainId>, Status>
{
    let Some(raw) = named else { return Ok(None) };
    let domain = DomainId::new(&raw)
        .map_err(|e| Status::invalid_argument(format!("domain: {e}")))?;
    if !routes.contains_key(&domain) {
        return Err(Status::invalid_argument(format!(
            "this participant does not order on domain {domain}")));
    }
    Ok(Some(domain))
}

/// Every input's domain, as this node's store records it. **A held input with
/// no recorded domain fails closed**, as the recipients' domain check does.
/// Which domain the request orders on is the router's answer (`crate::router`),
/// which replaced piece 2a's rule that refused inputs on two domains.
pub fn held_domains(inputs: BTreeMap<ContractId, Option<DomainId>>)
    -> Result<BTreeMap<ContractId, DomainId>, Status>
{
    inputs.into_iter().map(|(id, d)| match d {
        Some(d) => Ok((id, d)),
        None => Err(Status::failed_precondition(format!(
            "this participant's store records no domain for contract {}", id.0))),
    }).collect()
}

/// The routed domain's topology says what this node hosts there, at its
/// applied head. A submitter it places elsewhere, or nowhere, would be refused
/// by that domain's mediator after ordering, so it is the client's error here.
pub fn hosted_on(id: &str, domain: &DomainId, topologies: &Topologies, act_as: &[PartyId])
    -> Result<(), Status>
{
    for p in act_as {
        if !topologies.may_submit(domain, p, id, LATEST) {
            return Err(Status::invalid_argument(format!(
                "this participant does not host party {} on domain {domain} with permission to submit",
                p.0)));
        }
    }
    Ok(())
}

/// Whether every recipient on a domain whose topology is `topology` will run
/// the code `views` name (code identity C5), as of this node's applied head.
fn runs_everywhere(views: &[altcanton_validation::View], topology: &altcanton_model::Topology)
    -> Result<(), String>
{
    for top in views {
        for v in crate::confirm::views_in_order(top) {
            let sub = v.subtree()
                .map_err(|e| format!("a view this node decomposed does not reassemble: {e:?}"))?;
            altcanton_validation::check_view_vetting(v, &sub, topology, LATEST)
                .map_err(|r| format!("not every recipient will run this code: {}", r.detail))?;
        }
    }
    Ok(())
}

/// Issue #405: whether `versions`, this node's vettings on one domain, state the version every
/// package the `views` use really is, as the interpreter checks the packages it runs (U1).
/// **Deliberately a little stricter**: it also takes inputs a view only fetches, which the
/// interpreter never checks, so a domain misstating one of those is dropped too. A package this node has not vetted there is not checked here, as there; the vetting
/// check ([`runs_everywhere`]) covers that. Without it the router would rank a domain whose
/// vetting misstates a version and could send the request there from another domain's pass.
fn versions_stated(views: &[altcanton_validation::View], registry: &Arc<altcanton_execution::host::ComponentRegistry>,
    versions: &BTreeMap<altcanton_model::PackageId, altcanton_model::schema::Version>) -> Result<(), String>
{
    let mut packages: BTreeSet<altcanton_model::PackageId> = BTreeSet::new();
    for top in views {
        for v in crate::confirm::views_in_order(top) {
            let sub = v.subtree()
                .map_err(|e| format!("a view this node decomposed does not reassemble: {e:?}"))?;
            let tx = altcanton_model::transaction::Transaction { seed: Seed::ZERO, submitters: vec![], roots: vec![sub] };
            for (_, a) in tx.preorder() {
                match a {
                    altcanton_model::transaction::Action::Create(c) => { packages.insert(c.package); }
                    altcanton_model::transaction::Action::Exercise(e) => { packages.extend(e.interface.as_ref().map(|i| i.package)); }
                    altcanton_model::transaction::Action::Fetch(f) => { packages.extend(f.interface.as_ref().map(|i| i.package)); }
                }
            }
            packages.extend(v.inputs_deep().iter().map(|c| c.package));
        }
    }
    for package in packages {
        let Some(vetted) = versions.get(&package) else { continue };
        if registry.component(&package).is_none() { continue; }
        let served = altcanton_execution::interp::identity_of(registry, package)
            .map_err(|e| format!("package {package} has no readable identity: {e}"))?;
        if *vetted != served.version {
            return Err(format!("package {package} is version {}, and this node's vetting there says {vetted}",
                served.version));
        }
    }
    Ok(())
}

pub struct SubmissionService<O> {
    id: String,
    /// Every domain's topology, which the apply loop folds and this reads.
    topologies: Topologies,
    /// One route per domain this node orders on. A client's answer is the
    /// verdict the routed domain's mediator reached, and no other domain's.
    routes: BTreeMap<DomainId, SubmitRoute<O>>,
    store: SurrealStore,
    /// The participant's shared registry (issue #315, R10). A request takes the one in place when
    /// it starts and runs every pass on it (`prepare`).
    components: altcanton_execution::host::Packages,
    /// A receiver, not a sender, so that the apply loop holds the last sender. A
    /// broadcast channel closes only when every sender drops, so a sender kept
    /// here would keep the channel open for as long as the service lives, and
    /// `wait_for_outcome`'s `Aborted` branch could never fire.
    outcomes: Receiver<ReportedOutcome>,
    /// `Prepare`'s requests, by domain and root hash, until `Execute` orders
    /// them (piece 5-3, K5).
    prepared: std::sync::Mutex<BTreeMap<(DomainId, Hash), Prepared>>,
    /// `PrepareReassign`'s unassignments, by source and root hash, until
    /// `ExecuteReassign` orders them (K13), each with the user that prepared it
    /// (#317, D7). `PREPARED_CAPACITY` bounds each map.
    prepared_reassign: std::sync::Mutex<BTreeMap<(DomainId, Hash), (ReassignmentEnvelope, String)>>,
    /// Command deduplication over `SubmitCommands` and `Execute`.
    dedup: crate::dedup::Dedup,
    /// Each domain's routing priority (G2): higher wins, and it ranks before
    /// the number of reassignments. Every route is here, at 0 by default.
    priorities: BTreeMap<DomainId, i32>,
    /// Who may submit what (#317, D6). Wildcard unless [`Self::with_guard`] says otherwise.
    guard: Arc<crate::auth::Guard>,
    /// Interface filters and views in a transaction format (#264, I11).
    views: Option<Arc<crate::interface_views::ServedViews>>,
}

impl<O> SubmissionService<O> {
    /// `routes` must name at least one domain. `topologies` is the handle the
    /// apply loop folds into.
    pub fn new(
        id: String,
        routes: BTreeMap<DomainId, SubmitRoute<O>>,
        store: SurrealStore,
        components: impl Into<altcanton_execution::host::Packages>,
        outcomes: Receiver<ReportedOutcome>,
        topologies: Topologies,
    ) -> Self {
        let components = components.into();
        assert!(!routes.is_empty(), "a submission service needs at least one route");
        let dedup = crate::dedup::Dedup::new(crate::dedup::DEFAULT_WINDOW, store.clone());
        let priorities = routes.keys().map(|d| (d.clone(), 0)).collect();
        Self { id, topologies, routes, store, components, outcomes, prepared: Default::default(),
            prepared_reassign: Default::default(), dedup, priorities,
            guard: Arc::new(crate::auth::Guard::wildcard()), views: None }
    }

    /// The same service, serving interface filters and views in the transaction a submission
    /// waits for (#264, I11).
    pub fn with_views(mut self, views: Arc<crate::interface_views::ServedViews>) -> Self {
        self.views = Some(views);
        self
    }

    /// The same service, checking every caller through `guard` (#317, D6).
    pub fn with_guard(mut self, guard: Arc<crate::auth::Guard>) -> Self {
        self.guard = guard;
        self
    }

    /// The same service, ranking each named domain at its priority (G2,
    /// `--priority`). A domain it does not name stays at 0, and a name this
    /// node does not order on is ignored.
    pub fn with_priorities(mut self, priorities: &BTreeMap<DomainId, i32>) -> Self {
        for (d, p) in priorities {
            if let Some(slot) = self.priorities.get_mut(d) { *slot = *p; }
        }
        self
    }

    /// This node's id.
    pub fn id(&self) -> &str { &self.id }

    /// Every domain's topology, as the apply loop folds it.
    pub fn topologies(&self) -> &Topologies { &self.topologies }

    /// This node's store.
    pub fn store(&self) -> &SurrealStore { &self.store }

    /// This node's store, as the view layer reads it.
    pub fn participant_store(&self) -> altcanton_view::ParticipantStore {
        altcanton_view::ParticipantStore { inner: self.store.clone(), node: self.id.clone() }
    }

    /// The same service, remembering an accepted change for `window` rather
    /// than [`crate::dedup::DEFAULT_WINDOW`].
    pub fn with_dedup_window(mut self, window: std::time::Duration) -> Self {
        self.dedup = crate::dedup::Dedup::new(window, self.store.clone());
        self
    }
}

/// One half's result, before it becomes a `HalfOutcome` on the wire. The
/// outcome stays an `ApplyOutcome` so the retry below can read its code.
pub(crate) struct Half {
    pub(crate) sequence: u64,
    pub(crate) root_hash: Hash,
    pub(crate) verdict_sequence: u64,
    pub(crate) outcome: ApplyOutcome,
    /// The participant offset the half took here, when this node applied it (#260).
    pub(crate) ledger_offset: Option<i64>,
}

impl Half {
    fn to_wire(&self, domain: &DomainId) -> HalfOutcome {
        let r = with_update(response_of(domain, self.sequence, self.root_hash, self.verdict_sequence,
            self.outcome.clone()), self.ledger_offset);
        HalfOutcome { sequence: r.sequence, outcome: r.outcome, reason: r.reason,
            root_hash: r.root_hash, verdict_sequence: r.verdict_sequence, domain: r.domain,
            update_id: r.update_id, ledger_offset: r.ledger_offset }
    }
}

/// The response, naming the update the request became here and its participant offset
/// (#260, R10), when the apply loop reports that this node wrote one. The update id is
/// `<domain>:<verdict sequence>` (R8).
fn with_update(mut r: SubmitCommandsResponse, ledger_offset: Option<i64>) -> SubmitCommandsResponse {
    if let Some(o) = ledger_offset {
        r.update_id = format!("{}:{}", r.domain, r.verdict_sequence);
        r.ledger_offset = o;
    }
    r
}

/// Why a half has no outcome. Issue #245's automatic assignment retries an order
/// refused as a conflict and a failed wait, and nothing else, so the three stay
/// apart until a client's `Status` is made of them.
#[derive(Debug)]
pub enum HalfError {
    /// Refused before anything was ordered.
    Refused(Status),
    /// The orderer refused or failed the order.
    Order(OrderError),
    /// Ordered, and this node's outcome never arrived.
    Wait(Status),
}

impl From<HalfError> for Status {
    fn from(e: HalfError) -> Status {
        match e {
            HalfError::Refused(s) | HalfError::Wait(s) => s,
            HalfError::Order(e) => order_status(e),
        }
    }
}

/// Where a contract stands for `Assign` (issue #245).
#[derive(Debug)]
pub enum Transit {
    /// In transit under this unassignment, carrying this contract.
    InTransit(altcanton_view::Unassignment, Box<altcanton_validation::InputContract>),
    /// Active on the target of the unassignment that put it at its counter.
    Arrived(altcanton_view::Unassignment),
}

/// Who receives one reassignment half ordered on `domain`: **every host of
/// every stakeholder there, observers included** (piece 6), the set the
/// mediator's own recipient map computes from the same informees.
pub fn half_recipients(informees: &[altcanton_validation::Informee], topologies: &Topologies,
    domain: &DomainId) -> Result<BTreeSet<String>, Status>
{
    let mut hosts = BTreeSet::new();
    for i in informees {
        let of = topologies.hosts_of(domain, &i.party, LATEST)
            .ok_or_else(|| Status::failed_precondition(format!(
                "domain {domain}'s topology places no participant for stakeholder {}", i.party.0)))?;
        hosts.extend(of.into_keys());
    }
    Ok(hosts)
}

/// How many assignments `Reassign` sends before it reports the last one's
/// rejection. Piece 2c's design, §8.
pub const ASSIGN_ATTEMPTS: u32 = 3;

impl<O> SubmissionService<O>
where
    O: Orderer + Send + Sync + 'static,
{
    /// Order one reassignment half on `domain` and wait for this node's own
    /// outcome. The tree goes to the mediator and one envelope to every host of
    /// a stakeholder on that domain, which is the set the mediator's own
    /// recipient map computes from the same informees.
    async fn order_half(&self, env: &ReassignmentEnvelope, domain: &DomainId)
        -> Result<Half, HalfError>
    {
        let route = &self.routes[domain];
        let hosts = half_recipients(&env.view.informees, &self.topologies, domain)
            .map_err(HalfError::Refused)?;
        let mut tree = altcanton_validation::reassignment::informee_tree(env);
        let root_hash = tree.root_hash;
        // Piece 5-2: the mediator verifies the tree's signature before anything
        // else. Piece 5-3, K13: every recipient verifies the envelope's.
        let request_signature = altcanton_validation::signature::sign(&route.signer,
            &altcanton_validation::signature::request_hash(domain, &root_hash));
        tree.request_signature = request_signature.clone();
        let env = &ReassignmentEnvelope { request_signature, ..env.clone() };
        let envelopes = vec![
            Envelope::to(vec![route.mediator.clone()], encode_informee_tree_bytes(&tree)),
            Envelope::to(hosts.into_iter().collect(), encode_reassignment_envelope_bytes(env)),
        ];
        let mut rx = self.outcomes.resubscribe();
        // Piece 4, N13: the half's one nullifier, on the domain it orders on.
        let item = OrderItem { sender: self.id.clone(), envelopes,
            nullifiers: vec![altcanton_validation::reassignment_nullifier(&env.view)], release: None, max_record_time: None };
        let sequence = route.orderer.order(item).await.map_err(HalfError::Order)?;
        tracing::info!(node = %self.id, %domain, seq = sequence, root_hash = %root_hash,
            kind = if env.view.is_unassign() { "unassign" } else { "assign" },
            contract = %env.view.contract.contract_id.0, "submitted a reassignment");
        let (verdict_sequence, outcome, ledger_offset) = wait_for_outcome(&mut rx, domain, root_hash).await
            .map_err(HalfError::Wait)?;
        Ok(Half { sequence, root_hash, verdict_sequence, outcome, ledger_offset })
    }

    /// Piece 2c's `Reassign`: unassign, wait, assign, wait. Canton's router does
    /// the same, and like it this has no rollback: an assignment that never
    /// succeeds leaves the contract in transit, and `Reassign` refuses it from
    /// then on. **Two things finish it** (issue #245): the automatic assignment
    /// (`crate::auto_assign`), on every participant that hosts a stakeholder on
    /// the target, after its delay, and `Assign`, at once.
    async fn reassign_inner(&self, req: ReassignRequest) -> Result<ReassignResponse, Status> {
        let env = self.unassignment(req).await?;
        // Piece 5-3 (K13): an external submitter signs its unassignment, and
        // its key never reaches this node.
        if self.topologies.snapshot(&env.view.source).party_keys(&env.submitter, LATEST).is_some() {
            return Err(Status::failed_precondition(format!(
                "party {} is external on domain {}: reassign through PrepareReassign and \
                 ExecuteReassign, where its own key signs", env.submitter.0, env.view.source)));
        }
        self.run_reassignment(env).await
    }

    /// `Reassign`'s first half, built and not ordered: the unassignment, unsigned.
    async fn unassignment(&self, req: ReassignRequest) -> Result<ReassignmentEnvelope, Status> {
        let submitter = PartyId(req.submitter);
        let seed: [u8; 32] = req.seed.as_slice().try_into().map_err(|_| {
            Status::invalid_argument(format!("seed must be 32 bytes, got {}", req.seed.len()))
        })?;
        let target = named_domain(Some(req.target), &self.routes)?.expect("a name was given");
        let cid = ContractId(req.contract_id);
        let pstore = altcanton_view::ParticipantStore { inner: self.store.clone(), node: self.id.clone() };
        let internal = |e: altcanton_validation::StoreError| Status::internal(e.to_string());
        let state = altcanton_view::reassignment_state(&pstore, &cid).await.map_err(internal)?;
        match &state.status {
            ContractStatus::Active => {}
            ContractStatus::Unknown => return Err(Status::not_found(format!(
                "this participant's store holds no contract {}", cid.0))),
            ContractStatus::Archived => return Err(Status::failed_precondition(format!(
                "contract {} is archived", cid.0))),
            ContractStatus::ReassignedAway { target: to, .. } => return Err(Status::failed_precondition(
                format!("contract {} is already being reassigned to domain {to}", cid.0))),
        }
        let contract = state.stored.clone().expect("an active contract has a stored row");
        let source = state.domain.clone().ok_or_else(|| Status::failed_precondition(format!(
            "this participant's store records no domain for contract {}", cid.0)))?;
        if source == target {
            return Err(Status::invalid_argument(format!("contract {} already sits on {target}", cid.0)));
        }
        if !self.routes.contains_key(&source) {
            return Err(Status::failed_precondition(format!(
                "contract {} sits on domain {source}, which this participant does not order on", cid.0)));
        }
        if !contract.signatories.contains(&submitter) && !contract.observers.contains(&submitter) {
            return Err(Status::invalid_argument(format!(
                "party {} is not a stakeholder of contract {}", submitter.0, cid.0)));
        }
        hosted_on(&self.id, &source, &self.topologies, std::slice::from_ref(&submitter))?;
        hosted_on(&self.id, &target, &self.topologies, std::slice::from_ref(&submitter))?;
        // T12: this node's applied head on the target.
        let target_topology_seq =
            pstore.applied_seq(&target).await.map_err(internal)?.max(0) as u64;
        let (informees, threshold) = stakeholder_informees(&contract);
        // Piece 6, H11: refused here, before submission, when a signatory
        // could not reach its threshold through hosts on both domains. An
        // observer without a host on both is left to the vote, which piece 2c
        // settles with the signatory's abstain.
        let signatories: Vec<_> = informees.iter()
            .filter(|i| i.role == altcanton_validation::Role::Confirming).cloned().collect();
        altcanton_validation::reassignment::check_reassigning_participants(&signatories,
            (&self.topologies.snapshot(&source), LATEST),
            (&self.topologies.snapshot(&target), target_topology_seq))
            .map_err(|detail| Status::failed_precondition(format!("contract {}: {detail}", cid.0)))?;
        // Issue #280: and the source's, as Canton's `UnassignmentRequest` checks both sides.
        // Every recipient reads the source at the unassignment's own sequence, which is
        // later than anything this node has folded, so the newest map is the one that
        // predicts their answer; the applied head would refuse a vetting folded there,
        // which takes effect after it and which every recipient sees.
        altcanton_validation::reassignment::check_vetting(&contract, &informees, &source,
            &self.topologies.snapshot(&source), LATEST)
            .map_err(|r| Status::failed_precondition(format!("contract {}: {}", cid.0, r.detail)))?;
        // Issue #256: the target's hosts of every stakeholder run the contract's code,
        // read at the same sequence the confirmers will read, as Canton's
        // `UnassignmentRequest` checks before it submits.
        altcanton_validation::reassignment::check_vetting(&contract, &informees, &target,
            &self.topologies.snapshot(&target), target_topology_seq)
            .map_err(|r| Status::failed_precondition(format!("contract {}: {}", cid.0, r.detail)))?;
        // Issue #286: and at the newest map, which the assignment's own check reads. A removal
        // folded at the applied head takes effect after it, so the check above passes it, and
        // without this one the unassignment would apply and its assignment be refused.
        altcanton_validation::reassignment::check_vetting(&contract, &informees, &target,
            &self.topologies.snapshot(&target), LATEST)
            .map_err(|r| Status::failed_precondition(format!("contract {}: {}", cid.0, r.detail)))?;
        let counter = state.counter + 1;
        let view = ReassignmentView {
            seed: Seed(seed), kind: ReassignmentKind::Unassign { target_topology_seq },
            contract, counter, source: source.clone(), target: target.clone(), informees, threshold,
        };
        Ok(ReassignmentEnvelope { submitter, view, request_signature: altcanton_model::Signature::unsigned(), party_signatures: Vec::new() })
    }

    /// `PrepareReassign` (K13): the unassignment kept, and what its wallet signs over.
    async fn prepare_reassign_inner(&self, req: ReassignRequest, user: String) -> Result<PrepareReassignResponse, Status> {
        let env = self.unassignment(req).await?;
        let root = altcanton_validation::reassignment::root_hash_of(&env);
        let source = env.view.source.clone();
        let response = PrepareReassignResponse { root_hash: root.0.to_vec(),
            domain: source.as_str().to_string(), envelope: encode_reassignment_envelope_bytes(&env) };
        let mut prepared = self.prepared_reassign.lock().expect("not poisoned");
        if prepared.len() >= PREPARED_CAPACITY {
            return Err(Status::resource_exhausted(format!(
                "this participant holds {PREPARED_CAPACITY} prepared reassignments; execute one first")));
        }
        // Issue #317: as `Prepare`, a root another user prepared stays that user's.
        if prepared.get(&(source.clone(), root)).is_some_and(|(_, held)| *held != user) {
            return Err(Status::already_exists(format!(
                "reassignment root {root} on domain {source} is already prepared by another user")));
        }
        tracing::info!(node = %self.id, domain = %source, root_hash = %root,
            contract = %env.view.contract.contract_id.0, "prepared a reassignment");
        prepared.insert((source, root), (env, user));
        Ok(response)
    }

    /// `ExecuteReassign` (K13): a prepared unassignment, signed by its submitter
    /// when that submitter is external on the source and by nothing otherwise,
    /// then reassigned as `Reassign` does. A refused attempt stays prepared.
    async fn execute_reassign_inner(&self, request: ExecuteRequest, caller: &Caller) -> Result<ReassignResponse, Status> {
        let env = self.signed_unassignment(request, caller)?;
        self.run_reassignment(env).await
    }

    /// `ExecuteReassign`'s first step: the prepared unassignment, with its
    /// submitter's signature checked and attached.
    fn signed_unassignment(&self, request: ExecuteRequest, caller: &Caller) -> Result<ReassignmentEnvelope, Status> {
        let domain = DomainId::new(&request.domain)
            .map_err(|e| Status::invalid_argument(format!("domain: {e}")))?;
        let root_hash = Hash(request.root_hash.as_slice().try_into().map_err(|_| Status::invalid_argument(
            format!("root_hash must be 32 bytes, got {}", request.root_hash.len())))?);
        let signatures = request.party_signatures.iter()
            .map(altcanton_proto::confirmation::decode_party_signature)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| Status::invalid_argument(format!("bad party signature: {e:?}")))?;
        let (mut env, user) = self.prepared_reassign.lock().expect("not poisoned").remove(&(domain.clone(), root_hash))
            .ok_or_else(|| Status::not_found(format!(
                "no prepared reassignment with root hash {root_hash} on domain {domain}")))?;
        let topology = self.topologies.snapshot(&domain);
        // Issue #317 (D6, Q7): checked on the entry just taken, under no other lock, so no
        // second call can execute it between a check and the take. A refusal puts it back.
        let p = env.submitter.0.clone();
        let need = if topology.party_keys(&env.submitter, LATEST).is_some() { Need::ExecuteAs(p) } else { Need::ActAs(p) };
        if let Err(refused) = authorize_prepared(caller, &request.user_id, &user, vec![need]) {
            self.prepared_reassign.lock().expect("not poisoned").insert((domain, root_hash), (env, user));
            return Err(refused);
        }
        let hash = altcanton_validation::signature::party_hash(&domain, &root_hash);
        // The rule the reassignment check applies at every recipient (A3, A4b), run here
        // first so a wallet's mistake costs no order.
        let signed = match topology.party_keys(&env.submitter, LATEST) {
            None if signatures.is_empty() => Ok(Vec::new()),
            None => Err(format!("{} party signatures, and the unassignment takes none: its submitter \
                is not external", signatures.len())),
            Some(keys) => match signatures.iter().find(|(party, _)| *party != env.submitter) {
                Some((party, _)) => Err(format!("party {} signed, and only the submitter {} signs the \
                    unassignment", party.0, env.submitter.0)),
                None => {
                    let sigs: Vec<_> = signatures.iter().map(|(_, s)| s).collect();
                    altcanton_validation::checks::check_party_quorum(&env.submitter, &keys, &sigs, &hash,
                        &topology, LATEST).map(|()| sigs.into_iter().cloned().collect())
                }
            },
        };
        match signed {
            Ok(signatures) => {
                env.party_signatures = signatures;
                Ok(env)
            }
            Err(why) => {
                self.prepared_reassign.lock().expect("not poisoned").insert((domain, root_hash), (env, user));
                Err(Status::invalid_argument(why))
            }
        }
    }

    /// Order `env`'s unassignment, as signed, then assign until the target
    /// accepts or `ASSIGN_ATTEMPTS` run out.
    async fn run_reassignment(&self, env: ReassignmentEnvelope) -> Result<ReassignResponse, Status> {
        let (source, target) = (env.view.source.clone(), env.view.target.clone());
        let (unassign, assign) = self.reassign_halves(env).await?;
        let (assign, assign_attempts) = match assign {
            Some((half, attempts)) => (Some(half.to_wire(&target)), attempts),
            None => (None, 0),
        };
        Ok(ReassignResponse { unassign: Some(unassign.to_wire(&source)), assign, assign_attempts })
    }

    /// The two halves of one reassignment, as `run_reassignment` reports them:
    /// the unassignment, and the last assignment with the attempts it took,
    /// or `None` when the unassignment was not applied.
    async fn reassign_halves(&self, env: ReassignmentEnvelope)
        -> Result<(Half, Option<(Half, u32)>), Status>
    {
        let (source, target) = (env.view.source.clone(), env.view.target.clone());
        let (cid, counter, seed) = (env.view.contract.contract_id.clone(), env.view.counter, env.view.seed);
        let unassign = self.order_half(&env, &source).await?;
        if unassign.outcome != ApplyOutcome::Applied {
            return Ok((unassign, None));
        }
        let reassignment_id = altcanton_validation::reassignment::reassignment_id(
            &source, &target, unassign.sequence, &cid, counter);
        // K13: the assignment carries no party signature. `reassignment_id`
        // binds it to the unassignment the party signed.
        let mut assign = ReassignmentEnvelope { party_signatures: Vec::new(), ..env };
        assign.view.seed = seed;
        assign.view.kind = ReassignmentKind::Assign { unassignment_seq: unassign.sequence, reassignment_id };
        // A refusal here comes after the unassignment applied, so it names it: the
        // client's `FAILED_PRECONDITION` would otherwise read as nothing having happened.
        let assigned = self.assign_attempts(assign, ASSIGN_ATTEMPTS).await.map_err(|e| match e {
            HalfError::Refused(s) => Status::new(s.code(), format!(
                "the unassignment applied on {source} at sequence {}, and then: {}", unassign.sequence,
                s.message())),
            e => e.into(),
        })?;
        Ok((unassign, Some(assigned)))
    }

    /// Order `assign`'s assignment, again while a reassigning participant
    /// abstains as `unassignment_unknown`, at most `attempts` times, and report
    /// the last with the number sent. `assign.view.seed` is the base seed: a
    /// fresh seed per attempt derives from it, or the mediator answers a retry
    /// with the first attempt's reject, since one root draws one verdict.
    /// `Reassign`, the router and `Assign` run it with `ASSIGN_ATTEMPTS`, and
    /// issue #245's automatic assignment with 1, under a backoff of its own.
    pub(crate) async fn assign_attempts(&self, assign: ReassignmentEnvelope, attempts: u32)
        -> Result<(Half, u32), HalfError>
    {
        let target = assign.view.target.clone();
        let (cid, seed) = (assign.view.contract.contract_id.clone(), assign.view.seed);
        // Issue #286: the target's hosts of every stakeholder still run the contract's code,
        // as every assignment's confirmers check (Canton's
        // `AssignmentValidation.checkTargetPackagesVetted`). A vetting removed since the
        // unassignment is refused here, before ordering, and the contract stays in transit.
        altcanton_validation::reassignment::check_vetting(&assign.view.contract,
            &assign.view.informees, &target, &self.topologies.snapshot(&target), LATEST)
            .map_err(|r| HalfError::Refused(Status::failed_precondition(format!(
                "contract {}: {}; the assignment was not ordered, and the contract stays in transit",
                cid.0, r.detail))))?;
        let mut attempt = 0u32;
        loop {
            attempt += 1;
            let mut this = assign.clone();
            this.view.seed = altcanton_model::ids::derive_node_seed(&seed, attempt);
            let half = self.order_half(&this, &target).await?;
            let abstained = matches!(&half.outcome,
                ApplyOutcome::Rejected(r) if r.code == ReasonCode::UnassignmentUnknown);
            if abstained && attempt < attempts {
                tracing::info!(node = %self.id, attempt, contract = %cid.0,
                    "a reassigning participant has not applied the unassignment yet; assigning again");
                tokio::time::sleep(std::time::Duration::from_millis(250 * attempt as u64)).await;
                continue;
            }
            return Ok((half, attempt));
        }
    }

    /// Where `cid` stands, as `Assign` and the automatic assignment read it
    /// (issue #245, §4's steps 1 and 2): in transit under the unassignment the
    /// store recorded at its counter, or arrived on that unassignment's target.
    pub async fn transit(&self, cid: &ContractId) -> Result<Transit, Status> {
        let pstore = altcanton_view::ParticipantStore { inner: self.store.clone(), node: self.id.clone() };
        let internal = |e: altcanton_validation::StoreError| Status::internal(e.to_string());
        let state = altcanton_view::reassignment_state(&pstore, cid).await.map_err(internal)?;
        let recorded = || async {
            altcanton_view::unassignment_of(&pstore, cid).await.map_err(internal)
        };
        match &state.status {
            ContractStatus::Unknown => Err(Status::not_found(format!(
                "this participant's store holds no contract {}", cid.0))),
            ContractStatus::Archived => Err(Status::failed_precondition(format!(
                "contract {} is archived", cid.0))),
            ContractStatus::ReassignedAway { target, counter } => match recorded().await? {
                Some(u) if u.target == *target && u.counter == *counter => {
                    let contract = state.stored.clone().ok_or_else(|| Status::internal(format!(
                        "contract {} is in transit, and the store holds no row for it", cid.0)))?;
                    Ok(Transit::InTransit(u, Box::new(contract)))
                }
                _ => Err(Status::failed_precondition(format!(
                    "contract {} is in transit to {target}, and this participant's store records no \
                     unassignment for it at counter {counter}: only a store written before piece 2c \
                     holds such a row", cid.0))),
            },
            ContractStatus::Active => match recorded().await? {
                Some(u) if Some(&u.target) == state.domain.as_ref() && u.counter == state.counter =>
                    Ok(Transit::Arrived(u)),
                _ => Err(Status::failed_precondition(format!("contract {} is not in transit", cid.0))),
            },
        }
    }

    /// The stakeholder an assignment to `target` is submitted as (A9): the
    /// first, in party-id order, that this participant may submit for there.
    /// An external party may be chosen, because an assignment carries no party
    /// signature (K13).
    pub fn assigner_for(&self, contract: &altcanton_validation::InputContract, target: &DomainId)
        -> Option<PartyId>
    {
        let stakeholders: BTreeSet<&PartyId> = contract.signatories.iter().chain(&contract.observers).collect();
        stakeholders.into_iter().find(|p| self.topologies.may_submit(target, p, &self.id, LATEST)).cloned()
    }

    /// Whether this node orders on `domain`.
    pub fn orders_on(&self, domain: &DomainId) -> bool { self.routes.contains_key(domain) }

    /// The assignment of `u`'s contract, built from the store alone (A2), with
    /// a fresh random seed (A3), after `Assign`'s steps 3 and 4: this node
    /// orders on the target, a submitter is found, and 2c's reassigning
    /// participants precheck passes, each side read where the confirmers read
    /// it.
    pub async fn assignment(&self, u: &altcanton_view::Unassignment,
        contract: altcanton_validation::InputContract, submitter: Option<PartyId>)
        -> Result<ReassignmentEnvelope, Status>
    {
        let cid = &u.contract_id;
        let target = &u.target;
        if !self.orders_on(target) {
            return Err(Status::failed_precondition(format!(
                "contract {} is in transit to domain {target}, which this participant does not order on",
                cid.0)));
        }
        let submitter = match submitter {
            Some(p) => {
                if !contract.signatories.contains(&p) && !contract.observers.contains(&p) {
                    return Err(Status::invalid_argument(format!(
                        "party {} is not a stakeholder of contract {}", p.0, cid.0)));
                }
                if !self.topologies.may_submit(target, &p, &self.id, LATEST) {
                    return Err(Status::failed_precondition(format!(
                        "this participant may not submit for party {} on domain {target}", p.0)));
                }
                p
            }
            None => self.assigner_for(&contract, target).ok_or_else(|| Status::failed_precondition(format!(
                "this participant may submit for no stakeholder of contract {} on domain {target}", cid.0)))?,
        };
        let pstore = altcanton_view::ParticipantStore { inner: self.store.clone(), node: self.id.clone() };
        let target_seq = pstore.applied_seq(target).await
            .map_err(|e| Status::internal(e.to_string()))?.max(0) as u64;
        let (informees, threshold) = stakeholder_informees(&contract);
        let signatories: Vec<_> = informees.iter()
            .filter(|i| i.role == altcanton_validation::Role::Confirming).cloned().collect();
        altcanton_validation::reassignment::check_reassigning_participants(&signatories,
            (&self.topologies.snapshot(&u.source), u.request_seq),
            (&self.topologies.snapshot(target), target_seq))
            .map_err(|detail| Status::failed_precondition(format!("contract {}: {detail}", cid.0)))?;
        let mut seed = [0u8; 32];
        getrandom::fill(&mut seed)
            .map_err(|e| Status::internal(format!("no randomness for an assignment seed: {e}")))?;
        let view = ReassignmentView {
            seed: Seed(seed),
            kind: ReassignmentKind::Assign { unassignment_seq: u.request_seq, reassignment_id: u.reassignment_id },
            contract, counter: u.counter, source: u.source.clone(), target: target.clone(), informees, threshold,
        };
        Ok(ReassignmentEnvelope { submitter, view, request_signature: altcanton_model::Signature::unsigned(), party_signatures: Vec::new() })
    }

    /// Issue #245's `Assign`: finish a contract this node holds in transit.
    async fn assign_inner(&self, req: AssignRequest, caller: &Caller) -> Result<ReassignResponse, Status> {
        let cid = ContractId(req.contract_id);
        let mut submitter = (!req.submitter.is_empty()).then_some(PartyId(req.submitter));
        let (u, contract) = match self.transit(&cid).await? {
            // A6: already assigned is success, and nothing is ordered.
            Transit::Arrived(_) => return Ok(ReassignResponse { unassign: None, assign: None, assign_attempts: 0 }),
            Transit::InTransit(u, contract) => (u, contract),
        };
        // Issue #317's Q5, from the same read the assignment is built from: under a token and
        // with no submitter named, the first stakeholder in party-id order that this node may
        // submit for on the target and the caller holds `CanActAs` for.
        if submitter.is_none() && *caller != Caller::Wildcard {
            let stakeholders: BTreeSet<&PartyId> = contract.signatories.iter().chain(&contract.observers).collect();
            let chosen = stakeholders.into_iter().find(|p| self.topologies.may_submit(&u.target, p, &self.id, LATEST)
                && caller.holds(&Need::ActAs(p.0.clone())));
            submitter = Some(chosen.cloned().ok_or_else(|| Status::permission_denied(format!(
                "user {:?} may act as no stakeholder of contract {} that this participant submits for on domain {}",
                caller.user_id(), cid.0, u.target)))?);
        }
        let env = self.assignment(&u, *contract, submitter).await?;
        let (half, attempts) = self.assign_attempts(env, ASSIGN_ATTEMPTS).await?;
        Ok(ReassignResponse { unassign: None, assign: Some(half.to_wire(&u.target)), assign_attempts: attempts })
    }

    /// Order `req`'s unassignment and nothing more, leaving the contract in
    /// transit, so a test can reach that state deterministically (issue #245's
    /// acceptance criterion 1). Behind the `testing` feature.
    #[cfg(feature = "testing")]
    pub async fn unassign_only(&self, req: ReassignRequest) -> Result<HalfOutcome, Status> {
        let env = self.unassignment(req).await?;
        let source = env.view.source.clone();
        Ok(self.order_half(&env, &source).await?.to_wire(&source))
    }

    /// [`Self::unassign_only`] for a prepared unassignment, as `ExecuteReassign`
    /// takes it: an external submitter's own signature attached.
    #[cfg(feature = "testing")]
    pub async fn execute_unassign_only(&self, request: ExecuteRequest) -> Result<HalfOutcome, Status> {
        let env = self.signed_unassignment(request, &Caller::Wildcard)?;
        let source = env.view.source.clone();
        Ok(self.order_half(&env, &source).await?.to_wire(&source))
    }

    /// The router's moves (G5, G8): each contract reassigned to `target` in
    /// its own unassignment and assignment, all concurrently. **Separate,
    /// earlier commits**: the transaction is ordered only after every move is
    /// applied, and a move that fails fails the call with `ABORTED`, naming
    /// it. Nothing is rolled back. A contract this node already holds on
    /// `target` is skipped, so a resend after a partial failure moves only
    /// what is left.
    async fn run_moves(&self, moves: &[crate::router::Move], target: &DomainId) -> Result<(), Status> {
        if moves.is_empty() {
            return Ok(());
        }
        let pstore = altcanton_view::ParticipantStore { inner: self.store.clone(), node: self.id.clone() };
        let one = |m: &crate::router::Move| {
            let pstore = &pstore;
            let m = m.clone();
            async move {
                let state = altcanton_view::reassignment_state(pstore, &m.contract_id).await
                    .map_err(|e| format!("contract {}: {e}", m.contract_id.0))?;
                if state.status == ContractStatus::Active && state.domain.as_ref() == Some(target) {
                    return Ok(false);
                }
                let mut seed = [0u8; 32];
                getrandom::fill(&mut seed).map_err(|e| format!("no randomness for a reassignment seed: {e}"))?;
                let req = ReassignRequest { submitter: m.reader.0.clone(), contract_id: m.contract_id.0.clone(),
                    // The router's own move, for a request whose caller was checked already, so it
                    // names no user: a reassignment's user only matters to a caller's match (D7).
                    target: target.as_str().to_string(), seed: seed.to_vec(), user_id: String::new() };
                let what = |half: &str, why: &str| format!("contract {}: the {half} from {} to {target} {why}",
                    m.contract_id.0, m.source);
                let env = self.unassignment(req).await
                    .map_err(|e| what("unassignment", &format!("was refused: {}", e.message())))?;
                let (unassign, assign) = self.reassign_halves(env).await
                    .map_err(|e| what("reassignment", &format!("failed: {}", e.message())))?;
                match (&unassign.outcome, assign) {
                    (ApplyOutcome::Applied, Some((a, _))) if a.outcome == ApplyOutcome::Applied => Ok(true),
                    (ApplyOutcome::Applied, Some((a, attempts))) => Err(what("assignment", &format!(
                        "was rejected after {attempts} attempts ({:?}); the contract is in transit: \
                         automatic assignment finishes it after its delay, or Assign finishes it now",
                        a.outcome))),
                    (outcome, _) => Err(what("unassignment", &format!("was rejected ({outcome:?})"))),
                }
            }
        };
        // Bounded, as Canton's `ContractsReassigner` bounds its with
        // `parTraverseWithLimit`: each move holds an outcome receiver open.
        use futures_util::StreamExt as _;
        let results: Vec<Result<bool, String>> = futures_util::stream::iter(moves.iter().map(one))
            .buffered(MOVE_PARALLELISM).collect().await;
        let moved = results.iter().filter(|r| matches!(r, Ok(true))).count();
        let failed: Vec<String> = results.into_iter().filter_map(Result::err).collect();
        tracing::info!(node = %self.id, domain = %target, moved, failed = failed.len(),
            "reassigned the transaction's inputs");
        if failed.is_empty() {
            Ok(())
        } else {
            Err(Status::aborted(format!(
                "the transaction was not ordered: {} of {} inputs could not move to domain {target}: {}. \
                 Inputs already moved stay there.", failed.len(), moves.len(), failed.join("; "))))
        }
    }
}

impl<O> SubmissionService<O>
where
    O: Orderer + Send + Sync + 'static,
{
    /// A request that moves inputs, checked against its domain's time before the
    /// moves (the ledger time design, L2, with the router): a moved contract
    /// stays moved, so a request every confirmer would reject as `ledger_time`
    /// must not move anything first (found by independent review). A request
    /// with no moves keeps main's behaviour, an order the confirmers judge.
    async fn time_stands_for_moves(&self, p: &Prepared) -> Result<(), Status> {
        if p.moves.is_empty() {
            return Ok(());
        }
        let now = self.domain_time(&p.domain).await?;
        let tolerance = self.topologies.snapshot(&p.domain).ledger_time_tolerance(LATEST);
        if provisional_time_stands(p.ledger_time, now, tolerance) {
            Ok(())
        } else {
            Err(Status::aborted(format!(
                "the request was not ordered and nothing moved: its ledger time is more than half the \
                 tolerance from domain {}'s time", p.domain)))
        }
    }

    /// After the moves, before the change is recorded: every input still on the
    /// domain, and, for a request that moved inputs, its ledger time still
    /// standing, since the moves take seconds on a chain. Either refusal frees
    /// the change, and a resend finds the moved inputs where they went.
    async fn ready_to_order(&self, p: &Prepared) -> Result<(), Status> {
        self.inputs_still_on(&p.inputs, &p.domain).await?;
        self.time_stands_for_moves(p).await.map_err(|e| if p.moves.is_empty() { e } else {
            Status::aborted(format!("the request was not ordered: its inputs moved to domain {}, and \
                its ledger time went stale while they moved; submit it again", p.domain))
        })
    }

    /// Every input still active on `domain`, read just before ordering. The
    /// router read the inputs when it routed, and another command, a
    /// `Reassign`, or a wallet that took its time over `Execute` can move one
    /// since (found by independent review). Each recipient would reject the
    /// request as on the wrong domain; this refuses it before an order is
    /// spent, with a reason the client can act on. It narrows the window and
    /// does not close it: the recipients' check is the guarantee.
    async fn inputs_still_on(&self, inputs: &[ContractId], domain: &DomainId) -> Result<(), Status> {
        for id in inputs {
            let info = self.store.contract_info_async(id).await
                .map_err(|e| Status::internal(e.to_string()))?;
            // Only where it sits: an archived input stays the protocol's to reject.
            let moved = matches!(info.status, ContractStatus::ReassignedAway { .. });
            let here = !moved && info.domain.as_ref() == Some(domain);
            if !here {
                return Err(Status::failed_precondition(format!(
                    "the transaction was not ordered: input contract {} no longer sits on domain \
                     {domain} ({:?} on {:?}) since the request was routed; submit or prepare it again",
                    id.0, info.status, info.domain.as_ref().map(|d| d.as_str()))));
            }
        }
        Ok(())
    }
}

/// A request interpreted and decomposed, not yet ordered: what `Prepare`
/// keeps for `Execute`, and what `SubmitCommands` orders at once.
#[derive(Clone)]
struct Prepared {
    change: crate::dedup::ChangeId,
    /// The `Prepare` request this answers, so that a second `Prepare` of the
    /// same change is answered only when it asks for the same thing.
    request: Option<SubmitCommandsRequest>,
    domain: DomainId,
    root_hash: Hash,
    /// The ledger time design, L2: the time this request was interpreted at,
    /// which its root hash covers.
    ledger_time: i64,
    /// The ledger time design, L8: the ledger time plus the domain's tolerance, the
    /// latest record time at which no confirmer rejects the request as `ledger_time`.
    /// The orderer refuses to order it later.
    max_record_time: i64,
    views: Vec<altcanton_validation::View>,
    submitters: Vec<PartyId>,
    /// The inputs the transaction consumes. Their nullifiers are read when the
    /// request is ordered, after the moves (piece 4, N6).
    consumed: Vec<ContractId>,
    /// #316 (D8): the reassignment counter the client disclosed for each consumed input it
    /// disclosed. A consumed input this node does not hold at order time takes its
    /// nullifier's counter from here, since the store has none to give.
    disclosed_counters: BTreeMap<ContractId, u64>,
    /// Every input contract this node holds, consumed or not, each checked to sit on `domain`
    /// just before the request is ordered.
    inputs: Vec<ContractId>,
    /// The router's moves to `domain`, run before the request is ordered.
    moves: Vec<crate::router::Move>,
}

/// One interpretation, decomposed and routed.
struct Routed {
    txn: altcanton_model::transaction::Transaction,
    views: Vec<altcanton_validation::View>,
    rank: crate::router::Rank,
    inputs: Vec<ContractId>,
    /// The latest creation time among the inputs (the ledger time design, L4), below
    /// which no ledger time stands.
    input_floor: Option<i64>,
}

/// How many of one transaction's moves run at once.
const MOVE_PARALLELISM: usize = 16;

/// How many times `prepare` re-interprets one request to settle its ledger time
/// against the routed domain's (the ledger time design, L2).
const LEDGER_TIME_ATTEMPTS: u32 = 3;

/// Whether a provisional ledger time stands against the routed domain's current
/// time (the ledger time design, L2): within half the tolerance of it, so the
/// record time the request gets a little later is still within the whole
/// tolerance. Saturating, so no time near `i64`'s ends overflows.
pub fn provisional_time_stands(provisional: i64, domain_time: i64, tolerance: i64) -> bool {
    let half = tolerance / 2;
    provisional >= domain_time.saturating_sub(half) && provisional <= domain_time.saturating_add(half)
}

/// The time a settling interpretation runs at next, or `None` when `ledger_time` stands
/// (the ledger time design, L2). The target is the later of the domain's time and
/// `input_floor`, the latest creation time among the inputs the last interpretation read.
/// A time stands when no input was created after it and it is within half the tolerance
/// of the target, so a request whose inputs are ahead of the domain runs at their time
/// and waits for the domain ([`wait_needed`]).
pub fn settle_ledger_time(ledger_time: i64, domain_time: i64, input_floor: Option<i64>,
    tolerance: i64) -> Option<i64>
{
    let floor = input_floor.unwrap_or(i64::MIN);
    let target = domain_time.max(floor);
    (ledger_time < floor || !provisional_time_stands(ledger_time, target, tolerance)).then_some(target)
}

/// How long, in microseconds of domain time, a request at `ledger_time` waits before it is
/// ordered: until the domain's time is within half the tolerance of it, the margin
/// [`provisional_time_stands`] keeps, so the record time it gets is within L5's tolerance.
/// Zero when it need not wait. Canton's `submitTransactionWithDelay` waits until the
/// ledger time itself (`CommandSubmissionServiceImpl`, read 2026-12-04 at `3694e3f`); a
/// half tolerance is the margin L2 already grants a provisional time either way.
pub fn wait_needed(ledger_time: i64, domain_time: i64, tolerance: i64) -> i64 {
    ledger_time.saturating_sub(tolerance / 2).saturating_sub(domain_time).max(0)
}

/// One node's vettings on one domain ([`SubmissionService::vettings`]): what a create of each
/// module runs, and the version every package it vetted there runs at (U1).
#[derive(PartialEq)]
struct Vettings {
    builds: BTreeMap<String, (altcanton_model::PackageId, altcanton_model::schema::Version)>,
    versions: BTreeMap<altcanton_model::PackageId, altcanton_model::schema::Version>,
}

/// How many prepared requests a node keeps for `Execute`. A full table refuses
/// the next `Prepare` rather than evict a request a wallet is still signing.
pub const PREPARED_CAPACITY: usize = 1024;

impl<O> SubmissionService<O>
where
    O: Orderer + Send + Sync + 'static,
{
    /// One interpretation of the commands under this node's vettings on domain `on`, and where
    /// the router sends it: to `named` if the client named one, and never to a domain in
    /// `dead`, whose time cannot be read.
    #[allow(clippy::too_many_arguments)]
    async fn interpret(&self, submitters: &[PartyId], seed: Seed, commands: &[Command],
        on: &DomainId, ledger_time: i64,
        (named, dead): (Option<&DomainId>, &BTreeMap<DomainId, String>),
        disclosed: &Arc<Disclosures>, registry: &Arc<altcanton_execution::host::ComponentRegistry>)
        -> Result<(Routed, DomainId), Status>
    {
        // The interpreter awaits: a guest's `fetch` reads the store through
        // `StoreReader`, and this worker serves other requests while it waits.
        let store_reader: Arc<dyn ContractReader> = Arc::new(StoreReader::new(Arc::new(self.store.clone())));
        // #316 (D5): the disclosed contracts first, then the store, Canton's
        // `disclosedOrStoreLookup`. The id commits to every field a copy carries, so a
        // disclosed copy of a contract the store also holds is the same contract.
        let front = Arc::new(DisclosedReader::new(disclosed.clone()));
        let reader: Arc<dyn ContractReader> = if disclosed.is_empty() { store_reader } else {
            Arc::new(Layered { front: front.clone(), back: store_reader })
        };
        // U1: every package that runs, an input's included, at the version this participant's own
        // vetting on `on` names (#315 R16: another member's claim binds only that member). Only
        // `on`'s, never every domain's (issue #393): each domain's topology is its own, as each
        // Canton synchronizer's vetting state is, and the recipients on the domain the request
        // orders on check each package against that domain's vettings alone. Merging every
        // domain's took a package's version from whichever domain came last. `prepare` keeps an
        // interpretation only where the router sends it to `on`, or to a domain whose vettings
        // agree ([`Vettings`]). **A departure from Canton makes the conflict possible at all**:
        // there a package's version is in its archive, which its id hashes, so no two
        // synchronizers can disagree on it; here `VettedPackage` carries the version as a claim
        // beside the package, and nothing but running the build checks it. A domain whose
        // vetting misstates the version is unusable for that package, and only that domain.
        let Vettings { builds: packages, versions } = self.vettings(on);
        let interp = Interpreter::with_registry(registry.clone())
            .with_reader(reader)
            .with_vetted(packages)
            .with_package_versions(versions)
            .with_ledger_time(ledger_time);
        let txn = interp.run_commands(submitters.to_vec(), seed, commands).await.map_err(|e| {
            // Q2: a disclosed contract read and found forged fails the request as the
            // client's error, naming it, whatever the interpreter made of the failed read.
            match front.forged().first() {
                Some(id) => Status::invalid_argument(format!(
                    "disclosed contract {} does not authenticate: its id does not derive from the blob's \
                     contents", id.0)),
                None => status_of(e),
            }
        })?;
        let routed = self.route(txn, submitters, named, dead, disclosed, registry).await?;
        let target = routed.rank.target.clone();
        Ok((routed, target))
    }

    /// This node's vettings on domain `d`, at its applied head: the build each module creates
    /// under, and the version of every package it vetted there.
    fn vettings(&self, d: &DomainId) -> Vettings {
        let topology = self.topologies.snapshot(d);
        Vettings { builds: topology.vetted_builds(&self.id, LATEST),
            versions: topology.package_versions(&self.id, LATEST) }
    }

    /// §8's third step and the router (G1): index the inputs, decompose, and
    /// rank the domains. The index and the views name no domain and no counter
    /// (2a, D3), so the views decomposed here are the ones ordered after any move.
    async fn route(&self, txn: altcanton_model::transaction::Transaction, submitters: &[PartyId],
        named: Option<&DomainId>, dead: &BTreeMap<DomainId, String>, disclosed: &Disclosures,
        registry: &Arc<altcanton_execution::host::ComponentRegistry>)
        -> Result<Routed, Status>
    {
        // #316 (D7): the domain the used disclosed contracts name prescribes the request's,
        // as Canton's `considerDisclosedContractsSynchronizerId` makes it the prescribed
        // synchronizer. It must be one this node orders on, as a named domain must.
        let disclosed_domain = disclosed.prescribed(&crate::request::input_ids(&txn), named)?;
        if let Some(d) = &disclosed_domain && !self.routes.contains_key(d) {
            return Err(Status::invalid_argument(format!(
                "a disclosed contract the commands use names domain {d}, and this participant does not \
                 order on it")));
        }
        let named = named.or(disclosed_domain.as_ref());
        let index = crate::request::contract_index(&self.store, &txn, disclosed)
            .await
            .map_err(|e| Status::failed_precondition(format!("{e}")))?;
        let inputs = crate::request::input_domains(&self.store, &txn, disclosed)
            .await
            .map_err(|e| Status::failed_precondition(format!("{e}")))?;
        let inputs = held_domains(inputs)?;
        let views = altcanton_validation::decompose(&txn, &index)
            .map_err(|e| Status::failed_precondition(format!("cannot decompose: {e}")))?;
        let inputs: Vec<crate::router::Input> = inputs.into_iter().map(|(id, domain)| {
            let c = index.get(&id).expect("contract_index reads every input input_domains does");
            crate::router::Input { contract_id: id, domain, signatories: c.signatories.clone(),
                observers: c.observers.clone() }
        }).collect();
        let input_ids: Vec<ContractId> = inputs.iter().map(|i| i.contract_id.clone()).collect();
        let informees = crate::router::informees_of(&views);
        let maps: BTreeMap<DomainId, altcanton_model::Topology> = self.routes.keys()
            .map(|d| (d.clone(), self.topologies.snapshot(d))).collect();
        // Code identity C5, the check every recipient runs, here before ordering, as
        // Canton's submitter refuses with `PackageNotVettedByRecipients`. Run per domain,
        // because the router drops a domain where it fails, as Canton's
        // `UsableSynchronizers` does. At this node's applied head, so a vetting ordered
        // since can still change the recipients' answer.
        let mut unusable: BTreeMap<DomainId, String> = maps.iter()
            .filter_map(|(d, topology)| runs_everywhere(&views, topology).err().map(|why| (d.clone(), why)))
            .collect();
        // Issue #405: and one where this node's own vetting misstates the version of a package
        // the request ran, which the interpretation ran under another domain's vettings and so
        // did not check against this one's. It is unusable, as a domain where this node's own
        // confirmation would refuse the package is, and only that domain. Another recipient's own
        // misstated version is not checked here.
        for d in maps.keys() {
            if unusable.contains_key(d) { continue; }
            if let Err(why) = versions_stated(&views, registry, &self.vettings(d).versions) {
                unusable.insert(d.clone(), why);
            }
        }
        // Issue #256: a domain an input would have to move to, where a stakeholder's
        // host has not vetted that input's package, is dropped too. The move's own
        // unassignment would refuse it, after the other moves had already committed
        // (found by independent review). An input's stakeholders need not be informees.
        for (d, topology) in &maps {
            if unusable.contains_key(d) { continue; }
            // Issue #280: and one an input would have to leave a source that no longer
            // vets its package for every stakeholder's host.
            let refused = inputs.iter().filter(|i| i.domain != *d).find_map(|i| {
                let c = index.get(&i.contract_id).expect("contract_index reads every input input_domains does");
                let (stakeholders, _) = altcanton_validation::reassignment::stakeholder_informees(c);
                altcanton_validation::reassignment::check_vetting(c, &stakeholders, d, topology, LATEST)
                    .err().map(|r| format!("input {} cannot move there: {}", i.contract_id.0, r.detail))
                    .or_else(|| maps.get(&i.domain).and_then(|source| {
                        altcanton_validation::reassignment::check_vetting(c, &stakeholders, &i.domain,
                            source, LATEST).err()
                            .map(|r| format!("input {} cannot leave domain {}: {}", i.contract_id.0,
                                i.domain, r.detail))
                    }))
            });
            if let Some(why) = refused {
                unusable.insert(d.clone(), why);
            }
        }
        // A domain whose time cannot be read cannot settle a ledger time, so the
        // router drops it, as Canton ranks only the synchronizers it is connected
        // to. Without this, an unreachable domain that ranked first refused every
        // request another domain would carry (found by independent review).
        for (d, why) in dead {
            unusable.entry(d.clone()).or_insert_with(|| why.clone());
        }
        let rank = crate::router::route(&crate::router::Request { node: &self.id, submitters,
            informees: &informees, inputs: &inputs, prescribed: named,
            priorities: &self.priorities, unusable: &unusable }, &maps)?;
        Ok(Routed { txn, views, rank, inputs: input_ids, input_floor: index.latest_creation() })
    }

    /// §8's first four steps: interpret, index, route, decompose. Nothing is
    /// ordered, and the root hash is the one the request will carry.
    async fn prepare(&self, change: crate::dedup::ChangeId,
        (submitters, seed, commands): (Vec<PartyId>, Seed, Vec<Command>),
        named: Option<DomainId>, disclosed: Disclosures) -> Result<Prepared, Status>
    {
        let disclosed = Arc::new(disclosed);
        // Issue #315, R10: one registry for the whole request, every pass of it, taken when it
        // starts. An upload during the request replaces the shared one for the next request.
        let registry = self.components.current();
        // The client's seed is mixed in, never trusted: this participant draws its
        // own entropy per request, so a reused or guessable seed still gives fresh,
        // blinded contract ids (`derive_transaction_seed` names Canton's source).
        let mut entropy = [0u8; 32];
        getrandom::fill(&mut entropy)
            .map_err(|e| Status::unavailable(format!("no randomness for the transaction seed: {e}")))?;
        let seed = altcanton_model::ids::derive_transaction_seed(&seed, &self.id, &entropy);

        // Code identity C4(b): a new create runs the build this node vetted last for its
        // module, on the domain the request orders on, which every recipient reads at the
        // request's sequence. **The domain is the router's answer, which follows the inputs
        // only interpretation finds**, so the first pass guesses it (the named domain, or the
        // only one) and a second runs if the router sends the request elsewhere. Canton
        // pre-selects a synchronizer for the same reason
        // (`computeHighestRankedSynchronizerFromAdmissible`). Inputs run their recorded packages,
        // so the second pass routes the same way unless a new contract's code chose them.
        let guess = named.clone()
            .or_else(|| (self.routes.len() == 1).then(|| self.routes.keys().next().expect("one route").clone()));
        //
        // The ledger time design, L2: each pass runs at a provisional ledger time, the
        // guessed domain's current time, or, with no guess, each candidate domain's.
        // The domains whose time could not be read, which every later interpretation of this
        // request routes around too.
        let mut unreachable: BTreeMap<DomainId, String> = BTreeMap::new();
        let (mut routed, domain, mut ledger_time) = match guess {
            Some(guess) => {
                // The router always answers the guess here (a named domain is the target,
                // and a single route is the only one), so one pass serves; the second is a
                // guard should that change.
                let mut on = guess.clone();
                let ledger_time = self.domain_time(&guess).await?;
                let mut passes = 0;
                loop {
                    passes += 1;
                    let (routed, domain) = self.interpret(&submitters, seed, &commands, &on,
                        ledger_time, (named.as_ref(), &BTreeMap::new()), &disclosed, &registry).await?;
                    // The versions too (issue #393), not only the builds: a package vetted at
                    // another version on the routed domain is checked there at that one. The
                    // whole maps, deliberately conservative: a difference in a package this
                    // request never ran costs a second pass, never a wrong version.
                    if domain == on || self.vettings(&domain) == self.vettings(&on) {
                        break (routed, domain, ledger_time);
                    }
                    if passes == 2 {
                        return Err(Status::failed_precondition(format!(
                            "the request's inputs route it to {domain} only under another domain's \
                             vettings; name the domain")));
                    }
                    on = domain;
                }
            }
            // **Several domains and none named: try each domain's vettings**, and keep the
            // first interpretation whose inputs route to that same domain. A first pass under
            // the configured components cannot serve, because a module with several builds
            // loaded has no configured build (found by independent review).
            None => {
                let mut found = None;
                let mut last = None;
                // In the router's order with no moves (G4): priority, then id.
                let mut order: Vec<&DomainId> = self.routes.keys().collect();
                order.sort_by_key(|d| (std::cmp::Reverse(self.priorities.get(*d).copied().unwrap_or(0)), *d));
                // Every domain's time, read once. A domain whose time cannot be read is
                // skipped like one whose interpretation fails, and the router drops it,
                // so one unreachable domain does not refuse a request another would
                // carry (found by independent review, twice).
                let mut times = BTreeMap::new();
                let mut dead = BTreeMap::new();
                for d in &order {
                    match self.domain_time(d).await {
                        Ok(t) => { times.insert((*d).clone(), t); }
                        Err(e) => { dead.insert((*d).clone(), e.message().to_string()); last = Some(e); }
                    }
                }
                unreachable = dead.clone();
                for d in order {
                    let Some(&ledger_time) = times.get(d) else { continue };
                    match self.interpret(&submitters, seed, &commands, d, ledger_time,
                        (named.as_ref(), &dead), &disclosed, &registry).await {
                        Ok((routed, domain)) if &domain == d => { found = Some((routed, domain, ledger_time)); break; }
                        Ok(_) => {}
                        Err(e) => last = Some(e),
                    }
                }
                match (found, last) {
                    (Some(found), _) => found,
                    (None, Some(e)) => return Err(e),
                    (None, None) => return Err(Status::failed_precondition(
                        "the request's inputs route it under no domain's vettings to that domain; name the domain")),
                }
            }
        };
        // The ledger time design, L2: the routed domain's time and the inputs' creation
        // times settle the provisional one. It stands when no input was created after it and
        // it is within half the tolerance of the later of the two; otherwise the request runs
        // again at that later time, because the time may change what the contracts do and it
        // enters every contract id (L3, L4).
        let mut attempts = 1;
        let tolerance = self.topologies.snapshot(&domain).ledger_time_tolerance(LATEST);
        let now = loop {
            let now = self.domain_time(&domain).await?;
            let floor = routed.input_floor;
            let Some(next) = settle_ledger_time(ledger_time, now, floor, tolerance) else { break now };
            if attempts >= LEDGER_TIME_ATTEMPTS {
                return Err(Status::unavailable(format!(
                    "domain {domain}'s time stayed more than half the tolerance from the ledger time \
                     over {LEDGER_TIME_ATTEMPTS} settling interpretations; submit the request again")));
            }
            attempts += 1;
            tracing::info!(node = %self.id, %domain, provisional = ledger_time, domain_time = now,
                input_floor = ?floor, next,
                "the provisional ledger time does not stand; interpreting again");
            ledger_time = next;
            let (again, to) = self.interpret(&submitters, seed, &commands, &domain,
                ledger_time, (named.as_ref(), &unreachable), &disclosed, &registry).await?;
            if to != domain {
                return Err(Status::failed_precondition(format!(
                    "at the ledger time of domain {domain} the request's inputs route it to {to}; \
                     name the domain")));
            }
            routed = again;
        };
        // The router checked that this node may submit for every submitter on
        // `domain`, and C5's vetting on every domain it ranked.
        let Routed { txn, views, rank, inputs, input_floor: _ } = routed;
        debug_assert_eq!(rank.target, domain);
        if !rank.moves.is_empty() {
            tracing::info!(node = %self.id, domain = %rank.target, moves = rank.moves.len(),
                batches = rank.batches, "routed across domains");
        }
        // L2: a ledger time ahead of the domain, because an input was created ahead of it,
        // waits for the domain rather than failing L5's tolerance at every confirmer. It
        // waits after routing and its vetting check, so a request they refuse is refused
        // at once.
        self.wait_for_domain(&domain, ledger_time, now, tolerance).await?;
        let root_hash = altcanton_validation::informee_tree(&views, &txn.submitters, ledger_time).root_hash;
        let consumed = crate::request::consumed_inputs(&txn);
        let disclosed_counters = disclosed.counters(&consumed);
        let max_record_time = ledger_time.saturating_add(tolerance);
        Ok(Prepared { change, request: None, domain: rank.target, root_hash, ledger_time, max_record_time, views,
            submitters: txn.submitters, consumed, disclosed_counters, inputs, moves: rank.moves })
    }

    /// Waits until `domain`'s time no longer needs [`wait_needed`] for `ledger_time`. A wait
    /// longer than the tolerance is refused, as `unavailable`: the input's domain runs that
    /// far ahead of this one, and a client that retries later finds the gap smaller. The
    /// whole wait is bounded by what it needs plus the tolerance, so a domain whose time
    /// stops moving refuses the request rather than holding it for ever.
    async fn wait_for_domain(&self, domain: &DomainId, ledger_time: i64, now: i64, tolerance: i64)
        -> Result<(), Status>
    {
        let need = wait_needed(ledger_time, now, tolerance);
        if need == 0 { return Ok(()); }
        if need > tolerance {
            return Err(Status::unavailable(format!(
                "an input was created at {ledger_time} µs, {need} µs past what domain {domain}'s time \
                 of {now} µs allows, more than its tolerance; submit the request again later")));
        }
        tracing::info!(node = %self.id, %domain, ledger_time, domain_time = now, wait_micros = need,
            "an input was created ahead of the domain's time; delaying the submission");
        let deadline = std::time::Instant::now()
            + std::time::Duration::from_micros(need.saturating_add(tolerance) as u64);
        let mut need = need;
        while need > 0 {
            if std::time::Instant::now() >= deadline {
                return Err(Status::unavailable(format!(
                    "domain {domain}'s time did not reach the ledger time {ledger_time} µs in time; \
                     submit the request again")));
            }
            tokio::time::sleep(std::time::Duration::from_micros(need.min(1_000_000) as u64)).await;
            need = wait_needed(ledger_time, self.domain_time(domain).await?, tolerance);
        }
        Ok(())
    }

    /// `domain`'s current time, read fresh from its orderer (the ledger time
    /// design, L2). A domain this node cannot read refuses the request before
    /// anything is ordered.
    async fn domain_time(&self, domain: &DomainId) -> Result<i64, Status> {
        let route = self.routes.get(domain).ok_or_else(|| Status::failed_precondition(format!(
            "this participant does not order on domain {domain}")))?;
        route.orderer.domain_time().await.map_err(|e| Status::unavailable(format!(
            "cannot read domain {domain}'s time: {e}")))
    }

    /// The prepared request's external submitters and their key sets, on its domain
    /// at this node's applied head (K4, A4b).
    fn external(&self, p: &Prepared) -> Vec<(PartyId, altcanton_model::topology::PartyKeys)> {
        let topo = self.topologies.snapshot(&p.domain);
        p.submitters.iter()
            .filter_map(|s| topo.party_keys(s, LATEST).map(|k| (s.clone(), k)))
            .collect()
    }

    /// §8's fourth to sixth steps: address, sign, order, and wait for this
    /// node's own outcome. `party_signatures` ride on every view envelope.
    async fn order_prepared(&self, p: Prepared,
        party_signatures: &[(PartyId, altcanton_validation::signature::Signature)],
        sequenced_at: &std::sync::Mutex<Option<u64>>,
        pending: &mut crate::dedup::Pending<'_>) -> Result<SubmitCommandsResponse, Status>
    {
        let route = &self.routes[&p.domain];
        // §8's fourth step. A party the map cannot place is a local rejection,
        // before anything is sequenced.
        let (root_hash, envelopes) = crate::request::confirmation_request_signed(
            &p.views,
            &p.submitters,
            p.ledger_time,
            &self.topologies.snapshot(&p.domain),
            LATEST,
            &route.mediator,
            &p.domain,
            &route.signer,
            party_signatures,
        )
        .map_err(|e| Status::failed_precondition(format!("{e}")))?;
        debug_assert_eq!(root_hash, p.root_hash);
        // Subscribe before submitting, and only after interpreting. The race cannot
        // begin until the sequencer holds the request, and holding the receiver
        // open across the wasm compile would widen the window in which it can lag.
        // `resubscribe` starts from the channel's current tail, exactly as
        // `Sender::subscribe` does, so this request sees no earlier outcome.
        // Piece 4, N6: one nullifier per contract the transaction consumes, so
        // the ordering authority refuses a second request on the same contract.
        // Read now, after the router's moves, on the domain the request orders on.
        let nullifiers = crate::request::nullifiers_of(&self.store, &p.consumed, &p.domain, &p.disclosed_counters)
            .await
            .map_err(|e| Status::failed_precondition(format!("{e}")))?;
        let mut rx = self.outcomes.resubscribe();
        let item = OrderItem { sender: self.id.clone(), envelopes, nullifiers, release: None,
            max_record_time: Some(p.max_record_time) };
        pending.ordering();
        let sequence = match route.orderer.order(item).await {
            Ok(sequence) => sequence,
            Err(e) => {
                if !may_have_landed(&e) { pending.refused().await; }
                return Err(order_status(e));
            }
        };
        tracing::Span::current().record("seq", sequence);
        *sequenced_at.lock().expect("not poisoned: nothing panics holding it") = Some(sequence);
        tracing::info!(node = %self.id, domain = %p.domain, seq = sequence, root_hash = %root_hash, "submitted");
        let (verdict_sequence, outcome, offset) = wait_for_outcome(&mut rx, &p.domain, root_hash).await?;
        Ok(with_update(response_of(&p.domain, sequence, root_hash, verdict_sequence, outcome), offset))
    }

    /// R10: a submission's response and the transaction it applied here, under `format`.
    async fn and_transaction(&self, result: SubmitCommandsResponse,
        format: &altcanton_view::reads::TransactionFormat)
        -> Result<Response<altcanton_proto::participant::SubmitAndWaitForTransactionResponse>, Status>
    {
        let transaction = if result.update_id.is_empty() { None } else {
            crate::ledger_api::applied_transaction(&self.participant_store(), result.ledger_offset, format,
                self.views.as_deref()).await?
        };
        Ok(Response::new(altcanton_proto::participant::SubmitAndWaitForTransactionResponse {
            result: Some(result), transaction }))
    }

    /// `Prepare` (K5): the request kept, and what its wallet signs over.
    async fn prepare_inner(&self, mut request: SubmitCommandsRequest) -> Result<PrepareResponse, Status> {
        let original = request.clone();
        let named = request.domain.take();
        let change = change_of(&request)?;
        // A change already accepted, or in flight, is refused before any work.
        self.dedup.check(&change).await?;
        self.forget_stale_prepared(&change).await?;
        // A change already prepared answers with what was prepared, so a wallet
        // that asks again signs the same root hash, and the table gains no entry.
        if let Some(answer) = self.already_prepared(&change, &original) {
            return answer;
        }
        let hosted_parties = self.topologies.hosted_anywhere(&self.id);
        let hosted: Vec<&str> = hosted_parties.iter().map(|p| p.0.as_str()).collect();
        let disclosed = crate::disclosure::disclosures_of(&request.disclosed_contracts)?;
        let validated = validate_request(request, &hosted)?;
        let named = named_domain(named, &self.routes)?;
        let mut p = self.prepare(change, validated, named, disclosed).await?;
        p.request = Some(original.clone());
        let response = prepare_response(&p);
        // Another `Prepare` of this change may have finished while this one ran;
        // the first one's answer stands, so both callers sign one root hash.
        if let Some(answer) = self.already_prepared(&p.change, &original) {
            return answer;
        }
        let mut prepared = self.prepared.lock().expect("not poisoned");
        if prepared.len() >= PREPARED_CAPACITY {
            return Err(Status::resource_exhausted(format!(
                "this participant holds {PREPARED_CAPACITY} prepared requests; execute one first")));
        }
        tracing::info!(node = %self.id, domain = %p.domain, root_hash = %p.root_hash,
            external = self.external(&p).len(), "prepared");
        // Issue #317: the same root prepared under another user stays that user's, so a second
        // user cannot take over a preparation and lock its preparer out of `Execute`.
        if let Some(held) = prepared.get(&(p.domain.clone(), p.root_hash))
            && held.change.user_id != p.change.user_id
        {
            return Err(Status::already_exists(format!(
                "root {} on domain {} is already prepared by another user", p.root_hash, p.domain)));
        }
        prepared.insert((p.domain.clone(), p.root_hash), p);
        Ok(response)
    }

    /// The ledger time design, L2 and L5. A prepared request whose ledger time its domain
    /// has left more than half the tolerance behind would soon be rejected by every
    /// confirmer, so it is dropped, and a repeated `Prepare` of its change prepares it
    /// again at the domain's time rather than answer with a doomed one (found by
    /// independent review). An `Execute` of the dropped root fails as not prepared.
    async fn forget_stale_prepared(&self, change: &crate::dedup::ChangeId) -> Result<(), Status> {
        let held = {
            let prepared = self.prepared.lock().expect("not poisoned");
            prepared.iter().find(|(_, p)| &p.change == change)
                .map(|(key, p)| (key.clone(), p.ledger_time))
        };
        let Some((key, ledger_time)) = held else { return Ok(()) };
        let now = self.domain_time(&key.0).await?;
        let tolerance = self.topologies.snapshot(&key.0).ledger_time_tolerance(LATEST);
        if !provisional_time_stands(ledger_time, now, tolerance) {
            let mut prepared = self.prepared.lock().expect("not poisoned");
            if prepared.get(&key).is_some_and(|p| p.ledger_time == ledger_time) {
                prepared.remove(&key);
                tracing::info!(node = %self.id, domain = %key.0, root_hash = %key.1, ledger_time,
                    domain_time = now, "a prepared request's ledger time went stale; preparing it again");
            }
        }
        Ok(())
    }

    /// The answer to a `Prepare` of a change already prepared: what was prepared,
    /// if the request asks for the same thing, and a refusal if it does not.
    fn already_prepared(&self, change: &crate::dedup::ChangeId, request: &SubmitCommandsRequest)
        -> Option<Result<PrepareResponse, Status>>
    {
        let prepared = self.prepared.lock().expect("not poisoned");
        let p = prepared.values().find(|p| &p.change == change)?;
        Some(if p.request.as_ref() == Some(request) {
            Ok(prepare_response(p))
        } else {
            Err(Status::already_exists(format!(
                "command {} is already prepared with another request: execute that one, or use \
                 another command id", change.command_id)))
        })
    }

    /// `Execute` (K5): a prepared request, signed by every external submitter
    /// and by nothing else, ordered once. A request whose signatures fail stays
    /// prepared, so the wallet may sign again.
    async fn execute_inner(&self, request: ExecuteRequest, caller: &Caller, extra: &[Need])
        -> Result<SubmitCommandsResponse, Status>
    {
        let domain = DomainId::new(&request.domain)
            .map_err(|e| Status::invalid_argument(format!("domain: {e}")))?;
        let root_hash = Hash(request.root_hash.as_slice().try_into().map_err(|_| Status::invalid_argument(
            format!("root_hash must be 32 bytes, got {}", request.root_hash.len())))?);
        let signatures = request.party_signatures.iter()
            .map(altcanton_proto::confirmation::decode_party_signature)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| Status::invalid_argument(format!("bad party signature: {e:?}")))?;
        let p = self.prepared.lock().expect("not poisoned").remove(&(domain.clone(), root_hash))
            .ok_or_else(|| Status::not_found(format!(
                "no prepared request with root hash {root_hash} on domain {domain}")))?;
        let external = self.external(&p);
        // Issue #317 (D6, Q7): checked on the entry just taken, so no second call can execute
        // it between a check and the take. Per submitter `CanExecuteAs` when it is external on
        // the domain now, `CanActAs` when it is local; and the user that prepared it.
        let mut needs = extra.to_vec();
        needs.extend(p.submitters.iter().map(|s| if external.iter().any(|(e, _)| e == s) {
            Need::ExecuteAs(s.0.clone()) } else { Need::ActAs(s.0.clone()) }));
        if let Err(refused) = authorize_prepared(caller, &request.user_id, &p.change.user_id, needs) {
            self.prepared.lock().expect("not poisoned").insert((domain, root_hash), p);
            return Err(refused);
        }
        // The same rule check 0 applies at every recipient, run here first so a
        // wallet's mistake costs no order (K10).
        let hash = altcanton_validation::signature::party_hash(&domain, &root_hash);
        let topology = self.topologies.snapshot(&domain);
        let refusal = if let Some((party, _)) = signatures.iter().find(|(s, _)| !external.iter().any(|(e, _)| e == s)) {
            Some(format!("party {} signed, and it is not an external submitter", party.0))
        } else {
            // Check 0's quorum rule, per external submitter (A3, A4b).
            external.iter().find_map(|(party, keys)| {
                let sigs: Vec<_> = signatures.iter().filter(|(s, _)| s == party).map(|(_, sig)| sig).collect();
                altcanton_validation::checks::check_party_quorum(party, keys, &sigs, &hash, &topology, LATEST).err()
            })
        };
        if let Some(why) = refusal {
            self.prepared.lock().expect("not poisoned").insert((domain, root_hash), p);
            return Err(Status::invalid_argument(why));
        }
        let sequenced_at = std::sync::Mutex::new(None::<u64>);
        let mut pending = match self.dedup.begin(&p.change, &sequenced_at).await {
            Ok(pending) => pending,
            Err(refused) => {
                // In flight elsewhere: the client may execute again once that
                // one answers. A duplicate can never be executed, so it goes.
                if refused.code() == tonic::Code::Aborted {
                    self.prepared.lock().expect("not poisoned").insert((domain, root_hash), p);
                }
                return Err(refused);
            }
        };
        // G7: Prepare routed; Execute moves. A failed move drops the prepared
        // request, so the client prepares again: a contract stuck in transit
        // would fail every retry of this one, and a fresh Prepare routes
        // around what did move.
        let again = |e: Status| Status::new(e.code(), format!("{} Prepare the request again.", e.message()));
        self.time_stands_for_moves(&p).await.map_err(again)?;
        self.run_moves(&p.moves, &p.domain).await.map_err(again)?;
        self.ready_to_order(&p).await.map_err(again)?;
        if let Err(e) = pending.record(&p.domain, &p.root_hash, Some(p.max_record_time)).await {
            // Nothing was ordered, so the client may execute again.
            self.prepared.lock().expect("not poisoned").insert((domain, root_hash), p);
            return Err(e);
        }
        let response = self.order_prepared(p, &signatures, &sequenced_at, &mut pending).await?;
        settle(pending, &response).await;
        Ok(response)
    }
}

/// Issue #317's per-call requirements (D6, D7, Q5, Q7). Each runs before the call does
/// anything, and leaves the request's `user_id` set to the user it runs under.
impl<O> SubmissionService<O>
where
    O: Orderer + Send + Sync + 'static,
{
    /// The caller, its user matched against the request's (D7).
    async fn caller_as(&self, ext: &tonic::Extensions, user_id: &mut String, needs: &[Need])
        -> Result<Caller, Status>
    {
        let caller = self.guard.authorize(ext, needs).await?;
        *user_id = caller.user_for(user_id)?;
        Ok(caller)
    }
}

#[tonic::async_trait]
impl<O> Submission for SubmissionService<O>
where
    O: Orderer + Send + Sync + 'static,
{
    async fn reassign(&self, request: Request<ReassignRequest>)
        -> Result<Response<ReassignResponse>, Status>
    {
        let need = [Need::ActAs(request.get_ref().submitter.clone())];
        let (_, ext, mut request) = request.into_parts();
        self.caller_as(&ext, &mut request.user_id, &need).await?;
        let span = tracing::error_span!("reassign", node = %self.id, act_as = %request.submitter);
        let result = self.reassign_inner(request).instrument(span).await;
        if let Err(status) = &result {
            tracing::warn!(node = %self.id, code = ?status.code(), detail = %status.message(),
                "reassignment failed");
        }
        result.map(Response::new)
    }

    async fn prepare_reassign(&self, request: Request<ReassignRequest>)
        -> Result<Response<PrepareReassignResponse>, Status>
    {
        let need = [Need::ReadAs(request.get_ref().submitter.clone())];
        let (_, ext, mut request) = request.into_parts();
        self.caller_as(&ext, &mut request.user_id, &need).await?;
        let user = request.user_id.clone();
        let span = tracing::error_span!("prepare_reassign", node = %self.id, act_as = %request.submitter);
        let result = self.prepare_reassign_inner(request, user).instrument(span).await;
        if let Err(status) = &result {
            tracing::warn!(node = %self.id, code = ?status.code(), detail = %status.message(),
                "prepare reassign failed");
        }
        result.map(Response::new)
    }

    async fn execute_reassign(&self, request: Request<ExecuteRequest>)
        -> Result<Response<ReassignResponse>, Status>
    {
        let (_, ext, mut request) = request.into_parts();
        let caller = self.caller_as(&ext, &mut request.user_id, &[]).await?;
        let span = tracing::error_span!("execute_reassign", node = %self.id, domain = %request.domain);
        let result = self.execute_reassign_inner(request, &caller).instrument(span).await;
        if let Err(status) = &result {
            tracing::warn!(node = %self.id, code = ?status.code(), detail = %status.message(),
                "execute reassign failed");
        }
        result.map(Response::new)
    }

    async fn assign(&self, request: Request<AssignRequest>)
        -> Result<Response<ReassignResponse>, Status>
    {
        let named = (!request.get_ref().submitter.is_empty()).then(|| Need::ActAs(request.get_ref().submitter.clone()));
        let (_, ext, mut request) = request.into_parts();
        let caller = self.caller_as(&ext, &mut request.user_id, named.as_slice()).await?;
        let span = tracing::error_span!("assign", node = %self.id, contract = %request.contract_id);
        let result = self.assign_inner(request, &caller).instrument(span).await;
        if let Err(status) = &result {
            tracing::warn!(node = %self.id, code = ?status.code(), detail = %status.message(),
                "assign failed");
        }
        result.map(Response::new)
    }

    async fn prepare(&self, request: Request<SubmitCommandsRequest>)
        -> Result<Response<PrepareResponse>, Status>
    {
        // Canton: "at preparation time the executeAs parties are only reading".
        let needs: Vec<Need> = request.get_ref().act_as.iter().map(|p| Need::ReadAs(p.clone())).collect();
        let (_, ext, mut request) = request.into_parts();
        self.caller_as(&ext, &mut request.user_id, &needs).await?;
        let span = tracing::error_span!("prepare", node = %self.id, act_as = %request.act_as.join(","));
        let result = self.prepare_inner(request).instrument(span).await;
        if let Err(status) = &result {
            tracing::warn!(node = %self.id, code = ?status.code(), detail = %status.message(),
                "prepare failed");
        }
        result.map(Response::new)
    }

    async fn execute(&self, request: Request<ExecuteRequest>)
        -> Result<Response<SubmitCommandsResponse>, Status>
    {
        let (_, ext, mut request) = request.into_parts();
        let caller = self.caller_as(&ext, &mut request.user_id, &[]).await?;
        self.execute_checked(request, &caller, &[]).await
    }

    async fn submit_and_wait_for_transaction(&self,
        request: Request<altcanton_proto::participant::SubmitAndWaitForTransactionRequest>)
        -> Result<Response<altcanton_proto::participant::SubmitAndWaitForTransactionResponse>, Status>
    {
        let (_, ext, r) = request.into_parts();
        let mut commands = r.commands.ok_or_else(|| Status::invalid_argument("commands is not set"))?;
        let mut format = crate::ledger_api::submission_format(r.transaction_format.as_ref(), &commands.act_as)?;
        let mut needs: Vec<Need> = commands.act_as.iter().map(|p| Need::ActAs(p.clone())).collect();
        // Canton's rule: a format's reads only when the client gives one.
        if r.transaction_format.is_some() {
            needs.extend(crate::auth::event_format_needs(&format.event_format));
        }
        self.caller_as(&ext, &mut commands.user_id, &needs).await?;
        crate::ledger_api::resolve_event_format(&mut format.event_format, self.views.as_deref())?;
        let result = self.submit_checked(commands).await?.into_inner();
        self.and_transaction(result, &format).await
    }

    async fn execute_and_wait_for_transaction(&self,
        request: Request<altcanton_proto::participant::ExecuteAndWaitForTransactionRequest>)
        -> Result<Response<altcanton_proto::participant::SubmitAndWaitForTransactionResponse>, Status>
    {
        let (_, ext, r) = request.into_parts();
        let mut execute = r.execute.ok_or_else(|| Status::invalid_argument("execute is not set"))?;
        let domain = DomainId::new(&execute.domain)
            .map_err(|e| Status::invalid_argument(format!("domain: {e}")))?;
        let root = Hash(execute.root_hash.as_slice().try_into().map_err(|_| Status::invalid_argument(
            format!("root_hash must be 32 bytes, got {}", execute.root_hash.len())))?);
        // The submitters, read before Execute takes the prepared request away.
        let act_as: Vec<String> = self.prepared.lock().expect("not poisoned").get(&(domain, root))
            .map(|p| p.submitters.iter().map(|s| s.0.clone()).collect()).unwrap_or_default();
        let mut format = crate::ledger_api::submission_format(r.transaction_format.as_ref(), &act_as)?;
        // As Canton's `getExecuteSubmissionAndWaitForTransactionClaims`: a format's reads are
        // needed only when the client gives one. The default reads the submitters, which the
        // execute right already covers.
        let reads = r.transaction_format.as_ref().map(|_| crate::auth::event_format_needs(&format.event_format))
            .unwrap_or_default();
        let caller = self.caller_as(&ext, &mut execute.user_id, &[]).await?;
        crate::ledger_api::resolve_event_format(&mut format.event_format, self.views.as_deref())?;
        let result = self.execute_checked(execute, &caller, &reads).await?.into_inner();
        self.and_transaction(result, &format).await
    }

    async fn submit_commands(
        &self,
        request: Request<SubmitCommandsRequest>,
    ) -> Result<Response<SubmitCommandsResponse>, Status> {
        let needs: Vec<Need> = request.get_ref().act_as.iter().map(|p| Need::ActAs(p.clone())).collect();
        let (_, ext, mut request) = request.into_parts();
        self.caller_as(&ext, &mut request.user_id, &needs).await?;
        self.submit_checked(request).await
    }
}

impl<O> SubmissionService<O>
where
    O: Orderer + Send + Sync + 'static,
{
    /// `Execute` once its caller is checked.
    async fn execute_checked(&self, request: ExecuteRequest, caller: &Caller, extra: &[Need])
        -> Result<Response<SubmitCommandsResponse>, Status>
    {
        let span = tracing::error_span!("execute", node = %self.id, domain = %request.domain,
            seq = tracing::field::Empty);
        let result = self.execute_inner(request, caller, extra).instrument(span).await;
        if let Err(status) = &result {
            tracing::warn!(node = %self.id, code = ?status.code(), detail = %status.message(),
                "execute failed");
        }
        result.map(Response::new)
    }

    /// `SubmitCommands` once its caller is checked and its `user_id` set.
    async fn submit_checked(&self, request: SubmitCommandsRequest)
        -> Result<Response<SubmitCommandsResponse>, Status>
    {
        // The span is built from the request's own `act_as`, before validation can
        // reject it: a rejected request is exactly the one whose parties a reader
        // wants to see. The failure event below repeats them anyway, so that it
        // stands alone if the span's level is ever lowered.
        // Joined with a comma, not recorded with `?`. `Debug` on a `Vec<String>`
        // writes the escaped Rust literal `[\"alice\"]` into the JSON, so a consumer
        // filtering by party would have to re-parse Rust syntax — which defeats the
        // point of a machine-readable stream. A structured array would need
        // `valuable`, a dependency and an unstable cfg away. The cost of the join is
        // that a party id containing a comma reads ambiguously.
        //
        // ERROR for the same reason as the apply loop's span in `run.rs`: a span's
        // level is when it should be recorded, and identity is significant whenever
        // anything is. It is a convenience, not a guarantee — a target-named filter
        // drops it — so the failure event below carries the same fields itself.
        let act_as = request.act_as.join(",");
        // `seq` is declared empty and recorded once the sequencer answers. Two of the
        // four faults below happen after a sequence exists, and the JSON writer
        // serializes a span as its fields and a name — never an id — so without this
        // two concurrent submissions from one party cannot be paired with their
        // outcomes.
        let span = tracing::error_span!(
            "submit",
            node = %self.id,
            act_as = %act_as,
            seq = tracing::field::Empty
        );
        // `.instrument`, not `span.enter()`. The guard `enter` returns is `!Send` by
        // design, and tonic's generated trait requires a `Send` future, so a guard
        // held across the awaits below does not compile. The language enforces this
        // rather than a style rule.
        let mut request = request;
        let named = request.domain.take();
        async move {
            let hosted_parties = self.topologies.hosted_anywhere(&self.id);
            let hosted: Vec<&str> = hosted_parties.iter().map(|p| p.0.as_str()).collect();
            // Judged here, and only here. This is the one step that examines the
            // request without doing anything, so its verdict is the one thing about
            // blame this code actually knows.
            //
            // Classifying by `Status::code()` instead cannot draw any line at all:
            // `status_of` maps `ExErr::Reject` to `InvalidArgument`, the same code a
            // malformed request carries, and the interpreter raises `Reject` for a
            // guest that fails a precondition or returns a bad result.
            let validated = change_of(&request)
                .and_then(|change| Ok((change, crate::disclosure::disclosures_of(&request.disclosed_contracts)?)))
                .and_then(|(change, disclosed)| Ok((change, validate_request(request, &hosted)?, disclosed)))
                .and_then(|v| Ok((v, named_domain(named, &self.routes)?)));
            let from_client = validated.is_err();
            // The sequence, once one exists. `request failed` carries it as a field
            // as well as on the span, because the span is a convenience and the field
            // is the guarantee — a consumer that does not project span fields onto
            // events could not otherwise pair a failure with its submission.
            //
            // A `Mutex` rather than a `Cell`: the block below borrows it across an
            // await, and tonic needs this future `Send`, which needs the borrowed
            // value `Sync`. One uncontended lock on a path that already runs a wasm
            // compile and two gRPC hops.
            let sequenced_at = std::sync::Mutex::new(None::<u64>);

            // Annotated: the `?`s inside leave the error type unconstrained.
            let result: Result<Response<SubmitCommandsResponse>, Status> = async {
            let ((change, validated, disclosed), named) = validated?;
            // In flight from here until this request has its answer.
            let mut pending = self.dedup.begin(&change, &sequenced_at).await?;
            let prepared = self.prepare(change, validated, named, disclosed).await?;
            // Piece 5-3 (K5): an external submitter's key never reaches this node,
            // so its request goes through Prepare and Execute, where its wallet signs.
            if let Some(party) = self.external(&prepared).first() {
                return Err(Status::failed_precondition(format!(
                    "party {} is external on domain {}: submit through Prepare and Execute, where its own \
                     key signs", party.0 .0, prepared.domain)));
            }
            // G8: the moves before anything is recorded, so one that fails
            // frees the change for a resend.
            self.run_moves(&prepared.moves, &prepared.domain).await?;
            self.ready_to_order(&prepared).await?;
            pending.record(&prepared.domain, &prepared.root_hash, Some(prepared.max_record_time)).await?;
            let response = self.order_prepared(prepared, &[], &sequenced_at, &mut pending).await?;
            settle(pending, &response).await;
            Ok(Response::new(response))
            }
            .await;
            // Four faults end this path, and each one is a `Status`: a request that
            // does not validate, an interpreter that rejects or traps, a sequencer
            // that refuses, and an outcome that never arrives. One event covers all
            // four, and `code` is what tells them apart. Reported per fault, three of
            // the four had answered the client and written nothing.
            //
            // The field is `detail`, not `message`. `message` is where tracing puts
            // the event's own text, and a JSON reader keeps the last duplicate key,
            // so naming a field that would replace "request failed" with the status
            // text and make the label unreachable.
            if let Err(status) = &result {
                // **The level says how far the request got, not whose fault it
                // was.** INFO means this node rejected it before doing anything.
                // WARN means this node began work and could not finish.
                //
                // Blame is deliberately not claimed, because after validation it is
                // undecidable here. A client exercising a mistyped contract id gets
                // `NotFound` from the interpreter; so does a participant that has not
                // yet applied the create. A guest that fails a precondition on the
                // client's own argument values gets `Reject`; so does a node running
                // a stale `--component`. Each pair is one code from two situations,
                // and nothing on this path separates them. **Do not build an alert
                // rule that reads WARN here as "this node is broken".**
                //
                // A client looping a bad request writes one line per attempt,
                // carrying its own unbounded `act_as` and `detail`. Issue #63 carries
                // that; nothing here bounds it.
                //
                // Three arms rather than four: validation runs before anything is
                // sequenced, so the INFO case never has a sequence.
                let seq_now = *sequenced_at.lock().expect("not poisoned");
                match (from_client, seq_now) {
                    (true, _) => tracing::info!(
                        node = %self.id,
                        act_as = %act_as,
                        code = ?status.code(),
                        detail = %status.message(),
                        "request failed"
                    ),
                    (false, None) => tracing::warn!(
                        node = %self.id,
                        act_as = %act_as,
                        code = ?status.code(),
                        detail = %status.message(),
                        "request failed"
                    ),
                    (false, Some(seq)) => tracing::warn!(
                        node = %self.id,
                        act_as = %act_as,
                        seq,
                        code = ?status.code(),
                        detail = %status.message(),
                        "request failed"
                    ),
                }
            }
            result
        }
        .instrument(span)
        .await
    }
}

/// Whether an order that failed may still have been ordered. A call that timed
/// out, a transport failure and a chain send left unresolved may all have
/// landed; every other error says nothing was ordered.
fn may_have_landed(e: &OrderError) -> bool {
    matches!(e, OrderError::Rpc(_) | OrderError::Unresolved { .. } | OrderError::NoReturnData { .. }
        | OrderError::SequencerStopped)
}

/// A refused order, as the client sees it. **A conflict is `ABORTED` and its
/// message starts with §7.2's `conflict` code** (N4): the request lost a race to
/// another in flight, and nothing was ordered, so the client may retry once that
/// one settles. Every other failure keeps `UNAVAILABLE`.
///
/// **A request ordered too late is `ABORTED` too** (the ledger time design, L8): its
/// `max_record_time` passed before the orderer reached it, so it never will be ordered,
/// and the client may submit the change again, which picks a new ledger time. Canton
/// answers the same case with `NOT_SEQUENCED_TIMEOUT`, category
/// `ContentionOnSharedResources`, whose gRPC code is `ABORTED` (`TransactionProcessor.scala`,
/// `TimeoutError`, at 3694e3f, read 2026-12-04).
///
/// **A receipt that expired before its order landed is `ABORTED` for the same reason** (issue
/// #128's design, Q9): nothing was ordered, and submitting again stores the batch again and gets
/// a fresh receipt. `UNAVAILABLE` would tell the client to retry the same call.
fn order_status(e: OrderError) -> Status {
    match e {
        OrderError::Conflict { .. } => Status::aborted(format!("{}: {e}", ReasonCode::Conflict)),
        OrderError::OrderedTooLate { .. } | OrderError::ReceiptExpired { .. } => Status::aborted(format!(
            "not sequenced in time: {e}; submit the change again, or Prepare it again for an Execute")),
        e => Status::unavailable(e.to_string()),
    }
}

/// Issue #317 (D6, D7, Q7): a prepared request runs only under the user that prepared it, and
/// only for a caller holding `needs`. Canton checks the rights and not the preparer; binding
/// the request to its preparer is D7's, so one user's `Execute` cannot run another's
/// preparation.
fn authorize_prepared(caller: &Caller, user_id: &str, preparer: &str, needs: Vec<Need>) -> Result<(), Status> {
    if preparer != user_id {
        return Err(Status::permission_denied(format!("this request was prepared by another user than {user_id:?}")));
    }
    altcanton_auth::rights::authorize(caller, &needs)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A provisional ledger time stands within half the tolerance of the domain's time,
    /// inclusive on both sides, so the recipients' full-tolerance check keeps a margin of
    /// half the tolerance for the time ordering takes. Saturation keeps an extreme
    /// domain time from wrapping.
    #[test]
    fn a_provisional_time_stands_within_half_the_tolerance() {
        let (now, tol) = (1_000_000_000, 60_000_000);
        for t in [now - 30_000_000, now, now + 30_000_000] {
            assert!(provisional_time_stands(t, now, tol), "{t}");
        }
        for t in [now - 30_000_001, now + 30_000_001] {
            assert!(!provisional_time_stands(t, now, tol), "{t}");
        }
        assert!(provisional_time_stands(i64::MAX, i64::MAX, tol));
        assert!(provisional_time_stands(i64::MIN, i64::MIN, tol));
    }

    /// L2 with the inputs: a time earlier than an input's creation never stands, and the
    /// target is the later of the domain's time and the inputs' latest creation.
    #[test]
    fn a_ledger_time_settles_on_the_later_of_the_domain_and_its_inputs() {
        let (now, tol) = (1_000_000_000, 60_000_000);
        // No inputs, or inputs well in the past: T2's rule alone.
        assert_eq!(settle_ledger_time(now, now, None, tol), None);
        assert_eq!(settle_ledger_time(now, now, Some(now - 90_000_000), tol), None);
        assert_eq!(settle_ledger_time(now - 30_000_001, now, None, tol), Some(now));
        // An input created a microsecond after the time: it runs again at the domain's
        // time, the later of the two. One created at the time itself stands.
        assert_eq!(settle_ledger_time(now, now, Some(now), tol), None);
        assert_eq!(settle_ledger_time(now - 1, now, Some(now), tol), Some(now));
        // An input ahead of the domain: the time moves to it, and there it stands.
        let ahead = now + 40_000_000;
        assert_eq!(settle_ledger_time(now, now, Some(ahead), tol), Some(ahead));
        assert_eq!(settle_ledger_time(ahead, now, Some(ahead), tol), None);
        assert_eq!(settle_ledger_time(ahead + 30_000_001, now, Some(ahead), tol), Some(ahead));
        assert_eq!(settle_ledger_time(i64::MAX, i64::MAX, Some(i64::MAX), tol), None);
    }

    /// The wait leaves the domain's time half the tolerance short of the ledger time, the
    /// margin a provisional time is granted, and is zero for a time already within it.
    #[test]
    fn a_ledger_time_ahead_of_the_domain_waits_until_it_is_within_half_the_tolerance() {
        let (now, tol) = (1_000_000_000, 60_000_000);
        assert_eq!(wait_needed(now, now, tol), 0);
        assert_eq!(wait_needed(now + 30_000_000, now, tol), 0);
        assert_eq!(wait_needed(now + 30_000_001, now, tol), 1);
        assert_eq!(wait_needed(now + 40_000_000, now, tol), 10_000_000);
        assert_eq!(wait_needed(i64::MIN, i64::MAX, tol), 0);
        assert_eq!(wait_needed(i64::MAX, i64::MIN, tol), i64::MAX);
        // Whatever it waits for, the time that results stands.
        let lt = now + 40_000_000;
        assert!(provisional_time_stands(lt, now + wait_needed(lt, now, tol), tol));
    }

    /// Only a rejection frees a change. `Skipped` is a request the network
    /// approved and this node wrote nothing of, so it may have committed.
    #[test]
    fn only_a_rejection_frees_a_change() {
        assert_eq!(ending_of(Outcome::Applied as i32), Ending::Accepted);
        assert_eq!(ending_of(Outcome::PartiallyApplied as i32), Ending::Accepted);
        assert_eq!(ending_of(Outcome::Rejected as i32), Ending::Rejected);
        assert_eq!(ending_of(Outcome::Skipped as i32), Ending::Unknown);
        assert_eq!(ending_of(Outcome::Unspecified as i32), Ending::Unknown);
    }

    /// An order error that may hide a landed order keeps the change refused;
    /// one that says nothing was ordered frees it.
    #[test]
    fn only_an_ambiguous_order_error_may_have_landed() {
        assert!(may_have_landed(&OrderError::Rpc(Status::deadline_exceeded("timed out"))));
        assert!(may_have_landed(&OrderError::Unresolved { signature: None }));
        assert!(may_have_landed(&OrderError::SequencerStopped));
        assert!(!may_have_landed(&OrderError::Conflict { nullifier: Hash([0; 32]) }));
        assert!(!may_have_landed(&OrderError::Expired { signature: "s".into() }));
        assert!(!may_have_landed(&OrderError::NotAMember("p1".into())));
        assert!(!may_have_landed(&OrderError::OrderedTooLate { max_record_time: 0 }));
        assert!(!may_have_landed(&OrderError::ReceiptExpired { not_after: 0 }));
    }

    /// Issue #128's Q9: an expired receipt is `ABORTED`, like a request ordered too late, because
    /// submitting again fixes it. `UNAVAILABLE` would tell the client to retry the same call.
    #[test]
    fn an_expired_receipt_is_aborted_not_unavailable() {
        assert_eq!(order_status(OrderError::ReceiptExpired { not_after: 1 }).code(), tonic::Code::Aborted);
        assert_eq!(order_status(OrderError::OrderedTooLate { max_record_time: 1 }).code(), tonic::Code::Aborted);
    }
    use altcanton_validation::{ReasonCode, ViewRejection};
    use tokio::sync::broadcast;

    /// A distinct root hash per byte. Nothing here hashes anything: the wait
    /// compares identities, and these are identities.
    fn root(b: u8) -> Hash { Hash([b; 32]) }

    fn dom(name: &str) -> DomainId { DomainId::new(name).unwrap() }

    /// One root per request, and the wait ignores every other root's verdict.
    ///
    /// **The verdict sequences here are unrelated to the roots**, which is the
    /// point of the rekey: a verdict is sequenced after the request it settles,
    /// so nothing about the request's own sequence identifies it.
    #[tokio::test]
    async fn returns_the_outcome_for_its_own_root_and_ignores_the_rest() {
        let (tx, mut rx) = broadcast::channel(16);
        tx.send((dom("a"), root(1), 11, ApplyOutcome::Skipped, None)).unwrap();
        tx.send((dom("a"), root(2), 12,
            ApplyOutcome::Rejected(ViewRejection::new(ReasonCode::Payload, "nope")), None)).unwrap();
        tx.send((dom("a"), root(3), 13, ApplyOutcome::Applied, Some(4))).unwrap();
        assert_eq!(wait_for_outcome(&mut rx, &dom("a"), root(3)).await.unwrap(),
            (13, ApplyOutcome::Applied, Some(4)));
    }

    /// Piece 2a. **The same root settled on another domain is not this
    /// request's answer.** A root hash names no domain, so a copy of the request
    /// replayed on domain B settles under the root the client on domain A is
    /// waiting for — here as a rejection that arrives first.
    #[tokio::test]
    async fn the_same_root_settled_on_another_domain_is_ignored() {
        let (tx, mut rx) = broadcast::channel(16);
        tx.send((dom("b"), root(3), 7,
            ApplyOutcome::Rejected(ViewRejection::new(ReasonCode::Timeout, "b's copy")), None)).unwrap();
        tx.send((dom("a"), root(3), 13, ApplyOutcome::Applied, Some(4))).unwrap();
        assert_eq!(wait_for_outcome(&mut rx, &dom("a"), root(3)).await.unwrap(),
            (13, ApplyOutcome::Applied, Some(4)));
    }

    /// The apply loop stops when a store write fails. Nothing will ever report this
    /// sequence, so waiting forever is the one answer that must not happen.
    ///
    /// This is the helper's contract, driven by a hand-dropped sender. That the
    /// assembled participant actually closes the channel is a separate claim, and
    /// `tests/apply_loop.rs` asserts it against a real service.
    #[tokio::test]
    async fn a_closed_channel_aborts_rather_than_hanging() {
        let (tx, mut rx) = broadcast::channel::<ReportedOutcome>(16);
        drop(tx);
        let err = wait_for_outcome(&mut rx, &dom("a"), root(1)).await.unwrap_err();
        assert_eq!(err.code(), tonic::Code::Aborted);
    }

    /// The root being waited for is still in the buffer here. Reading past the
    /// lag would answer with another root's outcome, which is worse than failing.
    #[tokio::test]
    async fn lagging_past_capacity_fails_rather_than_answering_wrongly() {
        let (tx, mut rx) = broadcast::channel(2);
        for seq in 0..5u64 {
            tx.send((dom("a"), root(seq as u8), seq, ApplyOutcome::Applied, None)).unwrap();
        }
        let err = wait_for_outcome(&mut rx, &dom("a"), root(4)).await.unwrap_err();
        assert_eq!(err.code(), tonic::Code::Internal);
    }

    // ---- Piece 2a: routing ----

    fn mapped(domain: &str, spec: &str) -> Topologies {
        Topologies::from_genesis([(dom(domain), altcanton_model::Topology::parse(spec).unwrap())])
    }

    /// A party the routed domain's topology places on another node is refused
    /// before ordering, naming the party and the domain.
    #[test]
    fn a_submitter_the_routed_map_places_elsewhere_is_refused() {
        let route = mapped("domain-b", "alice=n1,bob=n2");
        let e = hosted_on("n1", &dom("domain-b"), &route,
            &[PartyId("alice".into()), PartyId("bob".into())]).unwrap_err();
        assert_eq!(e.code(), tonic::Code::InvalidArgument);
        assert!(e.message().contains("party bob on domain domain-b"), "{}", e.message());
        hosted_on("n1", &dom("domain-b"), &route, &[PartyId("alice".into())]).unwrap();
    }

    /// A party the routed map does not name at all is refused the same way.
    #[test]
    fn a_submitter_the_routed_map_omits_is_refused() {
        let e = hosted_on("n1", &dom("a"), &mapped("a", "alice=n1"), &[PartyId("carol".into())])
            .unwrap_err();
        assert_eq!(e.code(), tonic::Code::InvalidArgument);
    }

    /// **Piece 6: a reassignment half reaches every host of every
    /// stakeholder**, observers included, not only a sole host.
    #[test]
    fn a_reassignment_half_reaches_every_host_of_every_stakeholder() {
        use altcanton_model::topology::{Mapping, Permission::{Confirmation as C, Observation as O}};
        use altcanton_validation::{Informee, Role};
        let p = |s: &str| PartyId(s.into());
        let alice = Mapping::Hosting { party: p("alice"), threshold: 2,
            hosts: [("n1".to_string(), C), ("n2".to_string(), C), ("n3".to_string(), O)].into() };
        let t = Topologies::from_genesis([(dom("a"), altcanton_model::Topology::from_hostings([alice,
            Mapping::single_host(p("bob"), "n4")]))]);
        let informees = [Informee { party: p("alice"), role: Role::Confirming },
            Informee { party: p("bob"), role: Role::Plain }];
        let got = half_recipients(&informees, &t, &dom("a")).unwrap();
        assert_eq!(got, BTreeSet::from(["n1", "n2", "n3", "n4"].map(String::from)));
        assert!(half_recipients(&informees[..1], &t, &dom("b")).is_err(), "no topology for b");
    }

    fn routes(names: &[&str]) -> BTreeMap<DomainId, SubmitRoute<()>> {
        names.iter().map(|n| (dom(n), SubmitRoute { orderer: (), mediator: format!("m-{n}"),
            signer: std::sync::Arc::new(SigningKey::from_bytes(&[1; 32])) }))
            .collect()
    }

    fn inputs(pairs: &[(&str, Option<&str>)]) -> BTreeMap<ContractId, Option<DomainId>> {
        pairs.iter().map(|(c, d)| (ContractId(c.to_string()), d.map(dom))).collect()
    }

    /// A held input with no recorded domain fails closed, as the recipients'
    /// domain check does. Where a request routes is `router`'s tests.
    #[test]
    fn an_input_with_no_domain_is_refused() {
        let e = held_domains(inputs(&[("c1", Some("domain-a")), ("c2", None)])).unwrap_err();
        assert_eq!(e.code(), tonic::Code::FailedPrecondition);
        assert!(e.message().contains("c2"), "{}", e.message());
        assert_eq!(held_domains(inputs(&[("c1", Some("domain-a"))])).unwrap().len(), 1);
    }

    #[test]
    fn a_named_domain_this_node_does_not_order_on_is_the_clients_error() {
        let e = named_domain(Some("domain-c".into()), &routes(&["domain-a"])).unwrap_err();
        assert_eq!(e.code(), tonic::Code::InvalidArgument);
        let e = named_domain(Some("a b".into()), &routes(&["domain-a"])).unwrap_err();
        assert_eq!(e.code(), tonic::Code::InvalidArgument);
        assert_eq!(named_domain(None, &routes(&["domain-a"])).unwrap(), None);
    }
}

