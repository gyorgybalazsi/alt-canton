//! The per-sequenced-transaction pipeline: referenced-existing -> snapshot ->
//! project -> validate (tolerant consistency + root authz) -> apply-or-reject,
//! materializing only the witnessed sub-DAG into P's own store.
//!
//! Event nodes carry the same structural properties Layer 1 writes, and the
//! sequence goes in `offset`. Both name the event's position in that store's
//! ordered history, so one vocabulary serves both layers and
//! `altcanton_store`'s readers skip the structural keys when they rebuild a
//! contract's payload.
//!
//! Each applied transaction also gets a `Transaction` node of its own, holding
//! only what this participant witnessed of it. Without one, events from
//! different transactions sit side by side with nothing to tell them apart, and
//! a reader infers structure that is not there. Its `ACTION` edges point at the
//! roots of the pruned sub-forest, which are not always the transaction's real
//! roots — see the tree-wiring step below.

use crate::store::ParticipantStore;
use altcanton_store::commit::{interface_fields, RESERVED_CREATED};
use altcanton_store::script::{bytes, creation_values, fieldmap_canon, fieldmap_to_value, int, object, opt, record,
    string, strings, value_canon, value_to_projection, Bulk, Script};
use surrealdb::types::{Array, RecordId, Value};
use altcanton_model::transaction::{Action, Transaction};
use altcanton_model::{ContractId, DomainId, PartyId};
use altcanton_validation::projection::projection_for;
use altcanton_validation::{
    check_consistency_tolerant, check_root_authorization, ContractStatus, LedgerStore, ReasonCode,
    StoreError, ViewRejection,
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum ApplyOutcome {
    Applied,
    /// §11. Some views passed this participant's own checks and some did not,
    /// so the transaction is neither applied whole nor skipped. `discarded`
    /// counts the views that went, and the apply loop's event reports it. One
    /// warning per transaction would hide how much of it went.
    PartiallyApplied { discarded: usize },
    /// §11 removes this outcome's "did not witness it" cause: a non-informee
    /// receives no envelope. The undecodable-payload cause stays, and
    /// `record_skipped`'s watermark bookkeeping stays with it.
    Skipped,
    /// The reason code and its free text, per §7.2. The code is the closed set
    /// the wire carries; §19's ninth point is why the log carries it too.
    Rejected(ViewRejection),
}

/// Structural (store-free) set of contract ids the tx references but does not
/// create in-tx — the ids to prefetch. Mirrors altcanton-ledger::referenced_existing.
fn referenced_existing(tx: &Transaction) -> Vec<ContractId> {
    let created: BTreeSet<String> = tx.preorder().iter().filter_map(|(_, a)| match a {
        Action::Create(c) => Some(c.contract_id.0.clone()),
        _ => None,
    }).collect();
    let mut ids = Vec::new();
    for (_i, a) in tx.preorder() {
        let target = match a {
            Action::Exercise(ex) => Some(&ex.target),
            Action::Fetch(f) => Some(&f.target),
            Action::Create(_) => None,
        };
        if let Some(cid) = target
            && !created.contains(&cid.0) {
            ids.push(cid.clone());
        }
    }
    ids
}

/// Contract ids this transaction creates and P witnesses.
fn witnessed_creates(tx: &Transaction, witnessed: &BTreeSet<usize>) -> Vec<ContractId> {
    tx.preorder_nodes().iter()
        .filter(|n| witnessed.contains(&n.index))
        .filter_map(|n| match n.action {
            Action::Create(c) => Some(c.contract_id.clone()),
            _ => None,
        })
        .collect()
}

/// Payload faults the sender caused: a field that collides with a structural
/// property, or a value `value::validate` refuses.
/// These must reject the transaction. Left to the write path they would surface as
/// store errors, and a store error stops the node — so any peer could halt the network
/// with one badly named field.
fn check_payloads(tx: &Transaction, witnessed: &BTreeSet<usize>) -> Result<(), String> {
    for n in tx.preorder_nodes() {
        if !witnessed.contains(&n.index) { continue; }
        let (args, what) = match n.action {
            Action::Create(c) => (&c.arguments, "contract argument"),
            Action::Exercise(e) => (&e.argument, "choice argument"),
            Action::Fetch(_) => continue,
        };
        for k in args.0.keys() {
            // `altcanton-execution` checks the same list for a guest's payload, so the
            // two paths agree about the same action: rejected when a guest builds it,
            // and when a peer sends it.
            if RESERVED_CREATED.contains(&k.as_str()) {
                return Err(format!("{what} field `{k}` collides with a structural property"));
            }
        }
        // The codec's strict decoder already ran these rules on a peer's bytes. This
        // keeps them for a locally-built transaction.
        args.validate().map_err(|e| format!("{what} refused: {e}"))?;
    }
    Ok(())
}

/// `check_payloads` over one contract a reassignment carries, for piece 2c's
/// assignment of a contract this store never held. It also refuses an empty
/// signatory list, which no create can have and the wire does not prevent.
pub(crate) fn check_payloads_of_create(c: &altcanton_validation::InputContract) -> Result<(), String> {
    let signatories = altcanton_model::NonEmpty::new(c.signatories.clone())
        .map_err(|_| "the carried contract has no signatory".to_string())?;
    let shell = Transaction {
        seed: altcanton_model::Seed::ZERO,
        submitters: Vec::new(),
        roots: vec![Action::Create(altcanton_model::transaction::Create { package: c.package,
            contract_id: c.contract_id.clone(), salt: c.salt, created_at: c.created_at,
            code_ref: c.code_ref.clone(),
            signatories,
            observers: c.observers.clone(),
            arguments: c.arguments.clone(),
        })],
    };
    check_payloads(&shell, &BTreeSet::from([0]))
}

pub async fn apply_sequenced(
    store: &ParticipantStore,
    domain: &DomainId,
    seq: u64,
    tx: &Transaction,
    parties: &[PartyId],
) -> Result<ApplyOutcome, StoreError> {
    if let Position::AlreadyPassed = check_watermark(store, domain, seq).await? {
        return Ok(ApplyOutcome::Skipped);
    }

    // Prefetch snapshot of externally-referenced contracts.
    let snapshot = store.snapshot_for(&referenced_existing(tx)).await?;

    // Project: union of witnessed preorder indices over hosted parties.
    let mut witnessed: BTreeSet<usize> = BTreeSet::new();
    for p in parties {
        for idx in projection_for(p, tx, &snapshot)? {
            witnessed.insert(idx);
        }
    }
    if witnessed.is_empty() {
        tracing::debug!(node = %store.node, seq, "skipped: not witnessed");
        set_applied(store, domain, seq, None, None).await?; // record progress even for no-op
        return Ok(ApplyOutcome::Skipped);
    }
    tracing::debug!(node = %store.node, seq, witnessed = witnessed.len(), "projected");

    // Validate against the partial snapshot (tolerant consistency + root authz).
    //
    // Each gate names itself at DEBUG and the apply loop reports the rejection at
    // WARN. One transaction produces one warning and one debug line, and neither
    // restates the other's level.
    if let Err(r) = check_root_authorization(tx) {
        tracing::debug!(node = %store.node, seq, gate = "root_authorization", reason = %r, "rejecting");
        set_applied(store, domain, seq, None, None).await?;
        return Ok(ApplyOutcome::Rejected(
            ViewRejection::new(ReasonCode::RootAuthorization, format!("{}", r))));
    }
    // The `?` is not decoration. Without it this matches the store layer, `r`
    // binds a `StoreError`, and the rejection below is never read — every
    // inconsistent transaction would apply. Both types implement `Display`, so
    // the compiler accepts the wrong one silently.
    if let Err(r) = check_consistency_tolerant(tx, &snapshot)? {
        tracing::debug!(node = %store.node, seq, gate = "consistency", reason = %r, "rejecting");
        set_applied(store, domain, seq, None, None).await?;
        return Ok(ApplyOutcome::Rejected(
            ViewRejection::new(ReasonCode::Consistency, format!("{}", r))));
    }
    if let Err(r) = check_payloads(tx, &witnessed) {
        tracing::debug!(node = %store.node, seq, gate = "payload", reason = %r, "rejecting");
        set_applied(store, domain, seq, None, None).await?;
        return Ok(ApplyOutcome::Rejected(ViewRejection::new(ReasonCode::Payload, r)));
    }
    // Contract ids arrive from the wire as arbitrary strings, and nothing
    // re-derives them here — that is conformance work, deferred to 3d. An id
    // this store already holds would violate the uniqueness constraint at write
    // time, which would stop the node, so reject it instead.
    let creates = witnessed_creates(tx, &witnessed);
    let held = store.snapshot_for(&creates).await?;
    for cid in &creates {
        if !matches!(held.contract_info(cid)?.status, ContractStatus::Unknown) {
            let reason = format!("contract {} already exists in this store", cid.0);
            tracing::debug!(node = %store.node, seq, gate = "duplicate_contract", reason = %reason, "rejecting");
            set_applied(store, domain, seq, None, None).await?;
            return Ok(ApplyOutcome::Rejected(
                ViewRejection::new(ReasonCode::DuplicateContract, reason)));
        }
    }

    // Apply: materialize the witnessed sub-DAG.
    write_projection(store, domain, seq, tx, &witnessed, &snapshot, None, None, None,
        &ApplyMeta::default()).await?;
    Ok(ApplyOutcome::Applied)
}

/// The committed contracts an envelope's views reference, prefetched into a
/// `SnapshotStore` the recipient's checks can read.
///
/// **This is what gives §9's checks a store at all.** They take a
/// `&dyn LedgerStore`; `SurrealStore` and `ParticipantStore` do not implement it,
/// and `SnapshotStore` does. Every B1 caller was a test passing a fake, so this
/// gap only appears once a production caller exists.
///
/// **It reads the same set `apply_sequenced` prefetches** — every target the
/// subtrees reference and do not themselves create — because the checks that
/// read it are the same checks.
pub async fn snapshot_for_subtrees(
    store: &ParticipantStore,
    subtrees: &[Action],
) -> Result<altcanton_store::SnapshotStore, StoreError> {
    // A shell transaction, so `referenced_existing` serves both paths rather
    // than gaining a second copy that can drift. The seed and the submitters
    // are unread: `referenced_existing` walks the roots alone.
    let shell = Transaction {
        seed: altcanton_model::Seed::ZERO,
        submitters: Vec::new(),
        roots: subtrees.to_vec(),
    };
    store.snapshot_for(&referenced_existing(&shell)).await
}

/// §11's write half. The views that passed this participant's own checks,
/// reassembled into subtrees and written as one `Transaction` node carrying
/// the root hash.
///
/// **There is no projection step, and that is not an omission.** §6.5 delivers
/// a maximal view to a participant hosting one of its informees, and
/// `walk_indexed`'s ancestor rule makes every action below it witnessed by
/// that same party. `apply_sequenced` projects because it receives the whole
/// transaction; this receives only its own subtrees.
///
/// **Layer 1's gates still run.** Check 4 ran at confirmation time against the
/// store as it was then, and a verdict arrives later. The payload gates run
/// here for the reason `check_payloads` gives: left to the write path they
/// surface as store errors, and a store error stops the node.
///
/// `discarded` is how many views this participant's checks rejected. An empty
/// `subtrees` with a positive `discarded` writes nothing and still advances
/// the watermark: it was delivered, it just held nothing to apply.
///
/// `cursor` is the chain signature that ordered `seq`, or `None` off the chain.
/// Every path that moves the watermark writes it beside the watermark, in the
/// same statement, so a restart resumes reading exactly where applying stopped.
/// Who authorized a request, kept on its `Transaction` node as evidence
/// (piece 5, K14): the submitting participant's request signature, and each
/// external submitter's own (piece 5-3, K4). Check 0 verified every one before
/// this node applies anything.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Evidence {
    pub request_signature: altcanton_validation::signature::Signature,
    pub party_signatures: Vec<(PartyId, altcanton_validation::signature::Signature)>,
}

