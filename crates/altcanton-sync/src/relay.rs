//! The relay of the Solana ordering design, as a gRPC service.
//!
//! **The relay proves it holds a batch before the batch can be ordered.** `Store` writes the
//! batch to disk and only then signs `root ‖ submitter ‖ not_after`, the receipt the ordering
//! program demands. A member that later cannot fetch an ordered batch therefore knows the fault is
//! the relay's.
//!
//! **A receipt expires** (issue #128's design, D1 and §4.2). The program refuses an order stamped
//! after `not_after`, and the relay records each root's latest deadline durably, in
//! `<root>.until`, before it signs. Once the chain's record time passes that deadline, every
//! sequence that will ever name the root has been ordered, which is what lets a later piece
//! delete a batch nobody ordered.
//!
//! **The member list is the topology ledger's, as of the batch's own topology sequence** (piece
//! 3, T8). A store is refused as `FailedPrecondition` until this synchronizer has folded that far, and a
//! fetch rebuilds the batch at the sequence its stored request names.
//!
//! **Anyone may read a batch's broadcast leaf.** A node admitted after a batch was ordered has to
//! read the topology transactions in it to learn it was admitted, and those are broadcasts. A
//! member at the batch's sequence, proving its key, also receives its own leaf.
//!
//! **A batch no order named is deleted once its deadline has passed on the chain** (issue #128's
//! design, D3 and §4.3, part R2). [`Orphans`] learns from this synchronizer's own chain reader which
//! roots were ordered and how far record time has moved. A root none named, whose recorded
//! deadline that record time has passed, can never be named, because the program refuses an order
//! stamped after the deadline and record time never goes back.
//!
//! **A member acknowledges how far it has read** (issue #128's design, D4, part R3). It signs
//! `next`, "I will never need my own leaf of a sequence below this", bound to this domain's
//! counter, and the relay keeps the largest `next` per member in `<batch-dir>/acks`.
//!
//! **An ordered batch behind the prune point is compacted to its broadcast leaf** (D5 to D7, part
//! R4). The prune point is the earliest `next` any counted member has acknowledged, forced forward
//! once batches are older than the retention period in record time, but never into the last
//! `min_sequences` sequences ([`prune_point`]). A compacted batch serves its broadcast leaf to
//! anyone, which is all a reader from genesis needs, and answers a member that asks for its own
//! leaf with `pruned`. Nothing is deleted outright: a reader from genesis needs the broadcasts
//! until a new node can start from a topology snapshot (#331).
//!
//! **Every file operation runs on tokio's blocking pool.** `sync_all` is `F_FULLFSYNC` on macOS,
//! and the synchronizer's sequencer and mediator share this runtime.

use altcanton_chain::relay::{self, MemberView};
use altcanton_proto::relay_proto::relay_server::Relay;
use altcanton_proto::relay_proto::{AcknowledgeRequest, AcknowledgeResponse, CompactedBatch, FetchRequest,
    FetchResponse, StoreRequest, StoreResponse, StoredAcknowledgements};
use altcanton_validation::batch::{Batch, BatchError, Members, BROADCAST};
use std::time::Duration;
use altcanton_validation::Hash;
use prost::Message;
use solana_keypair::Keypair;
use solana_signer::Signer;
use altcanton_chain::Delivery;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tonic::{Request, Response, Status};

use crate::sequencer::SYNCHRONIZER;

pub struct RelayService {
    keypair: Arc<Keypair>,
    members: MemberView,
    dir: PathBuf,
    receipt_ttl: Duration,
    observed: ObservedRecordTime,
    orphans: Arc<Orphans>,
    acks: Arc<Acknowledgements>,
}

/// How many locks the roots are spread over. A root's lock is chosen by its first byte.
const STRIPES: usize = 64;

/// **Serializes everything one root's files go through in this process**: a store's write of the
/// batch and the raise of its deadline, and a sweep's re-read of that deadline and its delete
/// (issue #128's design, §4.4 item 3). Without it a store could find the batch present, a sweep
/// delete it, and the store then sign a receipt for a batch that is gone; and two raises could both
/// read the old deadline and the earlier one land last. Striped, so different roots rarely wait on
/// each other's fsyncs; process-wide, so two services over one directory, which only tests build,
/// share it too.
static ROOT_LOCKS: [Mutex<()>; STRIPES] = [const { Mutex::new(()) }; STRIPES];

fn root_lock(root: &str) -> std::sync::MutexGuard<'static, ()> {
    // A root's text is its hex, so its first two characters are its first byte.
    let stripe = u8::from_str_radix(root.get(..2).unwrap_or("00"), 16).unwrap_or(0) as usize % STRIPES;
    ROOT_LOCKS[stripe].lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// `--receipt-ttl-ms`'s default (issue #128's design, Q2): twice a public cluster's blockhash
/// lifetime, about 60 s, so an honest submitter's order lands or expires well before its receipt.
pub const DEFAULT_RECEIPT_TTL: Duration = Duration::from_millis(120_000);

/// **The latest record time this synchronizer's chain reader has delivered**, which the relay
/// reads when it picks a receipt's deadline. Shared, because the reader and the relay run as
/// separate tasks.
#[derive(Clone, Debug, Default)]
pub struct ObservedRecordTime(Arc<AtomicI64>);

impl ObservedRecordTime {
    /// Record time never goes back (L1), and neither does this. Release and acquire, so a sweep
    /// that reads a time also sees every ordered mark [`Orphans::ordered`] made before it.
    pub fn observe(&self, record_time: i64) { self.0.fetch_max(record_time, Ordering::Release); }
    pub fn get(&self) -> i64 { self.0.load(Ordering::Acquire) }
}

