//! Subscribe -> decode -> apply loop. The gRPC stream is drained promptly into a
//! bounded channel; a single serial task applies each transaction in sequence
//! order so the participant is never dropped by the sequencer mid-stream (3a's
//! slow-subscriber isolation). **A full queue is decided per delivery.** One with
//! no cursor, from the synchronizer's live stream, stops the node with an overrun.
//! One with a cursor, from the chain reader, waits for room, and stops the node
//! only when the worker makes no progress within the wait bound (issue #161).
//!
//! **The worker writes an event per sequence, and that write never waits on the
//! reader.** Every event below is INFO or above, so each reaches the stream at
//! the default filter. The binary installs `crate::logging`'s subscriber, which
//! queues the line for a background thread and drops it when the queue is full
//! (issue #62). A reader that stops draining a pipe therefore loses events, not
//! sequences: delivery is live-only, and a stalled worker would miss what the
//! sequencer ordered meanwhile.

use altcanton_execution::host::Packages;
use crate::apply::{refusal, ApplyState, Hosted, VoteRule};
use altcanton_chain::{Delivery, Orderer};
use altcanton_execution::interp::Interpreter;
use crate::topology::Topologies;
use altcanton_model::{DomainId, PartyId};
use altcanton_validation::{Hash, SettlementNotice, ViewRejection};
use altcanton_proto::confirmation::{decode_settlement_notice_bytes, decode_verdict_bytes,
    decode_reassignment_envelope_bytes, decode_view_envelope_bytes,
    encode_confirmation_response_bytes};
use altcanton_proto::topology::decode_topology_transaction_bytes;
use altcanton_proto::{Envelope, SequencerClient, SubscribeRequest};
use altcanton_validation::check_submitters;
use altcanton_validation::signature::{notice_hash, sign_response, verdict_hash, verify};
use altcanton_validation::topology::{check_and_fold, SigningKey};
use std::sync::Arc;
use altcanton_view::{apply_topology, rebuild_topology, record_skipped, reassignment_state,
    snapshot_for_subtrees, ApplyOutcome, ParticipantStore};
use std::collections::{BTreeMap, BTreeSet};
use tokio::sync::mpsc::error::TrySendError;
use tokio_stream::{Stream, StreamExt};
use tonic::transport::Channel;
use tracing::Instrument;

/// The apply queue's depth. The 3c outcome broadcast matches it: a smaller channel
/// could lag a waiting request while the apply loop itself is healthy.
pub const QUEUE: usize = 1024;

/// **A domain's stream ended cleanly, and the node stopped** (issue #61). The
/// synchronizer reaps a subscriber that falls behind by dropping its sender, and
/// the gRPC stream then ends with no error, exactly as it does when the
/// synchronizer shuts down in order. This node cannot tell the two apart, and
/// either way it has stopped hearing that domain for good: delivery is
/// live-only, with no catch-up. So the end is an error, and the binary exits
/// non-zero, which a supervisor sees. Before #61 it was `Ok(())`, and a node
/// reaped for lag exited 0.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubscriptionEnded {
    /// The domain whose stream ended.
    pub domain: DomainId,
}

impl std::fmt::Display for SubscriptionEnded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the subscription to domain {} ended; delivery is live-only, so this node has stopped \
            applying it", self.domain)
    }
}

impl std::error::Error for SubscriptionEnded {}

/// What the apply loop reports for one request it settled: the domain that
/// ordered it, its root hash, the sequence its verdict landed at, and what this
/// node did. **The domain is part of the key**, because a root hash names no
/// domain and a waiting client must not take another domain's answer as its own.
/// Last, the participant offset the write took (#260, R10), `None` when nothing was
/// written here.
pub type ReportedOutcome = (DomainId, Hash, u64, ApplyOutcome, Option<i64>);

// `Send + Sync` so callers can spawn the loop onto another task.
type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// Register as a subscriber. **No party declaration** since piece 3 (T7): the
/// parties a node hosts come from the topology ledger. The sequencer registers
/// before it answers, so a message submitted
/// after this returns is delivered. Callers that must not miss a message
/// subscribe with this first, then spawn [`apply_stream`] — waiting a fixed
/// time instead is a race, because delivery is live-only and a message missed
/// is a message gone.
pub async fn subscribe(
    client: &mut SequencerClient<Channel>,
    id: &str,
) -> Result<tonic::Streaming<altcanton_proto::SequencedMessage>, BoxError> {
    Ok(client
        .subscribe(SubscribeRequest { subscriber: id.to_string() })
        .await?
        .into_inner())
}

/// Advance the watermark for a delivered sequence that carried nothing to
/// apply, or stop the node if the store refuses.
///
/// It was delivered; it just held nothing. Left behind, the next sequence reads
/// as a hole and `apply_sequenced` stops the node for a delivery that was never
/// missed. Three arms reach here: an empty delivery, a delivery this node cannot
/// read, and an undecodable payload.
async fn skip(store: &ParticipantStore, id: &str, domain: &DomainId, seq: u64, cursor: Option<&str>,
    record_time: i64) -> Result<(), String>
{
    match record_skipped(store, domain, seq, cursor, Some(record_time)).await {
        Ok(()) => Ok(()),
        Err(e) => {
            tracing::error!(node = %id, %domain, seq, error = ?e, "store error");
            Err(format!("[{id}] store error on domain {domain} at seq {seq}: {e:?}"))
        }
    }
}

/// What one domain gives the apply loop: its mediator's identifier, and where
/// this node's own submits on that domain go.
///
/// **`mediator` is §13's configured identifier**, and it does two jobs: a
/// confirmation response is addressed to it, and a message on this domain whose
/// sender is it is a verdict. **It is a safety check, not a label.** The root
/// hash carries no domain, so the same request is valid on every domain, and
/// what keeps one domain's mediator from settling another's request is that a
/// verdict is honoured only from the mediator of the domain that delivered it
/// (the multi-domain review, section 4.1 and silence 7).
///
/// **`topology_key` is the domain's genesis topology key** (piece 3, T6), the only
/// topology a configuration names. Every topology transaction on this domain
/// must carry the signature of the topology key in force at its sequence, which is
/// this one until a `DomainKey` rotates it (#306, A4a), and since piece 5-2 every
/// verdict and settlement notice too (K11), under the key in force at its request's
/// sequence: a message from the mediator whose signature fails is not the mediator's.
///
/// **`signer` is this node's member key on the domain** (K2). It signs every
/// confirmation response this node sends there.
#[derive(Clone)]
pub struct Route<O> {
    pub mediator: String,
    pub orderer: O,
    pub topology_key: altcanton_model::PublicKey,
    pub signer: Arc<SigningKey>,
}

/// The routes of a node that reads one domain, [`DomainId::DEFAULT`] — every
/// node whose configuration names no domain.
pub fn default_route<O>(mediator: String, orderer: O, topology_key: altcanton_model::PublicKey, signer: Arc<SigningKey>)
    -> BTreeMap<DomainId, Route<O>>
{
    BTreeMap::from([(DomainId::default_domain(),
        Route { mediator, orderer, topology_key, signer })])
}