impl Evidence {
    /// A request whose submitters are all local: its participant's signature alone.
    pub fn request(request_signature: altcanton_validation::signature::Signature) -> Evidence {
        Evidence { request_signature, party_signatures: Vec::new() }
    }
}

/// What a write records beside the subtrees themselves (#260): each node's result, the
/// declared inputs, the hosted parties that name each event's witnesses, and the ledger
/// time. `Default` is a write that knows none of them: results absent, every informee a
/// witness, no ledger time.
#[derive(Clone, Debug, Default)]
pub struct ApplyMeta {
    /// One entry per node of the stored subtrees, in their joint preorder. Shorter than
    /// the node count means no results; [`ApplyMeta::push_top`] keeps the two aligned.
    pub results: Vec<Option<altcanton_model::Value>>,
    /// The contracts the subtrees declare as inputs, by id, the first copy of each.
    pub inputs: BTreeMap<ContractId, altcanton_validation::InputContract>,
    /// The parties this participant hosts on the domain at the request's sequence (R5).
    /// `None` is Layer 1's path and tests that do not read events: no party is a witness,
    /// as R3 says, since nothing serves a Layer 1 store through the read API.
    pub hosted: Option<BTreeSet<PartyId>>,
    /// The envelope's ledger time, which the `transaction` record keeps (R9).
    pub ledger_time: Option<i64>,
    /// Tops whose results did not cover their nodes, written without results.
    pub uncovered: usize,
}

