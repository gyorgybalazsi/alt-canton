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
use altcanton_store::commit::{scalar_to_bolt, RESERVED_CREATED};
use altcanton_model::transaction::{Action, Transaction};
use altcanton_model::{ContractId, DomainId, PartyId};
use altcanton_validation::projection::projection_for;
use altcanton_validation::{
    check_consistency_tolerant, check_root_authorization, ContractStatus, LedgerStore, ReasonCode,
    StoreError, ViewRejection,
};
use neo4rs::query;
use std::collections::BTreeSet;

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
        if let Some(cid) = target {
            if !created.contains(&cid.0) {
                ids.push(cid.clone());
            }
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
/// property, or a value the field map cannot carry. These must reject the
/// transaction. Left to the write path they would surface as store errors, and
/// a store error stops the node — so any peer could halt the network with one
/// badly named field.
fn check_payloads(tx: &Transaction, witnessed: &BTreeSet<usize>) -> Result<(), String> {
    for n in tx.preorder_nodes() {
        if !witnessed.contains(&n.index) { continue; }
        let (args, prefix) = match n.action {
            Action::Create(c) => (&c.arguments, ""),
            Action::Exercise(e) => (&e.argument, "arg."),
            Action::Fetch(_) => continue,
        };
        for (k, v) in args.0.iter() {
            // Neo4j: `Neo.ClientError.Schema.TokenNameError`. The codec rejects this on
            // the way in, so a peer's transaction cannot carry one; this keeps the rule
            // with its two neighbours for a locally-built transaction.
            if k.is_empty() {
                return Err("a payload field has an empty name".to_string());
            }
            // The **raw** name, not the prefixed key. `altcanton-execution` checks the
            // raw leaf name, so testing `arg.offset` here would leave the two paths
            // disagreeing about the same action: rejected when a guest builds it,
            // accepted when a peer sends it.
            if RESERVED_CREATED.contains(&k.as_str()) {
                return Err(format!("payload field `{k}` collides with a structural property"));
            }
            let key = format!("{prefix}{k}");
            // Same reason as the reserved names: left to the write path an unrepresentable
            // timestamp is a store error, and a store error stops the node.
            if let altcanton_model::fieldmap::Scalar::Timestamp(t) = v
                && !altcanton_store::commit::timestamp_is_storable(*t)
            {
                return Err(format!(
                    "payload field `{key}` holds timestamp {t}, which is outside the \
                     range a Neo4j temporal value can hold"
                ));
            }
            // Neo4j refuses a collection inside a collection, and a peer can send one:
            // `proto_to_scalar` recurses into `ValueList`. Same reasoning as above — a
            // store error stops the node, so this rejects the transaction instead.
            if let altcanton_model::fieldmap::Scalar::List(items) = v
                && items.iter().any(|i| matches!(i, altcanton_model::fieldmap::Scalar::List(_)))
            {
                return Err(format!(
                    "payload field `{key}` holds a nested list, which Neo4j cannot store \
                     as a property"
                ));
            }
            // Same reason as the reserved names: left to the write path an unrepresentable
            // timestamp is a store error, and a store error stops the node.
        }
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
        roots: vec![Action::Create(altcanton_model::transaction::Create {
            contract_id: c.contract_id.clone(),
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
        set_applied(store, domain, seq, None).await?; // record progress even for no-op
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
        set_applied(store, domain, seq, None).await?;
        return Ok(ApplyOutcome::Rejected(
            ViewRejection::new(ReasonCode::RootAuthorization, format!("{}", r))));
    }
    // The `?` is not decoration. Without it this matches the store layer, `r`
    // binds a `StoreError`, and the rejection below is never read — every
    // inconsistent transaction would apply. Both types implement `Display`, so
    // the compiler accepts the wrong one silently.
    if let Err(r) = check_consistency_tolerant(tx, &snapshot)? {
        tracing::debug!(node = %store.node, seq, gate = "consistency", reason = %r, "rejecting");
        set_applied(store, domain, seq, None).await?;
        return Ok(ApplyOutcome::Rejected(
            ViewRejection::new(ReasonCode::Consistency, format!("{}", r))));
    }
    if let Err(r) = check_payloads(tx, &witnessed) {
        tracing::debug!(node = %store.node, seq, gate = "payload", reason = %r, "rejecting");
        set_applied(store, domain, seq, None).await?;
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
            set_applied(store, domain, seq, None).await?;
            return Ok(ApplyOutcome::Rejected(
                ViewRejection::new(ReasonCode::DuplicateContract, reason)));
        }
    }

    // Apply: materialize the witnessed sub-DAG.
    write_projection(store, domain, seq, tx, &witnessed, &snapshot, None, None).await?;
    Ok(ApplyOutcome::Applied)
}

/// The committed contracts an envelope's views reference, prefetched into a
/// `SnapshotStore` the recipient's checks can read.
///
/// **This is what gives §9's checks a store at all.** They take a
/// `&dyn LedgerStore`; `Neo4jStore` and `ParticipantStore` do not implement it,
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
) -> Result<ApplyOutcome, StoreError> {
    if let Position::AlreadyPassed = check_watermark(store, domain, seq).await? {
        return Ok(ApplyOutcome::Skipped);
    }
    let outcome = if discarded == 0 {
        ApplyOutcome::Applied
    } else {
        ApplyOutcome::PartiallyApplied { discarded }
    };
    if subtrees.is_empty() {
        set_applied(store, domain, seq, cursor).await?;
        return Ok(outcome);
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
        set_applied(store, domain, seq, cursor).await?;
        return Ok(ApplyOutcome::Rejected(ViewRejection::new(ReasonCode::Payload, r)));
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
            set_applied(store, domain, seq, cursor).await?;
            return Ok(ApplyOutcome::Rejected(ViewRejection::new(
                ReasonCode::DuplicateContract,
                reason,
            )));
        }
    }

    write_projection(store, domain, seq, &tx, &witnessed, &snapshot,
        Some((root_hash, evidence)), cursor).await?;
    Ok(outcome)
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
        // reading that label alone goes to Neo4j for a delivery problem.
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
pub async fn record_skipped(store: &ParticipantStore, domain: &DomainId, seq: u64, cursor: Option<&str>) -> Result<(), StoreError> {
    match check_watermark(store, domain, seq).await? {
        Position::AlreadyPassed => Ok(()),
        Position::Next => set_applied(store, domain, seq, cursor).await,
    }
}

/// Advance the watermark. The counter holds the *next expected* sequence, so it
/// stores `seq + 1` (see the store module docs for why it never goes negative).
///
/// **The cursor is written in the same statement, and `None` removes it.** It
/// names the chain transaction that ordered the sequence the watermark covers,
/// so a cursor left behind by an earlier write would name another sequence.
pub(crate) async fn set_applied(store: &ParticipantStore, domain: &DomainId, seq: u64, cursor: Option<&str>) -> Result<(), StoreError> {
    store
        .inner
        .graph
        .run(query("MERGE (c:Counter {name:'applied_seq', domain:$d}) SET c.value = $v, c.last_signature = $sig")
            .param("d", domain.as_str()).param("v", seq as i64 + 1).param("sig", cursor))
        .await
        .map_err(|e| StoreError::Backend(e.to_string()))
}

/// Materialize the witnessed sub-DAG.
///
/// **`request` selects the `Transaction` node's shape, per §19 point 10.**
/// `Some` is the participant's B2 node: it carries the transaction's root hash,
/// the submitting participant's request signature as evidence (piece 5-2, K14),
/// and no seed, because a `ViewEnvelope` carries no transaction seed and this
/// path could only write a lie there. `None` is today's shape, and
/// `apply_sequenced` is its only caller — a test-only entry point the pilot
/// kept on 2026-09-06.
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
) -> Result<(), StoreError> {
    let s = seq as i64;
    let mut txn = store.inner.graph.start_txn().await.map_err(|e| StoreError::Backend(e.to_string()))?;

    // neo4rs 0.8 `Txn` does NOT roll back on drop (see commit.rs): run the body in
    // an inner future, then commit on Ok / rollback on Err.
    let result: Result<(), StoreError> = async {
    let nodes = tx.preorder_nodes();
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
    // 1. the participant's own node for this transaction. It groups this
    //    participant's slice and nothing more: the events below are only the
    //    witnessed ones. `offset` is the sequence the delivering domain gave
    //    it, so `(domain, offset)` identifies the transaction in this store: two
    //    domains number from 0 alike.
    match request {
        // The party signatures are two properties in step: the signers in
        // order, and their signatures concatenated, 64 bytes each.
        Some((h, evidence)) => {
            let signers: Vec<String> = evidence.party_signatures.iter().map(|(p, _)| p.0.clone()).collect();
            let signatures: Vec<u8> = evidence.party_signatures.iter().flat_map(|(_, s)| s.to_vec()).collect();
            txn.run(query(
                "CREATE (t:Transaction {domain:$d, offset:$s, root_hash:$rh, request_signature:$sig, \
                 party_signers:$signers, party_signatures:$psigs, tmp_offset:$s, tmp_tx:true})",
            )
            .param("d", domain.as_str())
            .param("s", s)
            .param("rh", h.0.to_vec())
            .param("sig", evidence.request_signature.to_vec())
            .param("signers", signers)
            .param("psigs", signatures))
            .await
            .map_err(|e| StoreError::Backend(e.to_string()))?;
        }
        None => {
            txn.run(query(
                "CREATE (t:Transaction {domain:$d, offset:$s, seed:$seed, tmp_offset:$s, tmp_tx:true})",
            )
            .param("d", domain.as_str())
            .param("s", s)
            .param("seed", tx.seed.0.to_vec()))
            .await
            .map_err(|e| StoreError::Backend(e.to_string()))?;
        }
    }
    // 2. create the witnessed event nodes with transient markers
    for n in &nodes {
        if !witnessed.contains(&n.index) { continue; }
        match n.action {
            Action::Create(c) => {
                txn.run(query(
                    "CREATE (n:Created {contract_id:$cid, template_module:$module, template_name:$name, \
                     domain:$d, offset:$s, tmp_offset:$s, tmp_idx:$i})"
                ).param("cid", c.contract_id.0.clone())
                 .param("d", domain.as_str())
                 .param("module", c.code_ref.module.clone())
                 .param("name", c.code_ref.name.clone())
                 .param("s", s).param("i", n.index as i64)).await
                 .map_err(|e| StoreError::Backend(e.to_string()))?;
                write_props(&mut txn, s, n.index, "", &c.arguments).await?;
                wire_parties(&mut txn, s, n.index, "SIGNATORY", &c.signatories).await?;
                wire_parties(&mut txn, s, n.index, "OBSERVER", &c.observers).await?;
            }
            Action::Exercise(e) => {
                txn.run(query(
                    "CREATE (n:Exercised {choice_name:$ch, offset:$s, tmp_offset:$s, tmp_idx:$i})"
                ).param("ch", e.choice.clone()).param("s", s).param("i", n.index as i64)).await
                 .map_err(|er| StoreError::Backend(er.to_string()))?;
                write_props(&mut txn, s, n.index, "arg.", &e.argument).await?;
                wire_parties(&mut txn, s, n.index, "ACTED", &e.actors).await?;
                wire_parties(&mut txn, s, n.index, "CHOICE_OBSERVER", &e.choice_observers).await?;
                link_target_if_held(&mut txn, s, n.index, &e.target, e.consuming, snapshot, &created_here).await?;
            }
            Action::Fetch(f) => {
                txn.run(query("CREATE (n:Fetched {offset:$s, tmp_offset:$s, tmp_idx:$i})")
                    .param("s", s).param("i", n.index as i64)).await
                    .map_err(|er| StoreError::Backend(er.to_string()))?;
                wire_parties(&mut txn, s, n.index, "ACTED", &f.actors).await?;
                link_target_if_held(&mut txn, s, n.index, &f.target, false, snapshot, &created_here).await?;
            }
        }
    }
    // 3. wire the tree. A CONSEQUENCE edge joins two witnessed events. A node
    //    whose parent this participant did not witness is a root of the pruned
    //    sub-forest, so the Transaction node points at it with an ACTION edge
    //    whose `index` is the action's preorder position in the ORIGINAL
    //    transaction — pruning must not renumber where an action really sat.
    for n in &nodes {
        if !witnessed.contains(&n.index) { continue; }
        let parent_witnessed = n.parent.is_some_and(|p| witnessed.contains(&p));
        if !parent_witnessed {
            txn.run(query(
                "MATCH (t:Transaction {tmp_offset:$s, tmp_tx:true}), (n {tmp_offset:$s, tmp_idx:$i}) \
                 MERGE (t)-[:ACTION {index:$i}]->(n)"
            ).param("s", s).param("i", n.index as i64))
             .await.map_err(|e| StoreError::Backend(e.to_string()))?;
        }
        if let Some(parent) = n.parent {
            if witnessed.contains(&parent) {
                txn.run(query(
                    "MATCH (p {tmp_offset:$s, tmp_idx:$pi}), (c {tmp_offset:$s, tmp_idx:$ci}) MERGE (p)-[:CONSEQUENCE {index:$pos}]->(c)"
                ).param("s", s).param("pi", parent as i64).param("ci", n.index as i64).param("pos", n.child_pos as i64))
                 .await.map_err(|e| StoreError::Backend(e.to_string()))?;
            }
        }
    }
    // 4. record who asked for the transaction. Root authorization is judged
    //    against the submitters, so the graph should say who they were.
    for p in &tx.submitters {
        txn.run(query(
            "MATCH (t:Transaction {tmp_offset:$s, tmp_tx:true}) \
             MERGE (pa:Party {party_id:$pid}) MERGE (pa)-[:REQUESTED]->(t)"
        ).param("s", s).param("pid", p.0.clone()))
         .await.map_err(|e| StoreError::Backend(e.to_string()))?;
    }
    // 5. strip transient markers, set watermark (next expected sequence)
    txn.run(query("MATCH (n {tmp_offset:$s}) REMOVE n.tmp_offset, n.tmp_idx, n.tmp_tx").param("s", s)).await
        .map_err(|e| StoreError::Backend(e.to_string()))?;
    txn.run(query("MERGE (c:Counter {name:'applied_seq', domain:$d}) SET c.value = $next, c.last_signature = $sig")
        .param("d", domain.as_str()).param("next", s + 1).param("sig", cursor)).await
        .map_err(|e| StoreError::Backend(e.to_string()))?;
    Ok(())
    }.await;
    match result {
        Ok(()) => txn.commit().await.map_err(|e| StoreError::Backend(e.to_string())),
        Err(e) => { let _ = txn.rollback().await; Err(e) }
    }
}

async fn wire_parties(txn: &mut neo4rs::Txn, s: i64, idx: usize, rel: &str, parties: &[PartyId]) -> Result<(), StoreError> {
    for p in parties {
        txn.run(query(&format!(
            "MATCH (n {{tmp_offset:$s, tmp_idx:$i}}) MERGE (pa:Party {{party_id:$pid}}) MERGE (n)-[:{rel}]->(pa)"
        )).param("s", s).param("i", idx as i64).param("pid", p.0.clone()))
        .await.map_err(|e| StoreError::Backend(e.to_string()))?;
    }
    Ok(())
}

/// Archive/link the target only if P holds it: the snapshot says Active or
/// Archived, or this transaction creates it and P witnesses that create.
/// Divulged targets are not in P's graph, so the edge is omitted.
async fn link_target_if_held(
    txn: &mut neo4rs::Txn, s: i64, idx: usize, target: &ContractId, consuming: bool,
    snapshot: &altcanton_store::SnapshotStore, created_here: &std::collections::HashSet<String>,
) -> Result<(), StoreError> {
    let held = created_here.contains(&target.0)
        || matches!(snapshot.contract_info(target)?.status, ContractStatus::Active | ContractStatus::Archived);
    if !held { return Ok(()); } // divulged target — omit edge
    txn.run(query("MATCH (c:Created {contract_id:$cid}), (n {tmp_offset:$s, tmp_idx:$i}) MERGE (n)-[:TARGET]->(c)")
        .param("cid", target.0.clone()).param("s", s).param("i", idx as i64))
        .await.map_err(|e| StoreError::Backend(e.to_string()))?;
    if consuming {
        txn.run(query("MATCH (c:Created {contract_id:$cid}), (n {tmp_offset:$s, tmp_idx:$i}) MERGE (n)-[:CONSUMES]->(c)")
            .param("cid", target.0.clone()).param("s", s).param("i", idx as i64))
            .await.map_err(|e| StoreError::Backend(e.to_string()))?;
    }
    Ok(())
}

/// SET a payload's leaves as node properties (keys prefixed by `prefix`, e.g. "arg."
/// for exercises). Mirrors altcanton-store's payload write: build one props map and
/// `SET n += $props`.
async fn write_props(txn: &mut neo4rs::Txn, s: i64, idx: usize, prefix: &str, fm: &altcanton_model::FieldMap) -> Result<(), StoreError> {
    if fm.0.is_empty() { return Ok(()); }
    let mut props: std::collections::HashMap<String, neo4rs::BoltType> = std::collections::HashMap::new();
    for (k, scalar) in fm.0.iter() {
        if RESERVED_CREATED.contains(&k.as_str()) {
            return Err(StoreError::Backend(format!("payload key `{k}` collides with a structural property")));
        }
        let key = format!("{prefix}{k}");
        props.insert(key, scalar_to_bolt(scalar)?);
    }
    txn.run(query("MATCH (n {tmp_offset:$s, tmp_idx:$i}) SET n += $props")
        .param("s", s).param("i", idx as i64).param("props", props))
        .await.map_err(|e| StoreError::Backend(e.to_string()))?;
    Ok(())
}