/// §8's eighth step: a response, through the sequencer, to the mediator.
/// **Addressed, never broadcast** — the mediator acts only on an envelope
/// naming it, for the reason `handle_payload` records.
///
/// **Handed to a task, never awaited here.** An orderer may wait for finality
/// before it answers, and the apply worker is the node's only applier: awaited
/// inline, one response holds every later sequence. The drain loop's queue then
/// overruns for a delivery with no cursor, and a delivery with one stops the
/// node once the wait bound passes with no progress. The Solana ordering
/// design, decision 9.
///
/// **Signed here, and every response leaves through here** (piece 5-2, K9), so
/// none goes out unsigned. The signature binds `domain` and this node's id.
fn respond<O>(route: &Route<O>, domain: &DomainId, id: &str, seq: u64,
    response: &altcanton_validation::ConfirmationResponse)
where
    O: Orderer + Clone + Send + Sync + 'static,
{
    let mut response = response.clone();
    sign_response(&route.signer, domain, &mut response);
    let orderer = route.orderer.clone();
    let id = id.to_string();
    let envelopes = vec![Envelope::to(
        vec![route.mediator.clone()],
        encode_confirmation_response_bytes(&response),
    )];
    tokio::spawn(
        async move {
            if let Err(e) = orderer.submit(id.clone(), envelopes).await {
                tracing::error!(node = %id, seq, error = %e,
                    "the sequencer refused this participant's response");
            }
        }
        .in_current_span(),
    );
}

/// Drain already-registered subscriptions, one per domain, and apply each
/// message in its domain's order.
///
/// **One worker serves every stream.** Each stream is drained into the one
/// queue, and a single serial task applies from it, so check-then-lock stays
/// free of races across domains without a lock of its own. Two workers would
/// hold two lock registries, and both could lock one contract at once.
///
/// **`routes` names a mediator and an orderer for every domain a stream
/// carries**, and a stream whose domain it does not name is refused before
/// anything is read. **`components` are the wasm components §9's check 3
/// re-interprets against**: the participant's shared registry (issue #315,
/// R10), read afresh for each delivered request, so a package uploaded while
/// the loop runs serves the next request. A node with none rejects every view
/// that needs one. **`orderer` is where this node's own submits go**, because a
/// confirmation response is a submit like any other.
///
/// **Each stream is any stream of deliveries.** The synchronizer's subscription
/// yields `SequencedMessage`s, which convert into deliveries with no cursor, and
/// the Solana ordering design's reader yields deliveries carrying one. An `Err`
/// item stops the loop with that error, whichever source raised it, and so does
/// the end of any one stream: delivery is live-only, so a node that stopped
/// hearing one domain would apply the others while silently falling behind it.
///
/// **The loop never returns `Ok`.** A stream's clean end returns
/// [`SubscriptionEnded`], once the worker has applied what was already queued
/// (issue #61): a reaped subscriber's stream ends exactly so, and a reaped node
/// must not look like one that stopped in order.
///
/// **`queue_wait` bounds how long a delivery with a cursor waits for room in the
/// apply queue** (issue #161). A resumed chain reader pages its backlog faster
/// than the worker applies it, so such a delivery waits rather than overrunning.
/// A pending send frees as soon as one apply finishes, so a wait that outlasts
/// the bound means one apply took that long, and the node stops. A delivery with
/// no cursor never waits and never reads this bound.
///
/// **`topologies` holds each domain's genesis on entry** (piece 3). Before it
/// reads a delivery the loop folds each domain's stored history on top, and
/// from then on it is the only writer: the parties this node hosts on a domain
/// are `parties_of(id, seq)` there, at each delivery's own sequence (T7).
// Args are the loop's own inputs, one per collaborator; grouping them into a
// struct isn't worth it. `builder.rs::record_exercise` draws the same line.
#[allow(clippy::too_many_arguments)]
pub async fn apply_stream<S, M, E, O>(
    streams: Vec<(DomainId, S)>,
    store: ParticipantStore,
    id: String,
    routes: BTreeMap<DomainId, Route<O>>,
    components: impl Into<Packages>,
    outcomes: tokio::sync::broadcast::Sender<ReportedOutcome>,
    queue_wait: std::time::Duration,
    topologies: Topologies,
) -> Result<(), BoxError>
where
    S: Stream<Item = Result<M, E>> + Unpin,
    M: Into<Delivery>,
    E: Into<BoxError>,
    O: Orderer + Clone + Send + Sync + 'static,
{
    apply_stream_feeding(streams, store, id, routes, components.into(), outcomes, queue_wait, topologies, None).await
}

/// A prune's commitment step (#254, design section 6.3), for the apply worker: drop each
/// domain's periods that end at or before its time, and the received commitments with
/// them, and answer on `done`.
pub struct PruneCommitments {
    pub domain_times: Vec<(DomainId, i64)>,
    pub done: tokio::sync::oneshot::Sender<Result<(), String>>,
}

/// The sender a pruning service hands [`PruneCommitments`] to the apply worker on.
pub type PruneControl = tokio::sync::mpsc::Sender<PruneCommitments>;

/// [`apply_stream`], feeding issue #245's automatic assignment: once every
/// domain's topology is rebuilt, [`Feed::Started`](crate::auto_assign::Feed),
/// and after every unassignment it applies, the contract in transit. A send
/// on an unbounded channel, so the loop never waits on the assigner.
#[allow(clippy::too_many_arguments)]
pub async fn apply_stream_feeding<S, M, E, O>(
    streams: Vec<(DomainId, S)>,
    store: ParticipantStore,
    id: String,
    routes: BTreeMap<DomainId, Route<O>>,
    components: impl Into<Packages>,
    outcomes: tokio::sync::broadcast::Sender<ReportedOutcome>,
    queue_wait: std::time::Duration,
    topologies: Topologies,
    assigner: Option<tokio::sync::mpsc::UnboundedSender<crate::auto_assign::Feed>>,
) -> Result<(), BoxError>
where
    S: Stream<Item = Result<M, E>> + Unpin,
    M: Into<Delivery>,
    E: Into<BoxError>,
    O: Orderer + Clone + Send + Sync + 'static,
{
    apply_stream_controlled(streams, store, id, routes, components.into(), outcomes, queue_wait, topologies, assigner,
        None)
        .await
}