impl ApplyMeta {
    /// Adds one top the write will store, in the order the subtrees are passed. A top
    /// whose results do not cover its every node adds `None` for each, so the next top's
    /// results still land on its own nodes (R3's per-top shift), and counts in `uncovered`:
    /// every written top ran check 3, so a count above zero is a defect the writer reports
    /// rather than a case to expect.
    pub fn push_top(&mut self, subtree: &Action, results: Vec<Option<altcanton_model::Value>>,
        inputs: Vec<altcanton_validation::InputContract>)
    {
        let n = node_count(subtree);
        if results.len() == n {
            self.results.extend(results);
        } else {
            self.uncovered += 1;
            self.results.extend(std::iter::repeat_n(None, n));
        }
        for c in inputs {
            self.inputs.entry(c.contract_id.clone()).or_insert(c);
        }
    }
}

fn node_count(a: &Action) -> usize {
    match a {
        Action::Exercise(ex) => 1 + ex.consequences.iter().map(node_count).sum::<usize>(),
        _ => 1,
    }
}

/// Each node's witnesses, in preorder (R5): its informees, with every stored ancestor's,
/// restricted to the hosted parties. A target's stakeholders come from a create in the
/// same subtrees, the declared inputs, then the store.
///
/// Beside them, each exercise's target stakeholders, which `ACS_DELTA` reads to show an
/// archive to its stakeholders alone.
#[allow(clippy::type_complexity)]
fn witnesses(tx: &Transaction, meta: &ApplyMeta, snapshot: &altcanton_store::SnapshotStore)
    -> Result<(Vec<Vec<PartyId>>, Vec<Vec<PartyId>>), StoreError>
{
    let local = altcanton_validation::projection::index_local_stakeholders(tx);
    let stakeholders = |cid: &ContractId| -> Result<(Vec<PartyId>, Vec<PartyId>), StoreError> {
        if let Some(c) = meta.inputs.get(cid) {
            return Ok((c.signatories.clone(), c.observers.clone()));
        }
        // `index_local_stakeholders` keeps its fields to the crate, so the create is
        // found again here.
        if local.contains_key(&cid.0) {
            for (_, a) in tx.preorder() {
                if let Action::Create(c) = a && c.contract_id == *cid {
                    return Ok((c.signatories.to_vec(), c.observers.clone()));
                }
            }
        }
        let i = snapshot.contract_info(cid)?;
        Ok((i.signatories, i.observers))
    };
    let nodes = tx.preorder_nodes();
    let mut seen: Vec<BTreeSet<PartyId>> = Vec::with_capacity(nodes.len());
    let mut targets: Vec<Vec<PartyId>> = Vec::with_capacity(nodes.len());
    for n in &nodes {
        let mut set: BTreeSet<PartyId> = n.parent.map(|p| seen[p].clone()).unwrap_or_default();
        let mut target = Vec::new();
        match n.action {
            Action::Create(c) => { set.extend(c.signatories.iter().cloned()); set.extend(c.observers.iter().cloned()); }
            Action::Exercise(e) => {
                let (sigs, obs) = stakeholders(&e.target)?;
                target = sigs.iter().chain(&obs).cloned().collect::<BTreeSet<_>>().into_iter().collect();
                set.extend(sigs);
                if e.consuming { set.extend(obs); }
                set.extend(e.actors.iter().cloned());
                set.extend(e.choice_observers.iter().cloned());
            }
            Action::Fetch(f) => {
                set.extend(stakeholders(&f.target)?.0);
                set.extend(f.actors.iter().cloned());
            }
        }
        seen.push(set);
        targets.push(target);
    }
    Ok((seen.into_iter().map(|set| match &meta.hosted {
        Some(h) => set.into_iter().filter(|p| h.contains(p)).collect(),
        None => Vec::new(),
    }).collect(), targets))
}