impl RelayService {
    /// `dir` must exist. The service writes one file per root into it, and one deadline file per
    /// root beside it. Receipts last [`DEFAULT_RECEIPT_TTL`] until [`RelayService::with_receipt_ttl`]
    /// says otherwise.
    pub fn new(keypair: Arc<Keypair>, members: MemberView, dir: PathBuf) -> RelayService {
        let orphans = Arc::new(Orphans::new(dir.clone()));
        let acks = Arc::new(Acknowledgements::new(dir.clone()));
        RelayService { keypair, members, dir, receipt_ttl: DEFAULT_RECEIPT_TTL,
            observed: ObservedRecordTime::default(), orphans, acks }
    }

    /// `--receipt-ttl-ms`.
    pub fn with_receipt_ttl(mut self, receipt_ttl: Duration) -> RelayService {
        self.receipt_ttl = receipt_ttl;
        self
    }

    /// The chain reader's latest record time, which every deadline stays ahead of, and which the
    /// orphan sweep compares deadlines with.
    pub fn with_observed(mut self, observed: ObservedRecordTime) -> RelayService {
        self.orphans = Arc::new(Orphans { observed: observed.clone(), ..Orphans::new(self.dir.clone()) });
        self.observed = observed;
        self
    }

    /// The tracker this synchronizer's chain reader feeds through [`track`], and sweeps.
    pub fn orphans(&self) -> Arc<Orphans> { self.orphans.clone() }

    /// Every member's acknowledged `next`, which the prune point reads.
    pub fn acknowledgements(&self) -> Arc<Acknowledgements> { self.acks.clone() }

    /// **Give every batch that has no deadline file one**, `receipt_ttl` from now, and return how
    /// many it gave. Such a batch was stored before receipts carried a deadline (issue #128's
    /// design, §4.2). That is sound only once the ordering program refuses the old 64-byte receipt,
    /// which the program this version is built against does, so a synchronizer calls this once at
    /// start, before it serves. It runs on the blocking pool, like every other file operation here.
    ///
    /// **A deadline file that cannot be read is left alone**, logged at ERROR: overwriting it could
    /// lower a real deadline, and leaving it keeps the batch undeletable, which is the safe side.
    pub async fn adopt_undated(&self) -> std::io::Result<usize> {
        let not_after = deadline(self.receipt_ttl, self.observed.get());
        let dir = self.dir.clone();
        let adopted = tokio::task::spawn_blocking(move || -> std::io::Result<usize> {
            let mut adopted = 0usize;
            for entry in std::fs::read_dir(&dir)? {
                let path = entry?.path();
                let Some(root) = path.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(".batch"))
                else { continue };
                let _held = root_lock(root);
                match read_deadline(&dir, root) {
                    Ok(Some(_)) => {}
                    Ok(None) => {
                        write_deadline(&dir, root, not_after)?;
                        adopted += 1;
                    }
                    Err(e) => tracing::error!(node = SYNCHRONIZER, root, error = %e,
                        "a batch's deadline file cannot be read; leaving it, so the batch is never deleted"),
                }
            }
            Ok(adopted)
        }).await.map_err(std::io::Error::other)??;
        if adopted > 0 {
            tracing::info!(node = SYNCHRONIZER, adopted, not_after,
                "the relay gave batches stored without a deadline one");
        }
        Ok(adopted)
    }

    /// The member list at `seq`, waiting briefly for this synchronizer to fold that far.
    /// `FailedPrecondition` otherwise, which a submitter retries. **Not `Unavailable`**, which is
    /// what tonic answers for a relay nobody can reach, and which a submitter must not retry.
    async fn members_at(&self, seq: u64) -> Result<relay::MemberKeys, Status> {
        self.members.wait(seq, FOLD_WAIT).await.map_err(Status::failed_precondition)
    }
}

/// How long a store or a fetch waits for this synchronizer's topology to reach the batch's
/// sequence before it answers `FailedPrecondition`. Short: the caller retries, and a handler holding a
/// request open for longer only delays that.
const FOLD_WAIT: Duration = Duration::from_millis(500);

fn path_of(dir: &Path, root: &Hash) -> PathBuf { dir.join(format!("{root}.batch")) }

/// Where a batch compacted behind the prune point lives.
fn compact_path_of(dir: &Path, root: &Hash) -> PathBuf { dir.join(format!("{root}.compact")) }

/// Microseconds since the Unix epoch, as the chain stamps record time.
fn now_micros() -> i64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .expect("the clock is after 1970");
    i64::try_from(now.as_micros()).expect("the clock fits in i64 microseconds")
}

/// **A receipt's deadline: `receipt_ttl` past the later of this host's clock and the chain's
/// latest record time.** The chain's term is what keeps a relay whose clock runs behind the
/// cluster from signing a receipt already expired, and it is what a later sweep compares with,
/// so a fresh deadline is always ahead of anything that sweep has seen (issue #128's design,
/// §4.4, item 3).
fn deadline(receipt_ttl: Duration, observed: i64) -> i64 {
    let ttl = i64::try_from(receipt_ttl.as_micros()).unwrap_or(i64::MAX);
    now_micros().max(observed).saturating_add(ttl)
}