/// [`apply_stream_feeding`], with #254's pruning service able to run a prune's commitment
/// step in the worker, between two deliveries.
#[allow(clippy::too_many_arguments)]
pub async fn apply_stream_controlled<S, M, E, O>(
    streams: Vec<(DomainId, S)>,
    store: ParticipantStore,
    id: String,
    routes: BTreeMap<DomainId, Route<O>>,
    components: impl Into<Packages>,
    outcomes: tokio::sync::broadcast::Sender<ReportedOutcome>,
    queue_wait: std::time::Duration,
    topologies: Topologies,
    assigner: Option<tokio::sync::mpsc::UnboundedSender<crate::auto_assign::Feed>>,
    mut control: Option<tokio::sync::mpsc::Receiver<PruneCommitments>>,
) -> Result<(), BoxError>
where
    S: Stream<Item = Result<M, E>> + Unpin,
    M: Into<Delivery>,
    E: Into<BoxError>,
    O: Orderer + Clone + Send + Sync + 'static,
{
    let components: Packages = components.into();
    if streams.is_empty() {
        return Err("the apply loop was given no stream to read".into());
    }
    let mut seen = BTreeSet::new();
    for (domain, _) in &streams {
        if !routes.contains_key(domain) {
            return Err(format!("no mediator or orderer is configured for domain {domain}").into());
        }
        if !seen.insert(domain.clone()) {
            return Err(format!("domain {domain} is read by two streams").into());
        }
    }
    let (tx, mut rx) = tokio::sync::mpsc::channel::<(DomainId, Delivery)>(QUEUE);

    // A spawned task does not inherit the current span, so the worker is
    // instrumented explicitly. The Layer 3 demo runs both participants and the
    // sequencer in one process, and this span is how a reader tells them apart.
    //
    // ERROR, not INFO or WARN. A span's level says when it should be recorded, and a
    // node's identity is significant whenever anything is, so no *level* filter
    // excludes this one. A filter that names targets does: `RUST_LOG=altcanton_sync=debug`
    // disables every target it does not name, this span included. So a span is not
    // a guarantee of identity, which is why every event that has a node in scope
    // carries it as a field, `altcanton-view`'s included.
    //
    // The `node` field on every event below is what actually guarantees the
    // identity. The span is the convenience: a consumer that does not project span
    // fields onto events — a compact formatter, an OTLP exporter — sees only fields.
    //
    // There is no per-sequence span. Every event carries `seq` as a field, and
    // `apply_sequenced` puts the same field on its own events, so the sequence is
    // there without wrapping each message's body in its own future.
    // `parent: None` rather than relying on every caller spawning this future. An
    // async fn's body runs on first poll, so a caller that spawns it is safe today;
    // one that awaits it from inside a span would nest every apply event under that
    // span for the node's whole life. `apply_stream` is public and 3d adds a
    // mediator. `sequencer.rs` carries the same guard for the same reason.
    let node = tracing::error_span!(parent: None, "participant", node = %id);
    // The drain loop below reports the queue overrun and cannot borrow `id`, which
    // moves into the worker.
    let node_id = id.clone();

    // Serial worker: apply in arrival (sequence) order. It returns early only
    // when a store write fails.
    let mut worker = tokio::spawn(
        async move {
            // The worker owns it, and it is not shared: this is one serial
            // task, which is what makes check-then-lock free of races.
            let mut state = ApplyState::new();
            // T10: a restarted node rebuilds each domain's topology from its own
            // store, never from configuration. **In the worker, not before it**,
            // so a store that hangs or fails here meets the same bound and the
            // same report as one that hangs or fails on a delivery.
            for domain in &seen {
                let genesis = topologies.snapshot(domain);
                let rebuilt = rebuild_topology(&store, domain, genesis).await.map_err(|e| {
                    tracing::error!(node = %id, %domain, error = ?e, "store error");
                    format!("[{id}] store error on domain {domain} rebuilding its topology: {e:?}")
                })?;
                tracing::info!(node = %id, %domain, head = ?rebuilt.head(), "topology rebuilt from the store");
                topologies.write().insert(domain.clone(), rebuilt);
                // Everything up to the watermark was read before the restart, so its topology is
                // in the rebuild.
                let applied = store.applied_seq(domain).await.map_err(|e| {
                    tracing::error!(node = %id, %domain, error = ?e, "store error");
                    format!("[{id}] store error on domain {domain} reading its watermark: {e:?}")
                })?;
                if let Ok(applied) = u64::try_from(applied) {
                    topologies.mark_seen(domain, applied);
                }
            }
            // Issue #245: the topologies are folded, so the assigner can judge
            // whom this node may submit for.
            if let Some(a) = &assigner {
                let _ = a.send(crate::auto_assign::Feed::Started);
            }
            // The ACS commitments design, S2: each domain's digests, checked
            // against its active contracts, and the sends owed before a restart.
            let mut commitments = crate::commitment::Commitments::load(&store, &id, &seen, &topologies).await?;
            commitments.resend(&store, &routes).await?;
            loop {
                // #254, design section 6.3: a prune's commitment step runs here, between two
                // deliveries, because this loop owns the periods it drops.
                let next = match control.as_mut() {
                    Some(c) => tokio::select! {
                        biased;
                        Some(step) = c.recv() => {
                            // A failure goes to the caller and the worker carries on: the
                            // periods in memory are already pruned, so the next save writes
                            // them as pruned, and a retried prune runs the step again with
                            // the times its marks record.
                            let result = commitments.prune(&store, &step.domain_times).await;
                            if let Err(e) = &result {
                                tracing::warn!(node = %id, error = %e, "the prune's commitment step failed");
                            }
                            let _ = step.done.send(result);
                            continue;
                        }
                        m = rx.recv() => m,
                    },
                    None => rx.recv().await,
                };
                let Some((domain, Delivery { message: mut msg, cursor, .. })) = next else { break };
                // Every write of the watermark below writes the cursor beside it.
                let cursor = cursor.as_deref();
                let domain = &domain;
                let route = &routes[domain];
                let Route { mediator, topology_key, .. } = route;
                // A2: every delivery is a tick, so the checkpoint its record
                // time closes comes before anything in it is applied.
                commitments.before_delivery(&store, domain, msg.sequence, msg.record_time, &topologies, route)
                    .await?;
                // Piece 3. A delivery carrying topology transactions is folded and
                // stored in one step, and carries nothing else this node reads.
                //
                // **Only a broadcast envelope carries topology here** (#430). An addressed
                // one reaches its recipients alone (§7.1), so the rest of its message must
                // read the same with or without it, or one node drops what the others read.
                // It is discarded with a warning, and the rest of the delivery is read as
                // though it were absent, as Canton's `TopologyTransactionProcessor`
                // (`validateEnvelopes`, `extractTopologyUpdatesWithValidRecipients`, read at
                // `3694e3f` on 2026-12-11) discards a topology broadcast whose recipients lack
                // `AllMembersOfSynchronizer`. Canton accepts that group beside other recipients
                // and explains why (a bcc'd node must not discard what the rest fold); here an
                // envelope is either broadcast (no recipients) or addressed, so the case cannot
                // arise. **Departs:** Canton raises a `TopologyManagerAlarm`; this is a WARN,
                // plus a `Refused` outcome for a caller waiting on it (#315 R3).
                let (topology, addressed): (Vec<_>, Vec<_>) = msg.envelopes.iter()
                    .filter_map(|e| decode_topology_transaction_bytes(&e.payload).ok()
                        .map(|t| (t, e.recipients.is_empty())))
                    .partition(|(_, broadcast)| *broadcast);
                // #315 R3: a caller that ordered one of them learns why it never folded.
                let mut discarded = Vec::with_capacity(addressed.len());
                if !addressed.is_empty() {
                    tracing::warn!(node = %id, %domain, seq = msg.sequence, sender = %msg.sender,
                        addressed = addressed.len(),
                        "discarded the topology transactions of addressed envelopes; \
                         a topology transaction must be broadcast");
                    // Only what the logs say rests on this: no decoder below takes a topology
                    // transaction, and the watermark moves either way. It keeps a message that
                    // carried only addressed topology on the "nothing addressed here" path,
                    // and the `others` count below honest.
                    msg.envelopes.retain(|e| e.recipients.is_empty()
                        || decode_topology_transaction_bytes(&e.payload).is_err());
                    discarded.extend(addressed.into_iter().map(|(signed, _)| (signed.tx,
                        crate::topology::TopologyOutcome::Refused(
                            altcanton_validation::topology::TopologyCheckError::NotBroadcast.to_string()))));
                }
                // **A topology transaction must travel alone** (#315 R1). Any member may
                // order an owner's mapping now, so a message whose broadcast envelopes carry
                // topology beside anything else is refused here as the mediator refuses it
                // (`altcanton_proto::topology::mixes_topology`), and both fold the same. Its
                // other envelopes are read as any delivery's, as the mediator reads them.
                // **Broadcast envelopes only**, because they are the ones every node
                // receives: an addressed envelope reaches its recipients alone (§7.1), so
                // a rule that counted it would fold on one node and refuse on another.
                // The addressed topology envelopes are already gone, above.
                if altcanton_proto::topology::mixes_topology(&msg.envelopes) {
                    tracing::warn!(node = %id, %domain, seq = msg.sequence, sender = %msg.sender,
                        topology = topology.len(),
                        "refused the topology transactions of a message that broadcasts anything else; \
                         a topology transaction must travel alone");
                    msg.envelopes.retain(|e| decode_topology_transaction_bytes(&e.payload).is_err());
                    // #315 R3: a caller that ordered one of them learns why it never folded.
                    discarded.extend(topology.into_iter()
                        .map(|(signed, _)| (signed.tx, crate::topology::TopologyOutcome::Refused(
                            "a topology transaction must travel alone".into()))));
                    topologies.record_outcomes(domain, msg.sequence, std::mem::take(&mut discarded));
                } else if !topology.is_empty() {
                    // Every broadcast envelope of this message is topology, since it mixes
                    // nothing, so every participant reads only the topology. What else this
                    // node holds is addressed and non-topology, and the sender's own to lose:
                    // no participant reads anything else of the delivery. (The mediator still
                    // reads an envelope addressed to it, `mediator::run` after `fold_message`.)
                    let others = msg.envelopes.len() - topology.len();
                    if others > 0 {
                        tracing::warn!(node = %id, %domain, seq = msg.sequence, others,
                            "a delivery mixed topology with addressed envelopes; only the topology is read");
                    }
                    let mut accepted = Vec::new();
                    // #315 R3: every transaction's outcome, recorded once the accepted ones are
                    // stored, for a caller that ordered one.
                    let mut outcomes = std::mem::take(&mut discarded);
                    let mut hosting_changed = BTreeSet::new();
                    {
                        let mut all = topologies.write();
                        let t = all.entry(domain.clone()).or_default();
                        for (signed, broadcast) in topology {
                            match check_and_fold(t, domain, topology_key, msg.sequence, &signed, broadcast) {
                                Ok(()) => {
                                    tracing::info!(node = %id, %domain, seq = msg.sequence,
                                        op = signed.tx.op.as_str(), serial = signed.tx.serial,
                                        mapping = ?signed.tx.mapping, "folded a topology transaction");
                                    if let altcanton_model::topology::Mapping::Hosting { party, .. } = &signed.tx.mapping {
                                        hosting_changed.insert(party.clone());
                                    }
                                    outcomes.push((signed.tx.clone(), crate::topology::TopologyOutcome::Folded));
                                    accepted.push(signed);
                                }
                                // T11: logged, stored nowhere.
                                Err(e) => {
                                    tracing::warn!(node = %id, %domain, seq = msg.sequence,
                                        sender = %msg.sender, op = signed.tx.op.as_str(),
                                        serial = signed.tx.serial, reason = %e,
                                        "refused a topology transaction");
                                    outcomes.push((signed.tx,
                                        crate::topology::TopologyOutcome::Refused(e.to_string())));
                                }
                            }
                        }
                    }
                    // Folded in memory, so this node's chain reader can attribute the next order.
                    topologies.mark_seen(domain, msg.sequence);
                    if !hosting_changed.is_empty() {
                        commitments.mark(&store, domain, msg.sequence).await?;
                    }
                    apply_topology(&store, domain, msg.sequence, &accepted, cursor, Some(msg.record_time)).await
                        .map_err(|e| {
                            tracing::error!(node = %id, %domain, seq = msg.sequence, error = ?e, "store error");
                            format!("[{id}] store error on domain {domain} at seq {}: {e:?}", msg.sequence)
                        })?;
                    // H4: the digests follow every hosting change it folded.
                    commitments.hosting_changes(&store, domain, msg.sequence, msg.record_time,
                        &hosting_changed, &topologies).await?;
                    // **After the store write**, so a caller told "folded" holds a fold that a
                    // restart rebuilds.
                    topologies.record_outcomes(domain, msg.sequence, outcomes);
                    continue;
                }
                if !discarded.is_empty() {
                    topologies.record_outcomes(domain, msg.sequence, discarded);
                }
                topologies.mark_seen(domain, msg.sequence);
                // T7: the parties this node hosts here, as of this sequence.
                // Piece 6: every one it hosts, and the ones it answers for.
                let hosted: BTreeSet<PartyId> = topologies.parties_of(domain, &id, msg.sequence);
                let confirming: BTreeSet<PartyId> =
                    topologies.confirming_parties_of(domain, &id, msg.sequence);
                // §7.1 delivers every sequence to every subscriber, carrying
                // only that subscriber's envelopes. A subscriber addressed
                // nothing receives an empty list, and the watermark still has
                // to move: `check_watermark` reads a hole as loss this node
                // can never recover, which an empty delivery is not.
                if msg.envelopes.is_empty() {
                    tracing::debug!(node = %id, %domain, seq = msg.sequence, "nothing addressed here");
                    skip(&store, &id, domain, msg.sequence, cursor, msg.record_time).await?;
                    continue;
                }
                // **The sender is the discriminator, and decoding order is
                // not.** A reject verdict with no reason omits `approve` and
                // `reason` under proto3, leaving a 32-byte field 1 and a
                // repeated message at field 4 — the same wire shapes
                // `ViewEnvelope` has at those numbers, so it can decode as
                // one. The mediator submits every verdict under its own
                // configured identifier, and `mediator::run` tells its own
                // traffic apart the same way.
                //
                // **This domain's mediator, and no other.** The root hash
                // carries no domain, so another domain's mediator can name a
                // root pending here; this comparison is what keeps it from
                // settling it. See `Route`.
                let from_mediator = msg.sender == *mediator;
                // #306 A4a: the topology key a verdict or notice for `root` is checked
                // against, the one in force at its request's sequence, which is the key
                // the mediator signed it with. **Read before any envelope is acted on**:
                // the verdict ahead of its notice in one batch removes the `Pending`, and
                // the notice must still be checked at the request's sequence. A root this
                // node holds no request for settles nothing here, so the delivery's own
                // sequence serves it.
                let request_seqs: BTreeMap<altcanton_validation::Hash, u64> = if from_mediator {
                    msg.envelopes.iter()
                        .filter_map(|e| decode_verdict_bytes(&e.payload).map(|v| v.root_hash)
                            .or_else(|_| decode_settlement_notice_bytes(&e.payload).map(|n| n.root_hash)).ok())
                        .filter_map(|r| state.pending(domain, &r).and_then(|p| p.request_seq).map(|s| (r, s)))
                        .collect()
                } else {
                    BTreeMap::new()
                };
                let key_for = |root: &altcanton_validation::Hash| -> altcanton_model::PublicKey {
                    let seq = request_seqs.get(root).copied().unwrap_or(msg.sequence);
                    topologies.read().get(domain).map_or_else(|| topology_key.clone(),
                        |t| t.topology_key(topology_key, seq))
                };
                // **Collected here and acted on after the loop, so a notice
                // cannot pre-empt the verdict beside it.** The mediator sends
                // both in one batch, and a notice handled first would drop the
                // `Pending` this node's own verdict is about to read — it would
                // then write nothing for a transaction it was addressed and
                // audited. Two passes make the order of `msg.envelopes`
                // irrelevant, because `on_verdict` has already taken that root
                // by the time the notice runs.
                let mut notices: Vec<SettlementNotice> = Vec::new();
                // The root this node last marked its own request seen under, so the
                // envelopes of one request write the mark once.
                let mut seen_root = None;
                // Piece 4, N7: the nullifiers this item declared. Both orderings
                // enforce them since 4-3. A list that does not decode declares nothing,
                // so every held consume in the item is then rejected, which is the safe side.
                let declared: Option<Vec<altcanton_validation::Hash>> = Some(
                    altcanton_proto::order::nullifiers_from_wire(&msg.nullifiers).unwrap_or_default());
                for env in &msg.envelopes {
                    if from_mediator {
                        match decode_verdict_bytes(&env.payload) {
                            // Piece 5-2 (K10): the topology key's signature, or this
                            // is not the mediator's verdict. Not applied, and this
                            // node's own client goes on waiting: no outcome is sent.
                            Ok(verdict) if !verify(&key_for(&verdict.root_hash),
                                &verdict_hash(domain, &verdict), &verdict.signature) => {
                                tracing::warn!(node = %id, seq = msg.sequence,
                                    root_hash = %verdict.root_hash,
                                    "a verdict whose signature does not verify against the topology key; not applied");
                            }
                            Ok(verdict) => {
                                tracing::info!(node = %id, seq = msg.sequence,
                                    root_hash = %verdict.root_hash, approve = verdict.approve,
                                    "verdict");
                                let Some(settled) = state.on_verdict(domain, &verdict) else {
                                    // A verdict for a root this node never had
                                    // pending. The watermark still moves below.
                                    tracing::debug!(node = %id, seq = msg.sequence,
                                        root_hash = %verdict.root_hash,
                                        "verdict for a request this node did not answer");
                                    continue;
                                };
                                // One warning per discarded view, naming the
                                // gate it failed. One per transaction would
                                // hide how much of it went.
                                for r in &settled.discarded {
                                    tracing::warn!(node = %id, seq = msg.sequence,
                                        root_hash = %settled.root_hash,
                                        gate = r.code.as_str(), reason = %r.detail,
                                        "discarded a view");
                                }
                                // Piece 6, H9: this node rejected these, the
                                // verdict approved them, and it writes them so
                                // that it holds what its co-hosts hold.
                                for r in &settled.overruled {
                                    tracing::warn!(node = %id, seq = msg.sequence,
                                        root_hash = %settled.root_hash,
                                        gate = r.code.as_str(), reason = %r.detail,
                                        "outvoted; writing a view this node rejected");
                                }
                                // Design section 5. The verdict is addressed and
                                // narrowed per recipient, so a view this node was
                                // sent that the verdict never mentions means the
                                // submitter's party map and the synchronizer's
                                // disagree. **This warning is the only detector
                                // for that class.**
                                for h in &settled.omitted {
                                    tracing::warn!(node = %id, seq = msg.sequence,
                                        root_hash = %settled.root_hash, view_hash = %h,
                                        "the verdict credits this node with no such view; \
                                         the submitter's party map and the synchronizer's \
                                         disagree");
                                }
                                if !settled.tolerated.is_empty() {
                                    // §19 point 5. A kept view consuming a
                                    // contract a discarded view created is
                                    // treated as an input this participant does
                                    // not hold, so `check_consistency_tolerant`
                                    // passes it. Silence here would hide the one
                                    // case where that tolerance stops being a
                                    // partial-view convenience.
                                    tracing::warn!(node = %id, seq = msg.sequence,
                                        root_hash = %settled.root_hash,
                                        contracts = %settled.tolerated.iter()
                                            .map(|c| c.0.as_str())
                                            .collect::<Vec<_>>().join(","),
                                        "applying a view whose input a view this node will \
                                         not write created");
                                }
                                // The offset the write below takes, which the client hears (R10).
                                let mut ledger_offset = None;
                                let outcome = match &settled.rejected {
                                    Some(r) => {
                                        // **`gate` as well as `reason`, and the
                                        // narrowing is why.** A verdict's detail
                                        // is now empty for a recipient that did
                                        // not receive the rejecting view, so a
                                        // line carrying `reason` alone tells
                                        // that operator nothing at all — not
                                        // even that the text was withheld
                                        // rather than absent. The code is
                                        // §7.2's closed set and always travels.
                                        // The `discarded a view` warning above
                                        // already logs both.
                                        tracing::warn!(node = %id, seq = msg.sequence,
                                            root_hash = %settled.root_hash,
                                            gate = r.code.as_str(), reason = %r.detail,
                                            "rejected");
                                        ApplyOutcome::Rejected(r.clone())
                                    }
                                    // **A failed write stops the loop.** The
                                    // node is behind a transaction the network
                                    // committed, and live-only delivery gives it
                                    // no way to catch up. §11.
                                    // Piece 2c: an approved reassignment half.
                                    None if settled.reassignment.is_some() => {
                                        let (env, request_seq) = settled.reassignment
                                            .as_ref().expect("guarded");
                                        let change = crate::commitment::reassignment_change(env, &hosted);
                                        if !change.local.is_empty() {
                                            commitments.mark(&store, domain, msg.sequence).await?;
                                        }
                                        let outcome = altcanton_view::apply_reassignment_with(
                                            &store, domain, msg.sequence, *request_seq,
                                            settled.root_hash, env, cursor, Some(msg.record_time),
                                            settled.meta.hosted.as_ref(),
                                        )
                                        .await
                                        .map(|(o, lo)| { ledger_offset = lo; o })
                                        .map_err(|e| {
                                            tracing::error!(node = %id, seq = msg.sequence,
                                                error = ?e, "store error");
                                            format!("[{}] store error at seq {}: {:?}",
                                                id, msg.sequence, e)
                                        })?;
                                        tracing::info!(node = %id, seq = msg.sequence,
                                            root_hash = %settled.root_hash,
                                            contract = %env.view.contract.contract_id.0,
                                            kind = if env.view.is_unassign() { "unassign" } else { "assign" },
                                            source = %env.view.source, target = %env.view.target,
                                            "applied a reassignment");
                                        // Issue #245: the assigner's fire-time re-read
                                        // decides whether the contract is still in transit.
                                        if let (Some(a), ApplyOutcome::Applied, true) =
                                            (&assigner, &outcome, env.view.is_unassign())
                                        {
                                            let c = &env.view.contract;
                                            let _ = a.send(crate::auto_assign::Feed::Unassigned {
                                                key: crate::auto_assign::Key {
                                                    contract_id: c.contract_id.clone(),
                                                    counter: env.view.counter,
                                                    target: env.view.target.clone(),
                                                },
                                                stakeholders: c.signatories.iter().chain(&c.observers)
                                                    .cloned().collect(),
                                                record_time: Some(msg.record_time),
                                            });
                                        }
                                        // Called whatever the outcome, so a mark is cleared.
                                        let folded = if matches!(outcome, ApplyOutcome::Applied) {
                                            std::slice::from_ref(&change) } else { &[] };
                                        commitments.contract_changes(&store, domain, msg.sequence,
                                            msg.record_time, folded, &topologies).await?;
                                        outcome
                                    }
                                    None => {
                                        // Read before the write: a consumed
                                        // contract's counter and stakeholders
                                        // are the store's until it lands.
                                        let changes = crate::commitment::view_changes(&store, domain,
                                            &settled.subtrees, &hosted).await.map_err(|e| {
                                                tracing::error!(node = %id, seq = msg.sequence,
                                                    error = ?e, "store error");
                                                format!("[{}] store error at seq {}: {:?}", id, msg.sequence, e)
                                            })?;
                                        if changes.iter().any(|c| !c.local.is_empty()) {
                                            commitments.mark(&store, domain, msg.sequence).await?;
                                        }
                                        if settled.meta.uncovered > 0 {
                                            // Every written top ran check 3 here, so its results
                                            // cover it; the write goes ahead without them (#260, R3).
                                            tracing::error!(node = %id, seq = msg.sequence,
                                                tops = settled.meta.uncovered,
                                                "written tops whose exercise results do not cover their nodes");
                                        }
                                        let outcome = altcanton_view::apply_views_with(
                                            &store,
                                            domain,
                                            msg.sequence,
                                            settled.root_hash,
                                            altcanton_view::Evidence {
                                                request_signature: settled.request_signature,
                                                party_signatures: settled.party_signatures,
                                            },
                                            &settled.submitters,
                                            settled.subtrees,
                                            // **Both, or a node that dropped a
                                            // whole top reports `Applied` for a
                                            // strictly partial projection.**
                                            // `PartiallyApplied` already means
                                            // exactly this, and the client acts
                                            // on the outcome rather than on the
                                            // warning above.
                                            settled.discarded.len() + settled.dropped_views,
                                            cursor,
                                            Some(msg.record_time),
                                            settled.meta,
                                        )
                                        .await
                                        .map(|(o, lo)| { ledger_offset = lo; o })
                                        .map_err(|e| {
                                            tracing::error!(node = %id, seq = msg.sequence,
                                                error = ?e, "store error");
                                            format!("[{}] store error at seq {}: {:?}",
                                                id, msg.sequence, e)
                                        })?;
                                        // **The success arm has to speak too.** A
                                        // node that says nothing did nothing, and
                                        // the transaction path this replaced wrote
                                        // one `applied` per sequence. `discarded`
                                        // rather than the outcome's `Debug`: it is
                                        // the number `PartiallyApplied` carries,
                                        // and it stays a JSON number.
                                        tracing::info!(node = %id, seq = msg.sequence,
                                            root_hash = %settled.root_hash,
                                            discarded = settled.discarded.len(),
                                            "applied");
                                        // Called whatever the outcome, so a mark is cleared.
                                        let folded = if matches!(outcome, ApplyOutcome::Applied
                                            | ApplyOutcome::PartiallyApplied { .. }) { &changes[..] } else { &[] };
                                        commitments.contract_changes(&store, domain, msg.sequence,
                                            msg.record_time, folded, &topologies).await?;
                                        outcome
                                    }
                                };
                                let _ = outcomes.send((domain.clone(), settled.root_hash, msg.sequence, outcome, ledger_offset));
                            }
                            // Not a verdict. §7.1's settlement notice is the
                            // other thing the mediator sends, and it is
                            // broadcast rather than addressed. Its `kind` field
                            // is what keeps these two apart:
                            // `a_settlement_notice_does_not_decode_as_a_verdict`
                            // measures both directions.
                            Err(e) => match decode_settlement_notice_bytes(&env.payload) {
                                Ok(notice) if verify(&key_for(&notice.root_hash),
                                    &notice_hash(domain, &notice), &notice.signature) =>
                                    notices.push(notice),
                                Ok(notice) => tracing::warn!(node = %id, seq = msg.sequence,
                                    root_hash = %notice.root_hash,
                                    "a settlement notice whose signature does not verify against the topology key; ignored"),
                                Err(_) => tracing::warn!(node = %id, seq = msg.sequence,
                                    error = ?e, "undecodable verdict"),
                            },
                        }
                        continue;
                    }
                    // Piece 2c. A reassignment envelope first: its `kind`
                    // is what keeps either from decoding as the other, and
                    // `a_reassignment_and_a_view_envelope_never_decode_as_each_other`
                    // measures both directions.
                    // The ACS commitments design, section 4: a commitment's
                    // `kind` keeps it apart from every other payload, as
                    // `a_commitment_and_every_other_payload_never_decode_as_each_other`
                    // measures.
                    if let Ok(c) = altcanton_proto::commitment::decode_acs_commitment_bytes(&env.payload) {
                        commitments.receive(&store, domain, msg.sequence, msg.record_time, &msg.sender,
                            &c, &topologies).await?;
                        continue;
                    }
                    if let Ok(r) = decode_reassignment_envelope_bytes(&env.payload) {
                        let rstate = reassignment_state(&store, &r.view.contract.contract_id)
                            .await
                            .map_err(|e| format!("[{id}] store error at seq {}: {e:?}", msg.sequence))?;
                        let answered = state.on_reassignment(&id, domain, msg.sequence,
                            &msg.sender, topologies.seen(&r.view.target), &topologies.read(), &r, &confirming, &rstate,
                            declared.as_deref());
                        tracing::info!(node = %id, seq = msg.sequence,
                            contract = %r.view.contract.contract_id.0,
                            kind = if r.view.is_unassign() { "unassign" } else { "assign" },
                            source = %r.view.source, target = %r.view.target,
                            answered = answered.is_some(), "reassignment request");
                        if let Some(response) = answered {
                            respond(route, domain, &id, msg.sequence, &response);
                        }
                        continue;
                    }
                    let decoded = match decode_view_envelope_bytes(&env.payload) {
                        Ok(v) => v,
                        // The sender's fault, and this node cannot repair it.
                        // §7.1 addresses envelopes, so this node cannot even
                        // assume another subscriber received the same bytes.
                        Err(e) => {
                            tracing::warn!(node = %id, seq = msg.sequence, error = ?e,
                                "undecodable payload");
                            continue;
                        }
                    };
                    // The ledger time design, T4b: this node's own request was
                    // sequenced, whatever becomes of it, so its deduplication record
                    // can never be settled as one no orderer sequenced. Written before
                    // anything below can refuse it, and before the watermark passes
                    // this sequence. Every request reaches its sender, which hosts
                    // every submitter, and a submitter is an informee of its root.
                    if msg.sender == id && seen_root != Some(decoded.root_hash) {
                        altcanton_view::dedup::record_seen(&store.inner, domain.as_str(),
                            &decoded.root_hash.0, msg.sequence).await.map_err(|e| {
                                tracing::error!(node = %id, seq = msg.sequence, error = ?e, "store error");
                                format!("[{id}] store error at seq {}: {e:?}", msg.sequence)
                            })?;
                        seen_root = Some(decoded.root_hash);
                    }
                    // Piece 5-2, check 0 (K10): the request's signature against
                    // its sender's member key, and the sender hosting every
                    // submitter, at the request's own sequence. A failure refuses
                    // every view and records nothing, as a duplicate root does.
                    let authenticated = check_submitters(&decoded, &msg.sender, domain,
                        &topologies.snapshot(domain), msg.sequence);
                    if let Err(r) = authenticated {
                        tracing::warn!(node = %id, seq = msg.sequence, sender = %msg.sender,
                            root_hash = %decoded.root_hash, gate = r.code.as_str(), reason = %r.detail,
                            "refused a request");
                        if let Some(response) = refusal(&id, &decoded, &confirming, &r) {
                            respond(route, domain, &id, msg.sequence, &response);
                        }
                        // Piece 5-3: this node's own request, refused here, records
                        // no Pending, so no verdict would ever report it. Its client
                        // hears the refusal now. A party key rotated between
                        // `Prepare` and the order is the honest way to get here.
                        if msg.sender == id {
                            let _ = outcomes.send((domain.clone(), decoded.root_hash, msg.sequence,
                                ApplyOutcome::Rejected(r), None));
                        }
                        continue;
                    }
                    // The subtrees this envelope references, prefetched. §9's
                    // checks read a `&dyn LedgerStore`, and `SnapshotStore` is
                    // what implements it. A top that does not reassemble
                    // contributes nothing here and `validate_envelope` rejects
                    // it under `reassembly`.
                    let subtrees: Vec<altcanton_model::transaction::Action> =
                        decoded.tops.iter().filter_map(|t| t.view.subtree().ok()).collect();
                    // **`map_err`, not `?`.** The worker's error type is
                    // `String` and no `From<StoreError> for String` exists, so
                    // a bare `?` on a `Result<_, StoreError>` does not compile.
                    let snapshot = snapshot_for_subtrees(&store, &subtrees)
                        .await
                        .map_err(|e| format!("[{id}] store error at seq {}: {e:?}", msg.sequence))?;
                    // Code identity C4(b): a create in this request runs the build its
                    // sender vetted last for the module, as of the request's sequence, so
                    // this node re-derives the same package the sender recorded.
                    let topology = topologies.snapshot(domain);
                    let interp = confirmer_interpreter(&components, &topology, &id, &msg.sender,
                            msg.sequence, decoded.ledger_time);
                    // This node's own copies, for the input check (issue #71). Not
                    // the interpreter's reader, which reads the view's inputs alone.
                    let own = altcanton_execution::store_reader::StoreReader::new(
                        std::sync::Arc::new(store.inner.clone()));
                    // Piece 6, H10: each confirming party's threshold and hosts at
                    // this request's sequence, which the verdict audit reads.
                    let rules = {
                        let maps = topologies.read();
                        let topo = maps.get(domain);
                        decoded.tops.iter()
                            .flat_map(|t| crate::confirm::views_in_order(&t.view))
                            .flat_map(|v| v.informees.iter())
                            .filter(|i| i.role == altcanton_validation::Role::Confirming)
                            .map(|i| (i.party.clone(), topo.map(|t| VoteRule::of(t, &i.party, msg.sequence))
                                .unwrap_or_else(|| VoteRule::of(&altcanton_model::Topology::genesis(), &i.party, 0))))
                            .collect()
                    };
                    let hosted = Hosted { all: hosted.clone(), confirming: confirming.clone(), rules };
                    let answered = state
                        .on_envelope(&id, domain, &decoded, &interp, &own, &hosted, &snapshot,
                            declared.as_deref(), Some(crate::confirm::Ordered { topology: &topology,
                                sequence: msg.sequence, record_time: msg.record_time }))
                        .await
                        .map_err(|e| format!("[{id}] store error at seq {}: {e:?}",
                            msg.sequence))?;
                    if let Some(response) = answered {
                        respond(route, domain, &id, msg.sequence, &response);
                    }
                }
                // §7.1's settlement notice, after every verdict in this batch.
                // A root this node was addressed a verdict for is gone already,
                // so this reaches only the entries nothing else will settle.
                for notice in notices {
                    if !state.on_settlement_notice(domain, &notice) { continue; }
                    // Issue #117. This node held a request the mediator
                    // addressed no verdict to, which means the submitter's
                    // party map and the synchronizer's disagree about a party.
                    // The locks are released and nothing is written: it holds
                    // no verdict it audited.
                    tracing::warn!(node = %id, seq = msg.sequence,
                        root_hash = %notice.root_hash,
                        rejected = notice.rejected.is_some(),
                        "released a request this node was sent but the mediator did not \
                         address; the submitter's party map and the synchronizer's disagree");
                    // **And it answers its own client.** `wait_for_outcome` has
                    // no timeout, so a submitting node that reported nothing
                    // here would hang that RPC for ever. `Skipped` rather than
                    // `Applied` on an approve: this node wrote nothing, because
                    // it holds no verdict it audited.
                    // **The detail says whose rejection this is.** The code is
                    // the network's, off the notice; the detail must not read
                    // as if this node judged the transaction, or an operator
                    // pairs a gate like `contract_id` with a sentence about
                    // addressing and learns nothing from either.
                    let outcome = match notice.rejected {
                        Some(code) => ApplyOutcome::Rejected(ViewRejection::new(code,
                            "the network rejected this transaction under this code; \
                             this node was addressed no verdict and wrote nothing")),
                        None => ApplyOutcome::Skipped,
                    };
                    let _ = outcomes.send((domain.clone(), notice.root_hash, msg.sequence, outcome, None));
                }
                // **The watermark moves for every delivered sequence, and this
                // is the line that does it.** A confirmation request neither
                // applies nor skips on its own, so without this the next
                // delivery reads as a hole and `check_watermark` stops the
                // node. A verdict moves it through `apply_views` instead, and
                // `record_skipped` answers `AlreadyPassed` for that sequence,
                // so this line is idempotent behind it.
                skip(&store, &id, domain, msg.sequence, cursor, msg.record_time).await?;
            }
            // Annotated: every `?` above yields `String`, and nothing else now
            // pins the worker's error type. The broadcast arm that used to
            // `return Err(format!(...))` is gone with the transaction path.
            Ok::<(), String>(())
        }
        .instrument(node.clone()),
    );

    // Every stream into one, each item tagged with its domain. **Each stream
    // ends with an explicit `None`**, because `StreamMap` drops a finished
    // stream in silence and yields its own `None` only once every stream has
    // finished. One domain going quiet must stop the node, not leave it
    // applying the others.
    let mut merged = tokio_stream::StreamMap::new();
    for (domain, stream) in streams {
        merged.insert(domain, stream.map(Some).chain(tokio_stream::once(None)));
    }

    // Drain the streams promptly. Watch the worker at the same time, so a failed
    // apply stops the node now instead of waiting for the next message to arrive.
    // `ended` names the domain whose stream ended, which is how the loop stops.
    let mut ended: Option<DomainId> = None;
    loop {
        tokio::select! {
            // Two ways this subscription ends, and they are different events.
            // A transport fault answers `Err`. A dropped subscriber answers `Ok(None)`
            // instead: the sequencer drops its `Subscriber`'s sender, the
            // `ReceiverStream` behind the gRPC service yields `None`, and the stream
            // ends cleanly. Dropping is the common one, so the arm below matters more
            // than this one.
            //
            // Neither may be silent. The participant binary surfaces an `Err` through
            // `main`, but the demo drops these join handles and never awaits them, so
            // a node would die showing only a lower witnessed count.
            //
            // The end marker above turns a stream's end into `Some((domain, None))`,
            // and the merged stream's own `None` cannot arrive before one of those.
            incoming = merged.next() => match incoming {
                Some((domain, Some(item))) => {
                    let msg = item.map_err(Into::<BoxError>::into).inspect_err(|e| {
                        tracing::error!(parent: &node, node = %node_id, %domain, error = %e,
                            "subscription failed");
                    })?;
                    let delivery: (DomainId, Delivery) = (domain, msg.into());
                    // **A message stamped with another domain stops the node**, per the
                    // Solana ordering design's decision 3: every fault stops it. It means
                    // this stream was pointed at the wrong synchronizer, and applying
                    // its sequences would move this domain's watermark with another's
                    // numbers. **This has teeth on the gRPC path only**: the chain
                    // reader stamps its own configured domain, and there the counter's
                    // derivation from the relay key is the real guard.
                    if delivery.1.message.domain != delivery.0.as_str() {
                        tracing::error!(parent: &node, node = %node_id, domain = %delivery.0,
                            stamped = %delivery.1.message.domain, seq = delivery.1.message.sequence,
                            "a message from another domain");
                        return Err(format!(
                            "the stream for domain {} delivered a message stamped with domain {:?}",
                            delivery.0, delivery.1.message.domain).into());
                    }
                    // **A cursor means this delivery can wait** (issue #161). The
                    // chain reader resumes from finalized history, and nothing
                    // upstream of it drops a slow consumer, so the wait reaches its
                    // RPC paging, which is where it belongs.
                    if delivery.1.cursor.is_some() {
                        match tokio::time::timeout(queue_wait, tx.send(delivery)).await {
                            Ok(Ok(())) => {}
                            // The worker is gone; await it below for the real cause.
                            Ok(Err(_)) => break,
                            Err(_) => {
                                tracing::error!(parent: &node, node = %node_id,
                                    wait_ms = queue_wait.as_millis() as u64,
                                    "the apply worker made no progress");
                                return Err(format!(
                                    "participant apply worker made no progress within {queue_wait:?}").into());
                            }
                        }
                        continue;
                    }
                    match tx.try_send(delivery) {
                        Ok(()) => {}
                        // The synchronizer's live stream must drain promptly,
                        // because §7 drops a subscriber whose channel is full, so a
                        // full queue is an error rather than silent loss. `parent:
                        // &node` attaches the event to the span explicitly: only the
                        // worker's future was instrumented, and this drain loop is
                        // not inside it.
                        Err(TrySendError::Full(_)) => {
                            tracing::error!(parent: &node, node = %node_id, "apply queue overrun");
                            return Err("participant apply queue overrun".into());
                        }
                        // The worker is gone; await it below for the real cause.
                        Err(TrySendError::Closed(_)) => break,
                    }
                }
                // Delivery is live-only, so this node now applies nothing more,
                // whatever the sequencer keeps ordering. An orderly sequencer
                // shutdown ends here too, and this participant cannot tell the two
                // apart: the sequencer knows which it was — `reason=full` against
                // `reason=closed` — but that fact is in the other process.
                //
                // **Either way the node stops with an error** (issue #61), so a node
                // reaped for lag no longer exits 0 and a supervisor sees it. ERROR,
                // as every other event that stops the node. The worker still applies
                // what is already queued, below, and a worker error outranks this one.
                Some((domain, None)) => {
                    tracing::error!(parent: &node, node = %node_id, %domain, "subscription ended");
                    ended = Some(domain);
                    break;
                }
                // Unreachable: each stream's end marker arrives first, and its arm
                // above breaks. Kept an error rather than a clean end all the same.
                None => break,
            },
            finished = &mut worker => {
                finished?.map_err(|e| -> BoxError { e.into() })?;
                // Unreachable: the worker ends `Ok` only once `tx` drops, and this
                // loop holds it. Still not a clean end (issue #61).
                return Err("the apply worker stopped while every stream was live".into());
            }
        }
    }

    drop(tx);
    worker.await?.map_err(|e| -> BoxError { e.into() })?;
    match ended {
        Some(domain) => Err(Box::new(SubscriptionEnded { domain })),
        // The other breaks are the queue's `Closed` arms, whose worker has gone,
        // and a gone worker returned an error, which `?` above already raised: it
        // ends `Ok` only once `tx` drops. So this arm is unreachable, and still not
        // a clean end.
        None => Err("the apply loop stopped with no stream ended and no worker error".into()),
    }
}

/// The interpreter a confirmer re-runs a request from `sender` with, at the request's sequence
/// `seq`: a create runs the build the sender vetted last for its module (C4(b): a create runs the
/// sender's choice), and every package runs at the version **this node** vetted it at, never the
/// sender's or another member's (#315 R16). The fold pins a package's module and version per
/// participant since P1, so another member's claim binds only that member; `with_package_versions`
/// comes after `with_vetted`, so this node's version wins wherever the two differ. The ledger time
/// design, L2: every view re-runs at the time the submitter chose, which the root hash binds and
/// check 1 verifies. The apply loop calls this and nothing else, so `tests/topology_apply.rs`
/// drives the interpreter the loop builds. **It runs on the registry in place when the request is
/// interpreted** (issue #315, R10), so a package uploaded since is there, and one uploaded while it
/// runs is not.
pub fn confirmer_interpreter(packages: &Packages, topology: &altcanton_model::Topology,
    node: &str, sender: &str, seq: u64, ledger_time: i64) -> Interpreter
{
    Interpreter::with_registry(packages.current())
        .with_vetted(topology.vetted_builds(sender, seq))
        .with_package_versions(topology.package_versions(node, seq))
        .with_ledger_time(ledger_time)
}