/// The template an exercise's target was created under, from a create in the same
/// subtrees or the declared inputs (R4). `None` leaves the write to read it from the
/// stored contract.
fn target_template(tx: &Transaction, meta: &ApplyMeta, target: &ContractId)
    -> Option<(altcanton_model::PackageId, altcanton_model::CodeRef)>
{
    for (_, a) in tx.preorder() {
        if let Action::Create(c) = a && c.contract_id == *target {
            return Some((c.package, c.code_ref.clone()));
        }
    }
    meta.inputs.get(target).map(|c| (c.package, c.code_ref.clone()))
}

#[allow(clippy::too_many_arguments)]
pub async fn apply_views(
    store: &ParticipantStore,
    domain: &DomainId,
    seq: u64,
    root_hash: altcanton_validation::Hash,
    evidence: Evidence,
    submitters: &[PartyId],
    subtrees: Vec<Action>,
    discarded: usize,
    cursor: Option<&str>,
    record_time: Option<i64>,
) -> Result<ApplyOutcome, StoreError> {
    apply_views_with(store, domain, seq, root_hash, evidence, submitters, subtrees, discarded, cursor,
        record_time, ApplyMeta::default()).await.map(|(o, _)| o)
}

/// [`apply_views`], with what the write records beside the subtrees (#260), returning the
/// participant offset the write took, if it wrote a transaction.
#[allow(clippy::too_many_arguments)]
pub async fn apply_views_with(
    store: &ParticipantStore,
    domain: &DomainId,
    seq: u64,
    root_hash: altcanton_validation::Hash,
    evidence: Evidence,
    submitters: &[PartyId],
    subtrees: Vec<Action>,
    discarded: usize,
    cursor: Option<&str>,
    record_time: Option<i64>,
    meta: ApplyMeta,
) -> Result<(ApplyOutcome, Option<i64>), StoreError> {
    if let Position::AlreadyPassed = check_watermark(store, domain, seq).await? {
        return Ok((ApplyOutcome::Skipped, None));
    }
    let outcome = if discarded == 0 {
        ApplyOutcome::Applied
    } else {
        ApplyOutcome::PartiallyApplied { discarded }
    };
    if subtrees.is_empty() {
        set_applied(store, domain, seq, cursor, record_time).await?;
        return Ok((outcome, None));
    }

    // A transaction whose roots are this participant's own subtrees. The seed
    // is never written: §19 point 10 puts the root hash on the node instead,
    // and `write_projection` takes it as an argument.
    let tx = Transaction {
        seed: altcanton_model::Seed::ZERO,
        submitters: submitters.to_vec(),
        roots: subtrees,
    };
    let witnessed: BTreeSet<usize> = tx.preorder_nodes().iter().map(|n| n.index).collect();
    let snapshot = store.snapshot_for(&referenced_existing(&tx)).await?;

    if let Err(r) = check_payloads(&tx, &witnessed) {
        tracing::debug!(node = %store.node, seq, gate = "payload", reason = %r, "rejecting");
        set_applied(store, domain, seq, cursor, record_time).await?;
        return Ok((ApplyOutcome::Rejected(ViewRejection::new(ReasonCode::Payload, r)), None));
    }
    // An id this store already holds would violate the uniqueness constraint
    // at write time, which stops the node. Reject instead. §9's check 2
    // re-derives every id, so an honest request never reaches this arm.
    let creates = witnessed_creates(&tx, &witnessed);
    let held = store.snapshot_for(&creates).await?;
    for cid in &creates {
        if !matches!(held.contract_info(cid)?.status, ContractStatus::Unknown) {
            let reason = format!("contract {} already exists in this store", cid.0);
            tracing::debug!(node = %store.node, seq, gate = "duplicate_contract", reason = %reason, "rejecting");
            set_applied(store, domain, seq, cursor, record_time).await?;
            return Ok((ApplyOutcome::Rejected(ViewRejection::new(
                ReasonCode::DuplicateContract,
                reason,
            )), None));
        }
    }

    let offset = write_projection(store, domain, seq, &tx, &witnessed, &snapshot,
        Some((root_hash, evidence)), cursor, record_time, &meta).await?;
    Ok((outcome, Some(offset)))
}