/// A root's deadline file: its latest receipt's `not_after`, eight little-endian bytes.
fn read_deadline(dir: &Path, root: &str) -> std::io::Result<Option<i64>> {
    match std::fs::read(dir.join(format!("{root}.until"))) {
        Ok(bytes) => Ok(Some(i64::from_le_bytes(bytes.as_slice().try_into().map_err(|_|
            std::io::Error::new(std::io::ErrorKind::InvalidData, format!("{root}.until is not eight bytes")))?))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Written as `persist` writes a batch: a temporary name, `sync_all`, a rename, a directory sync.
fn write_deadline(dir: &Path, root: &str, not_after: i64) -> std::io::Result<()> {
    write_durably(dir, &dir.join(format!("{root}.until")), &format!("{root}.until"), &not_after.to_le_bytes())
}

/// **Raise a root's deadline, never lower it**, before a receipt with `not_after` is signed. Two
/// receipts for one root, from two members or one retrying, leave the later deadline, because the
/// relay must hold the batch until the last of them expires. The caller holds the root's lock.
fn raise_deadline(dir: &Path, root: &Hash, not_after: i64) -> std::io::Result<()> {
    let name = root.to_string();
    match read_deadline(dir, &name)? {
        Some(held) if held >= not_after => Ok(()),
        _ => write_deadline(dir, &name, not_after),
    }
}

/// Claim `dir` for this process's relay, and hold the claim for as long as the returned file is
/// open (issue #128's design, §4.4 item 1). **A second relay over one directory would delete the
/// first's batches**, because each sweeps by what its own reader saw, so it refuses to start.
pub fn claim_dir(dir: &Path) -> std::io::Result<std::fs::File> {
    let file = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(dir.join("LOCK"))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(std::fs::TryLockError::WouldBlock) => Err(std::io::Error::new(std::io::ErrorKind::WouldBlock,
            format!("another relay holds the batch directory {}", dir.display()))),
        Err(std::fs::TryLockError::Error(e)) => Err(e),
    }
}

/// Write `bytes` under `path` through a temporary file unique to this write, syncing the file and
/// then the directory, and removing the temporary file on any failure.
fn write_durably(dir: &Path, path: &Path, stem: &str, bytes: &[u8]) -> std::io::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let tmp = dir.join(format!("{stem}.{}.{}.tmp", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    // Written through a closure so one arm removes the temporary file on every failure after it
    // exists. A name unique per write is never reused, so a leak here would grow the directory.
    let write = |tmp: &Path| -> std::io::Result<()> {
        let mut file = std::fs::File::create(tmp)?;
        std::io::Write::write_all(&mut file, bytes)?;
        file.sync_all()?;
        std::fs::rename(tmp, path)?;
        sync_dir(dir)
    };
    write(&tmp).inspect_err(|_| { let _ = std::fs::remove_file(&tmp); })
}

/// `--retention-ms`'s default (issue #128's design, Q5): 30 days of record time, Canton's Super
/// Validator `retentionPeriod`.
pub const DEFAULT_RETENTION: Duration = Duration::from_secs(30 * 24 * 3_600);

/// `--retention-min-sequences`'s default (Q8): a domain-wide outage force-compacts nothing among
/// the last 100 000 sequences.
pub const DEFAULT_RETENTION_MIN_SEQUENCES: u64 = 100_000;

/// When the relay may compact a batch nobody acknowledged (D6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Retention {
    /// A batch older than this in record time may be compacted without every acknowledgement.
    pub period: Duration,
    /// The last this many sequences are never force-compacted.
    pub min_sequences: u64,
}

impl Default for Retention {
    fn default() -> Retention {
        Retention { period: DEFAULT_RETENTION, min_sequences: DEFAULT_RETENTION_MIN_SEQUENCES }
    }
}

/// What [`prune_point`] reads.
pub struct PruneView<'a> {
    /// Every member's latest membership: the sequence it took effect from, and its removal's.
    pub spans: &'a BTreeMap<String, (u64, Option<u64>)>,
    /// Every member's largest acknowledged `next`.
    pub acks: &'a BTreeMap<String, u64>,
    /// The mediator, which acknowledges nothing: its position is the reader's.
    pub mediator: &'a str,
    /// The record time of every delivered sequence, from 0.
    pub record_times: &'a [i64],
    /// How many sequences the topology in `spans` has folded. **The point never passes it**: a
    /// member admitted in a sequence the mediator has not folded yet is missing from `spans`, and
    /// the reader can run ahead of the mediator by its whole inbox.
    pub folded: u64,
    /// The counter's next sequence when the reader started. Until the reader has delivered that
    /// many, nothing is forced: a restart alone must never force anything.
    pub live_head: u64,
}

/// The prune point, and its two terms.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PrunePoint {
    /// No sequence below this needs its batch whole.
    pub point: u64,
    /// The earliest `next` among the counted members.
    pub acknowledged: u64,
    /// How far the retention period forces it, 0 when nothing is forced.
    pub forced: u64,
}

/// **`P = max(min over counted members of next, F)`**, capped at what the reader has delivered
/// and at what the topology has folded (issue #128's design, §5.2 and §5.4).
///
/// **Who counts.** Every current member, at `max(acknowledged, admitted)`: it has no leaf in a
/// batch built before its admission, so a member admitted late, or admitted again, holds nothing
/// back below it. A removed member counts the same way until that value reaches its removal,
/// because a batch built at an older topology may still carry its leaf. The mediator counts at the
/// reader's position, which it shares.
///
/// **`F`** is the first sequence whose record time is at least the latest record time less the
/// retention period, but never past the last `min_sequences`, and 0 until the reader has caught
/// up. Record time stands still while nothing is ordered, so an idle domain forces nothing more.
pub fn prune_point(view: &PruneView, retention: Retention) -> PrunePoint {
    let read = view.record_times.len() as u64;
    let acknowledged = view.spans.iter()
        .filter_map(|(id, &(admitted, removed))| {
            if id == view.mediator { return Some(read); }
            let next = view.acks.get(id).copied().unwrap_or(0).max(admitted);
            match removed {
                Some(r) if next >= r => None,
                _ => Some(next),
            }
        })
        .min()
        .unwrap_or(read);
    let caught_up = read >= view.live_head;
    let forced = match view.record_times.last() {
        Some(&latest) if caught_up => {
            let period = i64::try_from(retention.period.as_micros()).unwrap_or(i64::MAX);
            let bound = latest.saturating_sub(period);
            let old = view.record_times.partition_point(|t| *t < bound) as u64;
            old.min(read.saturating_sub(retention.min_sequences))
        }
        _ => 0,
    };
    PrunePoint { point: acknowledged.max(forced).min(read).min(view.folded), acknowledged, forced }
}


/// `--pruning-interval-ms`'s default (issue #128's design, Q5): how often a chain domain sweeps its
/// relay's orphans, Canton's Super Validator `pruningInterval`.
pub const DEFAULT_PRUNING_INTERVAL: Duration = Duration::from_secs(3_600);

/// **Which stored batches no order has named, and which roots the chain has ordered** (issue
/// #128's design, §4.3). The synchronizer's own chain reader feeds it through [`track`]. What keeps
/// an unordered-looking root safe is its deadline: a sweep deletes only past it, and the program
/// stamps no order of the root after it, so every such order was delivered and marked first.
///
/// **The ordered set is every root the reader has delivered**, held in memory: a root stored again
/// after it was ordered must never be swept. The reader starts from genesis at every start (T9), so
/// the set is rebuilt with it; that read, and this set, grow with the chain until #331 lets the
/// synchronizer start from a snapshot.
pub struct Orphans {
    dir: PathBuf,
    observed: ObservedRecordTime,
    state: Mutex<Tracked>,
}

#[derive(Default)]
struct Tracked {
    /// Batches on disk or stored since start that no delivered order has named.
    candidates: BTreeSet<Hash>,
    /// Every ordered root, and the last sequence that named it. A root is compacted only once
    /// that sequence is behind the prune point.
    ordered: BTreeMap<Hash, u64>,
    /// Ordered roots whose full batch is on disk: the compaction's candidates.
    full: BTreeSet<Hash>,
    /// The record time of every sequence delivered, from 0, which the retention period is
    /// measured against. Record time never goes back, so it is sorted.
    record_times: Vec<i64>,
}

/// The root a batch file is named by, the inverse of `Hash`'s `Display`. Any other name is `None`.
fn root_of_hex(hex: &str) -> Option<Hash> {
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) { return None; }
    let mut root = [0u8; 32];
    for (i, byte) in root.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(Hash(root))
}