/// Where a delivered sequence sits against this store's watermark.
pub(crate) enum Position {
    /// At or below the watermark: already accounted for, so do nothing.
    AlreadyPassed,
    /// Exactly the next one expected, or the first this store has ever seen.
    Next,
}

/// The watermark guard both entry points must pass before they move it.
///
/// It lives in one place because it has two callers and they must not diverge:
/// `record_skipped` once wrote the watermark unconditionally, so a participant
/// restarting against a persisted store could jump it forward over sequences it
/// never saw, if the first message after resubscribing happened not to decode.
/// The gap check below exists to stop exactly that.
pub(crate) async fn check_watermark(store: &ParticipantStore, domain: &DomainId, seq: u64) -> Result<Position, StoreError> {
    let applied = store.applied_seq(domain).await?;
    if (seq as i64) <= applied {
        tracing::debug!(node = %store.node, %domain, seq, applied, "skipped: below the watermark");
        return Ok(Position::AlreadyPassed);
    }
    // A gap means this participant missed messages it can never get back:
    // delivery is live-only and there is no catch-up. Advancing the watermark
    // over the hole would claim progress it never made, and everything before
    // the hole would then be skipped for good. A fresh store is exempt, because
    // a participant that subscribes to a running network legitimately starts
    // part-way through (spec section 11).
    if applied >= 0 && seq as i64 > applied + 1 {
        // Named here, because the apply loop reports every `StoreError` under one
        // label, `store error`. This one is not the store's fault, and an operator
        // reading that label alone goes to the database for a delivery problem.
        //
        // `node` comes from the store rather than the surrounding span. A filter
        // that names targets — `RUST_LOG=altcanton_view=debug` — disables every
        // target it does not name, the apply loop's span included, and this event
        // would then arrive anonymous into a demo running two participants.
        tracing::error!(
            node = %store.node,
            %domain,
            seq,
            applied,
            missing_from = applied + 1,
            missing_to = seq as i64 - 1,
            "sequence gap: this store applied nothing for these sequences and cannot recover them"
        );
        return Err(StoreError::Backend(format!(
            "sequence gap on domain {domain}: applied through {applied}, next delivered is {seq}; {}..={} were never delivered and cannot be recovered",
            applied + 1,
            seq as i64 - 1,
        )));
    }
    Ok(Position::Next)
}

/// Account for a sequence that was delivered but produced nothing to apply.
///
/// The apply loop calls this for a payload it could not decode. Without it the
/// watermark stays behind, the next delivered sequence looks like a hole, and
/// `apply_sequenced` stops the node for a delivery that was never missed. One
/// sender's malformed bytes would take down every store-backed participant on
/// the network — which is the opposite of the apply loop's own rule that an
/// undecodable payload is the sender's problem, not this node's.
///
/// It is the same bookkeeping `ApplyOutcome::Skipped` already does for a
/// transaction this participant does not witness: nothing applied, progress
/// recorded.
/// It passes the same watermark guard `apply_sequenced` does, and for the same
/// reason: an unconditional write here would let a restarted participant jump its
/// watermark over sequences it never received.
///
/// `cursor` is written beside the watermark, as `apply_views` writes it. A
/// sequence already passed writes neither.
pub async fn record_skipped(store: &ParticipantStore, domain: &DomainId, seq: u64, cursor: Option<&str>,
    record_time: Option<i64>) -> Result<(), StoreError> {
    match check_watermark(store, domain, seq).await? {
        Position::AlreadyPassed => Ok(()),
        Position::Next => set_applied(store, domain, seq, cursor, record_time).await,
    }
}

/// Advance the watermark. The counter holds the *next expected* sequence, so it
/// stores `seq + 1` (see the store module docs for why it never goes negative).
///
/// **The cursor is written in the same statement, and `None` removes it.** It
/// names the chain transaction that ordered the sequence the watermark covers,
/// so a cursor left behind by an earlier write would name another sequence.
pub(crate) async fn set_applied(store: &ParticipantStore, domain: &DomainId, seq: u64, cursor: Option<&str>,
    record_time: Option<i64>) -> Result<(), StoreError> {
    let mut s = Script::new();
    advance_watermark(&mut s, domain, seq, cursor, record_time);
    store.inner.run(s).await.map(|_| ())
}