impl Orphans {
    fn new(dir: PathBuf) -> Orphans {
        Orphans { dir, observed: ObservedRecordTime::default(), state: Mutex::new(Tracked::default()) }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, Tracked> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Take every `<root>.batch` already in the directory as a candidate, and return how many. A
    /// chain domain calls it once at start, after adoption and before it serves.
    pub async fn scan(&self) -> std::io::Result<usize> {
        let dir = self.dir.clone();
        let found = tokio::task::spawn_blocking(move || -> std::io::Result<Vec<Hash>> {
            let mut found = Vec::new();
            for entry in std::fs::read_dir(&dir)? {
                let name = entry?.file_name();
                if let Some(root) = name.to_str().and_then(|n| n.strip_suffix(".batch")).and_then(root_of_hex) {
                    found.push(root);
                }
            }
            Ok(found)
        }).await.map_err(std::io::Error::other)??;
        let mut state = self.state();
        let before = state.candidates.len();
        for root in found {
            if state.ordered.contains_key(&root) { state.full.insert(root); } else { state.candidates.insert(root); }
        }
        Ok(state.candidates.len() - before)
    }

    /// A store of `root` was answered with a receipt. **An ordered root stored again is whole on
    /// disk again**, even one compacted earlier, so it is compacted again once its new deadline
    /// passes (§4.4 item 4).
    fn stored(&self, root: Hash) {
        let mut state = self.state();
        if state.ordered.contains_key(&root) { state.full.insert(root); } else { state.candidates.insert(root); }
    }

    /// The reader delivered an order of `root` stamped `record_time`. **The mark is what keeps an
    /// ordered batch that is stored again**: the second store raises its deadline, which the chain
    /// later passes. The mark lives in memory and grows with every ordered root until R4's
    /// compaction; after a restart the reader replays from genesis and marks each root again before
    /// record time reaches that root's deadline. The root is marked before the time moves, though
    /// the deadline alone already keeps a concurrent sweep away from it: the program ordered it at a
    /// record time no later than its deadline.
    ///
    /// **The sequence and its record time are kept too**, the sequence as the last to name the
    /// root and the time for the retention period. The reader delivers every sequence from 0 in
    /// order, so the times are indexed by sequence; one delivered twice is not recorded again.
    pub fn ordered(&self, root: Hash, sequence: u64, record_time: i64) {
        {
            let mut state = self.state();
            Self::sequenced(&mut state, sequence, record_time);
            if state.candidates.remove(&root) { state.full.insert(root); }
            let last = state.ordered.entry(root).or_insert(sequence);
            *last = (*last).max(sequence);
        }
        self.observed.observe(record_time);
    }

    /// A delivered sequence's record time, at its index.
    fn sequenced(state: &mut Tracked, sequence: u64, record_time: i64) {
        let times = &mut state.record_times;
        if (times.len() as u64) < sequence {
            tracing::warn!(node = SYNCHRONIZER, sequence, delivered = times.len(),
                "the relay's tracker missed sequences before this one; it fills them with the last record time");
        }
        while (times.len() as u64) < sequence {
            // A hole cannot come from the reader, which stops on a gap. Filled with the last time,
            // so the vector stays indexed by sequence and sorted.
            let last = times.last().copied().unwrap_or(i64::MIN);
            times.push(last);
        }
        if times.len() as u64 == sequence { times.push(record_time); }
    }

    /// How many sequences the reader has delivered: the next it will deliver. The mediator reads
    /// the same stream, so this is its position too.
    pub fn read_through(&self) -> u64 { self.state().record_times.len() as u64 }

    /// The prune point over what this tracker holds, for these memberships and acknowledgements.
    pub fn prune_point(&self, spans: &BTreeMap<String, (u64, Option<u64>)>, acks: &BTreeMap<String, u64>,
        mediator: &str, folded: u64, live_head: u64, retention: Retention) -> PrunePoint
    {
        let state = self.state();
        prune_point(&PruneView { spans, acks, mediator, record_times: &state.record_times, folded, live_head },
            retention)
    }

    /// How many ordered batches are still whole on disk.
    pub fn whole(&self) -> usize { self.state().full.len() }

    /// **Compact every whole ordered batch that no sequence at or past `point` names**, and whose
    /// recorded deadline the chain's record time has passed, and return their roots. Each runs
    /// under its root's lock, like the orphan sweep: the batch is read, its broadcast leaf proven
    /// from it, written durably as `<root>.compact`, and only then is `<root>.batch` removed, so a
    /// fetch always finds one of the two. A batch whose topology the relay has not folded, or that
    /// no longer forms its root, is left whole and logged.
    pub async fn compact(self: &Arc<Self>, point: u64, members: MemberView) -> Vec<Hash> {
        let now = self.observed.get();
        let due: Vec<Hash> = {
            let state = self.state();
            state.full.iter().copied()
                .filter(|r| state.ordered.get(r).is_some_and(|last| *last < point)).collect()
        };
        if due.is_empty() { return vec![]; }
        let this = self.clone();
        let compacted = tokio::task::spawn_blocking(move || {
            let mut compacted = Vec::new();
            for root in due {
                let name = root.to_string();
                let _held = root_lock(&name);
                if !this.state().full.contains(&root) { continue; }
                match this.compact_one(&root, &name, now, &members) {
                    // **The root is forgotten**, so the tracker holds only whole batches: a store of
                    // it again makes it a candidate, and the orphan sweep then deletes the whole
                    // copy past its new deadline while the compacted one stays.
                    Ok(true) => {
                        let mut state = this.state();
                        state.full.remove(&root);
                        state.ordered.remove(&root);
                        drop(state);
                        compacted.push(root);
                    }
                    Ok(false) => {}
                    Err(e) => tracing::warn!(node = SYNCHRONIZER, %root, error = %e,
                        "the relay could not compact an ordered batch; it tries again at the next sweep"),
                }
            }
            compacted
        }).await;
        compacted.unwrap_or_else(|e| {
            tracing::warn!(node = SYNCHRONIZER, error = %e, "the relay's compaction did not finish");
            vec![]
        })
    }

    /// One root, under its lock. `Ok(false)` leaves it whole for now: its deadline is not past.
    fn compact_one(&self, root: &Hash, name: &str, now: i64, members: &MemberView) -> Result<bool, String> {
        match read_deadline(&self.dir, name) {
            Ok(Some(not_after)) if now > not_after => {}
            Ok(_) => return Ok(false),
            Err(e) => return Err(format!("its deadline file cannot be read: {e}")),
        }
        let bytes = match std::fs::read(path_of(&self.dir, root)) {
            Ok(bytes) => bytes,
            // Already compacted by an earlier run that stopped before it was told; with neither
            // file, something outside the relay removed it, and the relay says so.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return if compact_path_of(&self.dir, root).exists() { Ok(true) } else {
                    Err("neither its batch nor its compacted form is on disk".into())
                };
            }
            Err(e) => return Err(e.to_string()),
        };
        let stored = StoreRequest::decode(bytes.as_slice()).map_err(|e| format!("it does not decode: {e}"))?;
        let keys = members.members_at(stored.topology_seq)
            .ok_or_else(|| format!("topology sequence {} is not folded", stored.topology_seq))?;
        let batch = batch_of(keys.members(), &stored)?;
        if batch.root() != *root { return Err(format!("it hashes to {}", batch.root())); }
        let broadcast = batch.prove(BROADCAST).expect("every batch has a broadcast leaf");
        let compact = CompactedBatch { topology_seq: stored.topology_seq,
            broadcast: Some(relay::leaf_to_wire(&broadcast)) };
        write_durably(&self.dir, &compact_path_of(&self.dir, root), &format!("{name}.compact"),
            &compact.encode_to_vec()).map_err(|e| e.to_string())?;
        // Its deadline goes too: the chain is past it, and a later store writes a new one.
        remove_if_present(&path_of(&self.dir, root))
            .and_then(|()| remove_if_present(&self.dir.join(format!("{name}.until"))))
            .and_then(|()| sync_dir(&self.dir)).map_err(|e| e.to_string())?;
        Ok(true)
    }

    /// How many stored batches no delivered order has named yet.
    pub fn candidates(&self) -> usize { self.state().candidates.len() }

    /// **Delete every candidate whose recorded deadline the chain's record time has passed**, and
    /// return their roots. The record time is read first, then each root's ordered mark and
    /// deadline under its lock, so neither an order nor a fresh receipt can slip between the check
    /// and the delete. A candidate without a readable deadline is kept for ever; a failed delete
    /// stays a candidate and is tried again at the next sweep.
    pub async fn sweep(self: &Arc<Self>) -> Vec<Hash> {
        let now = self.observed.get();
        let candidates: Vec<Hash> = self.state().candidates.iter().copied().collect();
        if candidates.is_empty() { return vec![]; }
        let this = self.clone();
        let swept = tokio::task::spawn_blocking(move || {
            let mut swept = Vec::new();
            for root in candidates {
                let name = root.to_string();
                let _held = root_lock(&name);
                if this.state().ordered.contains_key(&root) { continue; }
                match read_deadline(&this.dir, &name) {
                    Ok(Some(not_after)) if now > not_after => {}
                    Ok(_) => continue,
                    Err(e) => {
                        tracing::error!(node = SYNCHRONIZER, %root, error = %e,
                            "a batch's deadline file cannot be read; it is never deleted");
                        continue;
                    }
                }
                let removed = remove_if_present(&path_of(&this.dir, &root))
                    .and_then(|()| remove_if_present(&this.dir.join(format!("{name}.until"))))
                    .and_then(|()| sync_dir(&this.dir));
                match removed {
                    Ok(()) => {
                        this.state().candidates.remove(&root);
                        tracing::info!(node = SYNCHRONIZER, %root, record_time = now,
                            "relay deleted a batch no order named, past its receipt's deadline");
                        swept.push(root);
                    }
                    Err(e) => tracing::warn!(node = SYNCHRONIZER, %root, error = %e,
                        "the relay could not delete a batch no order named; it tries again at the next sweep"),
                }
            }
            swept
        }).await;
        swept.unwrap_or_else(|e| {
            tracing::warn!(node = SYNCHRONIZER, error = %e, "the relay's orphan sweep did not finish");
            vec![]
        })
    }
}

fn remove_if_present(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// `stream`, telling `orphans` each delivery's ordered root and record time on its way. A
/// chain domain wraps its own reader in it, on the catch-up and the live path alike.
pub fn track<S, E>(stream: S, orphans: Arc<Orphans>) -> impl tokio_stream::Stream<Item = Result<Delivery, E>> + Unpin
where
    S: tokio_stream::Stream<Item = Result<Delivery, E>> + Unpin,
{
    use tokio_stream::StreamExt;
    stream.map(move |item| {
        if let Ok(d) = &item {
            match d.root {
                Some(root) => orphans.ordered(root, d.message.sequence, d.message.record_time),
                // Off the chain no root exists, and no relay either.
                None => orphans.observed.observe(d.message.record_time),
            }
        }
        item
    })
}

/// The file a relay keeps its members' acknowledgements in, beside the batches.
const ACKS: &str = "acks";

/// **The largest `next` each member has acknowledged** (issue #128's design, §5.2), persisted in
/// `<batch-dir>/acks` before the relay answers, so an acknowledgement the member saw accepted
/// survives a restart.
///
/// **Only a larger value counts.** A replay on the same domain therefore changes nothing, and a
/// member that acknowledges beyond what it has read harms only itself, as in Canton.
///
/// **Loaded on first use**, so building a relay cannot fail; a chain domain calls
/// [`Acknowledgements::load`] before it serves, so a damaged file stops it at start. A file that
/// does not decode is never overwritten: every acknowledgement is refused until an operator looks.
pub struct Acknowledgements {
    dir: PathBuf,
    /// `None` until the file is read. The lock is held across each write, so two acknowledgements
    /// never write the file out of order.
    state: Mutex<Option<BTreeMap<String, u64>>>,
}

impl Acknowledgements {
    fn new(dir: PathBuf) -> Acknowledgements { Acknowledgements { dir, state: Mutex::new(None) } }

    fn state(&self) -> std::sync::MutexGuard<'_, Option<BTreeMap<String, u64>>> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn read(dir: &Path) -> std::io::Result<BTreeMap<String, u64>> {
        match std::fs::read(dir.join(ACKS)) {
            Ok(bytes) => StoredAcknowledgements::decode(bytes.as_slice())
                .map(|s| s.next.into_iter().collect())
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData,
                    format!("{} does not decode: {e}", dir.join(ACKS).display()))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
            Err(e) => Err(e),
        }
    }

    /// The loaded map, reading the file on first use. The caller holds the lock.
    fn loaded<'a>(dir: &Path, state: &'a mut Option<BTreeMap<String, u64>>)
        -> std::io::Result<&'a mut BTreeMap<String, u64>>
    {
        if state.is_none() { *state = Some(Self::read(dir)?); }
        Ok(state.as_mut().expect("just loaded"))
    }

    /// Read the file now, and return how many members it names.
    pub async fn load(self: &Arc<Self>) -> std::io::Result<usize> {
        let this = self.clone();
        tokio::task::spawn_blocking(move || {
            let mut state = this.state();
            Self::loaded(&this.dir, &mut state).map(|m| m.len())
        }).await.map_err(std::io::Error::other)?
    }

    /// Every member's largest acknowledged `next`.
    pub async fn get(self: &Arc<Self>) -> std::io::Result<BTreeMap<String, u64>> {
        let this = self.clone();
        tokio::task::spawn_blocking(move || {
            let mut state = this.state();
            Self::loaded(&this.dir, &mut state).cloned()
        }).await.map_err(std::io::Error::other)?
    }

    /// **Raise `member`'s `next`, never lower it**, durably before it returns, and return what is
    /// held for `member` afterwards.
    async fn raise(self: &Arc<Self>, member: String, next: u64) -> std::io::Result<u64> {
        let this = self.clone();
        tokio::task::spawn_blocking(move || {
            let mut state = this.state();
            let map = Self::loaded(&this.dir, &mut state)?;
            if let Some(&held) = map.get(&member) && held >= next { return Ok(held); }
            let mut raised = map.clone();
            raised.insert(member, next);
            let bytes = StoredAcknowledgements { next: raised.clone().into_iter().collect() }.encode_to_vec();
            write_durably(&this.dir, &this.dir.join(ACKS), ACKS, &bytes)?;
            *map = raised;
            Ok(next)
        }).await.map_err(std::io::Error::other)?
    }
}