/// The statement that moves `domain`'s watermark past `seq`, for a script to carry. Every
/// write that applies a sequence carries it in the same transaction.
///
/// **`record_time` is the sequence's own record time, written beside it** (the ledger time
/// design, T4b). A domain's record times never decrease along its sequences, so the watermark
/// then says that every request stamped at or before it has been seen here, which is what lets
/// the deduplication table settle a request that never was (`altcanton_view::dedup::lookup`).
/// `None`, from the test-only `apply_sequenced`, removes it, and settles nothing.
pub(crate) fn advance_watermark(s: &mut Script, domain: &DomainId, seq: u64, cursor: Option<&str>,
    record_time: Option<i64>)
{
    let w = crate::store::watermark(s, domain);
    let d = s.bind(string(domain.as_str()));
    let next = s.bind(int(seq as i64 + 1));
    let sig = s.bind(opt(cursor.map(string)));
    let rt = s.bind(opt(record_time.map(int)));
    s.stmt(format!(
        "UPSERT {w} SET name = 'applied_seq', domain = {d}, value = {next}, last_signature = {sig}, \
         record_time = {rt} RETURN NONE"));
}

/// Materialize the witnessed sub-DAG.
///
/// **`request` selects the `Transaction` record's shape, per §19 point 10.**
/// `Some` is the participant's B2 record: it carries the transaction's root hash,
/// the submitting participant's request signature as evidence (piece 5-2, K14),
/// and no seed, because a `ViewEnvelope` carries no transaction seed and this
/// path could only write a lie there. `None` is today's shape, and
/// `apply_sequenced` is its only caller — a test-only entry point the pilot
/// kept on 2026-09-06.
///
/// **One script, one transaction.** Every record, every edge and the watermark
/// commit together or not at all.
#[allow(clippy::too_many_arguments)]
async fn write_projection(
    store: &ParticipantStore,
    domain: &DomainId,
    seq: u64,
    tx: &Transaction,
    witnessed: &BTreeSet<usize>,
    snapshot: &altcanton_store::SnapshotStore,
    request: Option<(altcanton_validation::Hash, Evidence)>,
    cursor: Option<&str>,
    record_time: Option<i64>,
    meta: &ApplyMeta,
) -> Result<i64, StoreError> {
    let mut sc = Script::transaction();
    let d = sc.bind(string(domain.as_str()));
    let off = sc.bind(int(seq as i64));
    let nodes = tx.preorder_nodes();
    let (witnesses, target_stakeholders) = witnesses(tx, meta, snapshot)?;
    // R2: the participant offset, one counter across every domain. One worker applies
    // every domain in order (`run.rs`), so the counter has one writer and offsets commit
    // in order; it moves inside this transaction, so it rolls back with it.
    let lo = next_ledger_offset(&mut sc);
    // Contracts this transaction creates and P witnesses. They are absent from
    // the snapshot, because the snapshot only prefetches ids the transaction does
    // not create, but P does hold them once this write lands — so an action
    // targeting one of them gets its edges like any other held contract.
    let created_here: std::collections::HashSet<String> = nodes.iter()
        .filter(|n| witnessed.contains(&n.index))
        .filter_map(|n| match n.action {
            Action::Create(c) => Some(c.contract_id.0.clone()),
            _ => None,
        })
        .collect();
    // 1. the participant's own record for this transaction. It groups this
    //    participant's slice and nothing more: the events below are only the
    //    witnessed ones. `offset` is the sequence the delivering domain gave
    //    it, so `[domain, offset]` identifies the transaction in this store: two
    //    domains number from 0 alike.
    let t = sc.let_var(format!("type::record('transaction', [{d}, {off}])"));
    match request {
        // The party signatures are two fields in step: the signers in
        // order, and their canonical signatures back to back, each
        // self-delimiting (#285 A1).
        Some((h, evidence)) => {
            let signers: Vec<String> = evidence.party_signatures.iter().map(|(p, _)| p.0.clone()).collect();
            let signatures: Vec<u8> = evidence.party_signatures.iter().flat_map(|(_, s)| s.canonical()).collect();
            let rh = sc.bind(bytes(h.0.to_vec()));
            let sig = sc.bind(bytes(evidence.request_signature.canonical()));
            let signers = sc.bind(strings(signers));
            let psigs = sc.bind(bytes(signatures));
            let submitters = sc.bind(strings(tx.submitters.iter().map(|p| p.0.clone())));
            let lt = sc.bind(opt(meta.ledger_time.map(int)));
            let rt = sc.bind(opt(record_time.map(int)));
            sc.stmt(format!(
                "CREATE {t} CONTENT {{ domain: {d}, offset: {off}, root_hash: {rh}, \
                 request_signature: {sig}, party_signers: {signers}, party_signatures: {psigs}, \
                 ledger_offset: {lo}, ledger_time: {lt}, record_time: {rt}, submitters: {submitters}, \
                 command_id: (SELECT VALUE command_id FROM dedup WHERE domain = {d} AND root_hash = {rh})[0] \
                 }} RETURN NONE"));
            // The submitting node's deduplication record, if this node submitted
            // it: accepted in the same transaction, so a restart cannot lose it.
            crate::dedup::accept_in(&mut sc, &d, &off, &rh, &t);
        }
        None => {
            let seed = sc.bind(bytes(tx.seed.0.to_vec()));
            let submitters = sc.bind(strings(tx.submitters.iter().map(|p| p.0.clone())));
            let rt = sc.bind(opt(record_time.map(int)));
            sc.stmt(format!(
                "CREATE {t} CONTENT {{ domain: {d}, offset: {off}, seed: {seed}, ledger_offset: {lo}, \
                 record_time: {rt}, submitters: {submitters} }} RETURN NONE"));
        }
    }
    // 2. the witnessed event records, grouped by table into one insert each (#292).
    //    `ids` names each one for the wiring below.
    let mut bulk = Bulk::new();
    let dv = string(domain.as_str());
    let tid = record("transaction", Array::from(vec![dv.clone(), int(seq as i64)]));
    let event = |table: &str, i: usize| record(table, Array::from(vec![dv.clone(), int(seq as i64), int(i as i64)]));
    let mut ids = std::collections::HashMap::new();
    for n in &nodes {
        if !witnessed.contains(&n.index) { continue; }
        let i = int(n.index as i64);
        let w = strings(witnesses[n.index].iter().map(|p| p.0.clone()));
        let id = match n.action {
            Action::Create(c) => {
                let canon = fieldmap_canon(&c.arguments)?;
                let args = payload(&c.arguments)?;
                let [salt, micros, at] = creation_values(&c.salt, c.created_at)?;
                let id = record("created", c.contract_id.0.as_str());
                bulk.record("created", object([
                    ("id", Value::RecordId(id.clone())), ("contract_id", string(c.contract_id.0.clone())),
                    ("package", string(c.package.to_hex())), ("template_module", string(c.code_ref.module.clone())),
                    ("template_name", string(c.code_ref.name.clone())), ("domain", dv.clone()),
                    ("offset", int(seq as i64)), ("create_arguments", args), ("create_arguments_canon", canon),
                    ("salt", salt), ("created_at_micros", micros), ("created_at", at),
                    ("first_domain", dv.clone()), ("witnesses", w), ("node_id", i),
                ]));
                wire_parties(&mut bulk, &id, "signatory", &c.signatories);
                wire_parties(&mut bulk, &id, "observer", &c.observers);
                id
            }
            Action::Exercise(e) => {
                let id = event("exercised", n.index);
                // A target whose template the write cannot name is read from the stored
                // contract, in the script: `extend` below fills the three fields from it.
                let (package, module, name) = match target_template(tx, meta, &e.target) {
                    Some((p, c)) => (string(p.to_hex()), string(c.module), string(c.name)),
                    None => (Value::None, Value::None, Value::None),
                };
                let (result, result_canon) = match meta.results.get(n.index).cloned().flatten() {
                    Some(r) => (value_to_projection(&r)?, value_canon(&r)?),
                    None => (Value::None, Value::None),
                };
                bulk.record("exercised", object([
                    ("id", Value::RecordId(id.clone())), ("choice_name", string(e.choice.clone())),
                    ("domain", dv.clone()), ("offset", int(seq as i64)),
                    ("choice_argument", payload(&e.argument)?), ("choice_argument_canon", fieldmap_canon(&e.argument)?),
                    ("contract_id", string(e.target.0.clone())), ("package", package),
                    ("template_module", module), ("template_name", name),
                    ("consuming", Value::Bool(e.consuming)),
                    ("acting_parties", strings(e.actors.iter().map(|p| p.0.clone()))),
                    ("witnesses", w), ("node_id", i),
                    ("last_descendant_node_id", int(last_descendant(&nodes, n.index) as i64)),
                    ("target_stakeholders", strings(target_stakeholders[n.index].iter().map(|p| p.0.clone()))),
                    ("exercise_result", result), ("exercise_result_canon", result_canon),
                ].into_iter().chain(interface_fields(&e.interface))));
                wire_parties(&mut bulk, &id, "acted", &e.actors);
                wire_parties(&mut bulk, &id, "choice_observer", &e.choice_observers);
                link_target_if_held(&mut bulk, &id, &e.target, e.consuming, snapshot, &created_here)?;
                id
            }
            Action::Fetch(f) => {
                let id = event("fetched", n.index);
                bulk.record("fetched", object([
                    ("id", Value::RecordId(id.clone())), ("domain", dv.clone()), ("offset", int(seq as i64)),
                ].into_iter().chain(interface_fields(&f.interface))));
                wire_parties(&mut bulk, &id, "acted", &f.actors);
                link_target_if_held(&mut bulk, &id, &f.target, false, snapshot, &created_here)?;
                id
            }
        };
        ids.insert(n.index, id);
    }
    // 3. wire the tree. A CONSEQUENCE edge joins two witnessed events. A record
    //    whose parent this participant did not witness is a root of the pruned
    //    sub-forest, so the Transaction record points at it with an ACTION edge
    //    whose `index` is the action's preorder position in the ORIGINAL
    //    transaction — pruning must not renumber where an action really sat.
    for n in &nodes {
        if !witnessed.contains(&n.index) { continue; }
        let parent_witnessed = n.parent.is_some_and(|p| witnessed.contains(&p));
        if !parent_witnessed {
            bulk.edge("action", &tid, &ids[&n.index], [("index", int(n.index as i64))]);
        }
        if let Some(parent) = n.parent
            && witnessed.contains(&parent) {
            bulk.edge("consequence", &ids[&parent], &ids[&n.index], [("index", int(n.child_pos as i64))]);
        }
    }
    // 4. record who asked for the transaction. Root authorization is judged
    //    against the submitters, so the graph should say who they were.
    for p in &tx.submitters {
        let pv = bulk.party(&p.0);
        bulk.edge("requested", &pv, &tid, []);
    }
    // Every event carries the participant offset the script took; an exercise whose
    // target's template the write could not name reads it from the stored contract.
    let tc = "type::record('created', $r.contract_id)";
    let created_extend = format!("{{ ledger_offset: {lo} }}");
    let fetched_extend = created_extend.clone();
    let exercised_extend = format!(
        "{{ ledger_offset: {lo}, package: $r.package ?? {tc}.package, \
         template_module: $r.template_module ?? {tc}.template_module, \
         template_name: $r.template_name ?? {tc}.template_name }}");
    bulk.write(&mut sc, &[("created", &created_extend), ("exercised", &exercised_extend),
        ("fetched", &fetched_extend)]);
    // The ACS's activation facts (#338), after the creates so that a contract created and
    // archived here is closed at the offset that opened it.
    let consumed: Vec<String> = nodes.iter()
        .filter(|n| witnessed.contains(&n.index))
        .filter_map(|n| match n.action {
            Action::Exercise(e) if e.consuming => Some(e.target.0.clone()),
            _ => None,
        })
        .collect();
    // A contract opens a record only where a hosted witness of its create is a stakeholder:
    // only those see it in the ACS, and only a stakeholder is told of its archive, so a
    // record opened for a mere witness would stay in `active` for ever.
    let opened: Vec<String> = nodes.iter()
        .filter(|n| witnessed.contains(&n.index))
        .filter_map(|n| match n.action {
            Action::Create(c) if witnesses[n.index].iter()
                .any(|w| c.signatories.contains(w) || c.observers.contains(w)) => Some(c.contract_id.0.clone()),
            _ => None,
        })
        .collect();
    crate::acs_facts::created(&mut sc, &d, &lo, opened);
    crate::acs_facts::deactivated(&mut sc, &d, &lo, consumed);
    // 5. the watermark (next expected sequence), in the same transaction.
    advance_watermark(&mut sc, domain, seq, cursor, record_time);
    let ret = sc.stmt(format!("RETURN {lo}"));
    let mut response = store.inner.run(sc).await?;
    ledger_offset_of(&mut response, ret)
}