/// `sync_all` on the directory, which is what makes a rename inside it durable.
fn sync_dir(dir: &Path) -> std::io::Result<()> { std::fs::File::open(dir)?.sync_all() }

/// The batch a stored request commits to, rebuilt from its envelopes and salts.
fn batch_of(members: Members, stored: &StoreRequest) -> Result<Batch, String> {
    let salts = stored.salts.iter().map(|s| relay::salt_of(s)).collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    Batch::new(&members.at(stored.topology_seq), &salts,
        stored.envelopes.iter().map(|e| (e.recipients.as_slice(), e.payload.as_slice())))
        .map_err(|e: BatchError| e.to_string())
}

/// Write-then-rename, so a relay that dies mid-write leaves no partial batch under the root's
/// name. `sync_all` on the file before the rename, and on the directory after it, so the receipt
/// never names a batch a crash could still lose.
///
/// **Each write has its own temporary name.** Two stores of one root can run at once, and a
/// shared name would let one truncate the file the other is renaming. The root commits to every
/// envelope and every salt, so whichever rename lands, the file holds this batch.
fn persist(dir: &Path, root: &Hash, bytes: &[u8]) -> std::io::Result<()> {
    let path = path_of(dir, root);
    // **Synced here too, not just after this write's own rename.** Another store of this root may
    // have renamed its file moments ago and not yet reached its own sync, so returning without one
    // would sign a receipt for a batch a crash could still lose.
    //
    // **No test pins it**, like the four crash-consistency steps the plan already accepts: only a
    // machine dying in that window tells the two readings apart, and no test kills one.
    if path.exists() {
        return sync_dir(dir);
    }
    write_durably(dir, &path, &root.to_string(), bytes)
}

/// A batch file as read: whole, or compacted behind the prune point.
enum Stored { Whole(Vec<u8>), Compacted(Vec<u8>) }

impl RelayService {
    /// **A compacted batch serves its broadcast leaf to anyone**, proven against the root as the
    /// whole batch's is, and tells a caller that proves a member's key at its topology sequence
    /// that its own leaf is `pruned`. Any other caller had no leaf in it, so nothing is missing.
    async fn fetch_compacted(&self, root: &Hash, req: &FetchRequest, bytes: &[u8])
        -> Result<Response<FetchResponse>, Status>
    {
        let signature = relay::signature_of(&req.signature)
            .map_err(|e| Status::invalid_argument(e.to_string()))?;
        let compact = CompactedBatch::decode(bytes)
            .map_err(|e| Status::internal(format!("compacted batch {root} does not decode: {e}")))?;
        let keys = self.members_at(compact.topology_seq).await?;
        let wire = compact.broadcast
            .ok_or_else(|| Status::internal(format!("compacted batch {root} has no broadcast leaf")))?;
        let leaf = relay::leaf_from_wire(wire.clone())
            .map_err(|e| Status::internal(format!("compacted batch {root}: {e}")))?;
        altcanton_validation::batch::verify(root, &keys.members().at(compact.topology_seq), BROADCAST, &leaf)
            .map_err(|e| Status::internal(format!("compacted batch {root} no longer proves its broadcast leaf: {e}")))?;
        let pruned = match keys.key_of(&req.member) {
            Some(key) if signature.verify(key.as_ref(), &relay::fetch_message(root, &req.member)) => true,
            Some(_) => return Err(Status::unauthenticated(format!(
                "the fetch signature does not verify under {}'s key", req.member))),
            None => false,
        };
        Ok(Response::new(FetchResponse { own: None, broadcast: Some(wire), topology_seq: compact.topology_seq,
            pruned }))
    }
}


#[tonic::async_trait]
impl Relay for RelayService {
    async fn store(&self, request: Request<StoreRequest>) -> Result<Response<StoreResponse>, Status> {
        let stored = request.into_inner();
        let submitter = relay::key_of(&stored.submitter).map_err(|e| Status::invalid_argument(e.to_string()))?;
        // Only a member may store, at the sequence its batch names. A stranger would otherwise
        // fill the directory, and holding a receipt would let it order.
        let keys = self.members_at(stored.topology_seq).await?;
        let Some(id) = keys.id_of(&submitter).map(str::to_string) else {
            return Err(Status::permission_denied(format!("{submitter} is not a member's key at topology \
                sequence {}", stored.topology_seq)));
        };
        let root = batch_of(keys.members(), &stored).map_err(Status::invalid_argument)?.root();
        let signature = relay::signature_of(&stored.signature)
            .map_err(|e| Status::invalid_argument(e.to_string()))?;
        if !signature.verify(submitter.as_ref(), &relay::store_message(&root)) {
            return Err(Status::unauthenticated(format!("the store signature does not verify under {id}'s key")));
        }
        let dir = self.dir.clone();
        let bytes = stored.encode_to_vec();
        let not_after = deadline(self.receipt_ttl, self.observed.get());
        // The batch first, then its deadline, both durable before anything is signed, and both
        // under the root's lock, so no sweep deletes the batch between them.
        let written = tokio::task::spawn_blocking(move || {
            let _held = root_lock(&root.to_string());
            persist(&dir, &root, &bytes)?;
            raise_deadline(&dir, &root, not_after)
        }).await
            .map_err(|e| Status::internal(format!("writing batch {root}: {e}")))?;
        if let Err(e) = written {
            tracing::error!(node = SYNCHRONIZER, %root, error = %e, "the relay could not write a batch");
            return Err(Status::internal(format!("writing batch {root}: {e}")));
        }
        self.orphans.stored(root);
        let receipt = self.keypair.sign_message(&relay::receipt_message(&root, &submitter, not_after));
        tracing::info!(node = SYNCHRONIZER, submitter = %id, %root, not_after, "relay stored a batch");
        Ok(Response::new(StoreResponse { root: root.0.to_vec(), receipt: receipt.as_ref().to_vec(), not_after }))
    }

    async fn fetch(&self, request: Request<FetchRequest>) -> Result<Response<FetchResponse>, Status> {
        let req = request.into_inner();
        let root = relay::hash_of(&req.root).map_err(|e| Status::invalid_argument(e.to_string()))?;
        let signature = relay::signature_of(&req.signature)
            .map_err(|e| Status::invalid_argument(e.to_string()))?;
        let dir = self.dir.clone();
        // The whole batch first, then its compacted form: compaction writes the second before it
        // removes the first, so a read that misses one finds the other.
        let read = tokio::task::spawn_blocking(move || match std::fs::read(path_of(&dir, &root)) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound =>
                std::fs::read(compact_path_of(&dir, &root)).map(Stored::Compacted),
            other => other.map(Stored::Whole),
        }).await
            .map_err(|e| Status::internal(format!("reading batch {root}: {e}")))?;
        let bytes = match read {
            Ok(Stored::Whole(bytes)) => bytes,
            Ok(Stored::Compacted(bytes)) => return self.fetch_compacted(&root, &req, &bytes).await,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(Status::not_found(format!("no batch under root {root}")));
            }
            Err(e) => return Err(Status::internal(format!("reading batch {root}: {e}"))),
        };
        // Everything below is the relay's own fault, never the caller's: the file was accepted
        // when it was stored. A file that no longer decodes, no longer forms a batch under this
        // member map, or no longer hashes to its name answers `Internal`.
        let stored = StoreRequest::decode(bytes.as_slice())
            .map_err(|e| Status::internal(format!("batch {root} does not decode: {e}")))?;
        // Piece 3 closes issue #151: the batch is rebuilt under the list at its own topology
        // sequence, which the root binds, so a later membership change leaves it servable.
        let keys = self.members_at(stored.topology_seq).await?;
        let batch = batch_of(keys.members(), &stored).map_err(|e| Status::internal(format!(
            "batch {root} no longer forms a batch at topology sequence {}: {e}", stored.topology_seq)))?;
        if batch.root() != root {
            return Err(Status::internal(format!("batch {root} on disk hashes to {}", batch.root())));
        }
        // A caller that proves a member's key at that sequence gets its own leaf too. Any other
        // caller that names no member there gets the broadcast leaf alone:
        // it is what every member receives, so it discloses nothing addressed.
        let own = match keys.key_of(&req.member) {
            Some(key) if signature.verify(key.as_ref(), &relay::fetch_message(&root, &req.member)) =>
                Some(relay::leaf_to_wire(&batch.prove(&req.member)
                    .expect("a member of the map is a member of the batch"))),
            Some(_) => return Err(Status::unauthenticated(format!(
                "the fetch signature does not verify under {}'s key", req.member))),
            None => None,
        };
        let broadcast = batch.prove(BROADCAST).expect("every batch has a broadcast leaf");
        Ok(Response::new(FetchResponse {
            own,
            broadcast: Some(relay::leaf_to_wire(&broadcast)),
            topology_seq: stored.topology_seq,
            pruned: false,
        }))
    }

    async fn acknowledge(&self, request: Request<AcknowledgeRequest>)
        -> Result<Response<AcknowledgeResponse>, Status>
    {
        let req = request.into_inner();
        // `next` 0 says nothing: no sequence lies below it.
        if req.next == 0 {
            return Err(Status::invalid_argument("an acknowledgement of 0 covers no sequence"));
        }
        let signature = relay::signature_of(&req.signature)
            .map_err(|e| Status::invalid_argument(e.to_string()))?;
        // **The key as of `next - 1`, the last sequence the acknowledgement covers**, so a member
        // whose key was replaced or who was removed since can still acknowledge what it read.
        let at = req.next - 1;
        let keys = self.members_at(at).await?;
        let Some(key) = keys.key_of(&req.member) else {
            return Err(Status::permission_denied(format!("{} is not a member at sequence {at}", req.member)));
        };
        let counter = altcanton_chain::solana::counter_address(&self.keypair.pubkey());
        if !signature.verify(key.as_ref(), &relay::ack_message(&counter, &req.member, req.next)) {
            return Err(Status::unauthenticated(format!(
                "the acknowledgement does not verify under {}'s key for this domain's counter", req.member)));
        }
        let held = self.acks.raise(req.member.clone(), req.next).await.map_err(|e| {
            tracing::error!(node = SYNCHRONIZER, member = %req.member, error = %e,
                "the relay could not record an acknowledgement");
            Status::internal(format!("recording {}'s acknowledgement: {e}", req.member))
        })?;
        tracing::debug!(node = SYNCHRONIZER, member = %req.member, next = req.next, held,
            "relay recorded an acknowledgement");
        Ok(Response::new(AcknowledgeResponse { next: held }))
    }
}