/// The statement that takes the next participant offset (R2), and its variable. The first
/// offset is 1; 0 means before the ledger.
pub(crate) fn next_ledger_offset(sc: &mut Script) -> String {
    sc.let_var("(UPSERT ONLY type::record('counter', ['ledger_offset']) \
        SET name = 'ledger_offset', value = (value ?? 0) + 1 RETURN VALUE value)")
}

pub(crate) fn ledger_offset_of(response: &mut surrealdb::IndexedResults, index: usize) -> Result<i64, StoreError> {
    match altcanton_store::script::take(response, index)? {
        surrealdb::types::Value::Number(surrealdb::types::Number::Int(i)) => Ok(i),
        other => Err(StoreError::Backend(format!("the ledger offset counter returned {other:?}"))),
    }
}

/// The preorder index of the last node in `index`'s subtree, among the stored nodes.
fn last_descendant(nodes: &[altcanton_model::transaction::PreorderNode<'_>], index: usize) -> usize {
    let mut last = index;
    for n in &nodes[index + 1..] {
        // A node belongs to the subtree while its parent chain reaches `index`; preorder
        // makes the subtree contiguous, so the first node whose parent lies outside ends it.
        match n.parent {
            Some(p) if p >= index && p <= last => last = n.index,
            _ => break,
        }
    }
    last
}

fn wire_parties(bulk: &mut Bulk, n: &RecordId, rel: &'static str, parties: &[PartyId]) {
    for p in parties {
        let pv = bulk.party(&p.0);
        bulk.edge(rel, n, &pv, []);
    }
}

/// Archive/link the target only if P holds it: the snapshot says Active or
/// Archived, or this transaction creates it and P witnesses that create.
/// Divulged targets are not in P's graph, so the edge is omitted.
///
/// **CONSUMES is written once.** A second archival of one contract fails on
/// `consumes`' unique index and stops the node, where Neo4j's `MERGE` would have
/// let it land; the consistency check rejects one before it gets here. The bulk
/// insert keeps it: `consumes` is written without `IGNORE`, so one refused row
/// fails the whole write.
fn link_target_if_held(
    bulk: &mut Bulk, n: &RecordId, target: &ContractId, consuming: bool,
    snapshot: &altcanton_store::SnapshotStore, created_here: &std::collections::HashSet<String>,
) -> Result<(), StoreError> {
    let held = created_here.contains(&target.0)
        || matches!(snapshot.contract_info(target)?.status, ContractStatus::Active | ContractStatus::Archived);
    if !held { return Ok(()); } // divulged target — omit edge
    let c = record("created", target.0.as_str());
    bulk.edge("target", n, &c, []);
    if consuming {
        bulk.edge_once("consumes", n, &c);
    }
    Ok(())
}

/// A payload as the object a record stores. The reserved names are refused here too,
/// as the write path always did, though `check_payloads` rejects them first.
fn payload(fm: &altcanton_model::FieldMap) -> Result<surrealdb::types::Value, StoreError> {
    for k in fm.0.keys() {
        if RESERVED_CREATED.contains(&k.as_str()) {
            return Err(StoreError::Backend(format!("payload key `{k}` collides with a structural property")));
        }
    }
    fieldmap_to_value(fm)
}
