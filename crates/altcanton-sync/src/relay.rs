//! The relay of the Solana ordering design, as a gRPC service.
//!
//! **The relay proves it holds a batch before the batch can be ordered.** `Store` writes the
//! batch to disk and only then signs `root ‖ submitter`, the receipt the ordering program demands.
//! A member that later cannot fetch an ordered batch therefore knows the fault is the relay's.
//!
//! **The member list is the topology ledger's, as of the batch's own topology sequence** (piece
//! 3, T8). A store is refused as `FailedPrecondition` until this synchronizer has folded that far, and a
//! fetch rebuilds the batch at the sequence its stored request names.
//!
//! **Anyone may read a batch's broadcast leaf.** A node admitted after a batch was ordered has to
//! read the topology transactions in it to learn it was admitted, and those are broadcasts. A
//! member at the batch's sequence, proving its key, also receives its own leaf.
//!
//! **Orphans are deleted; ordered batches are kept** (issue #128). A batch whose `order`
//! transaction never landed is named by no sequence, so no member will ever fetch it. Once the
//! chain's record time has passed its store time by [`ORPHAN_AFTER`] without ordering it, its
//! blockhash has expired and no order can name it any more, so [`Orphans::sweep`] deletes it.
//! Nothing deletes an ordered batch yet: #128's acknowledgement and retention rule waits for a way
//! to restart the synchronizer and admit a member without reading the chain from genesis.
//!
//! **Every file operation runs on tokio's blocking pool.** `sync_all` is `F_FULLFSYNC` on macOS,
//! and the synchronizer's sequencer and mediator share this runtime.

use altcanton_chain::relay::{self, MemberView};
use altcanton_chain::Delivery;
use altcanton_proto::relay_proto::relay_server::Relay;
use altcanton_proto::relay_proto::{FetchRequest, FetchResponse, StoreRequest, StoreResponse};
use altcanton_validation::batch::{Batch, BatchError, Members, BROADCAST};
use std::time::Duration;
use altcanton_validation::Hash;
use prost::Message;
use solana_keypair::Keypair;
use solana_signer::Signer;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;
use tonic::{Request, Response, Status};

use crate::sequencer::SYNCHRONIZER;

pub struct RelayService {
    keypair: Arc<Keypair>,
    members: MemberView,
    dir: PathBuf,
    orphans: Arc<Orphans>,
}

impl RelayService {
    /// `dir` must exist. The service writes one file per root into it. Every batch already there
    /// starts as a candidate orphan, which [`Orphans::ordered`] clears as the chain is read again.
    pub fn new(keypair: Arc<Keypair>, members: MemberView, dir: PathBuf) -> RelayService {
        let orphans = Arc::new(Orphans::scan(dir.clone(), ORPHAN_AFTER));
        RelayService { keypair, members, dir, orphans }
    }

    /// The service's orphan tracker, which the synchronizer's own chain reader feeds and sweeps.
    pub fn orphans(&self) -> Arc<Orphans> { self.orphans.clone() }

    /// Replace the tracker with one that waits `after` of chain time, over the same directory. A
    /// test shortens it; the default is [`ORPHAN_AFTER`].
    pub fn with_orphan_after(mut self, after: Duration) -> RelayService {
        self.orphans = Arc::new(Orphans::scan(self.dir.clone(), after));
        self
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

/// How much chain time must pass after a batch was stored, with no order naming it, before the
/// relay deletes it as an orphan.
///
/// **A blockhash lives 150 slots**, about a minute at the 400 ms a slot takes on a public cluster,
/// and the submitter fetches its blockhash after the relay has stored the batch. Ten minutes leaves
/// room for the cluster clock to run behind this host's, which the record time follows.
pub const ORPHAN_AFTER: Duration = Duration::from_secs(600);

/// How often a chain domain sweeps its relay's orphans.
pub const SWEEP_INTERVAL: Duration = Duration::from_secs(60);

/// The relay's stored batches that no order has named yet, and the chain time its reader has
/// reached (issue #128).
///
/// **Only an unordered batch is tracked**, so the map holds what is in flight and the orphans
/// awaiting a sweep, not the history. A restart is the exception: every batch on disk starts as a
/// candidate, and the synchronizer's reader, which starts from genesis, clears each ordered one.
///
/// **That reader is the only source of truth.** A batch is an orphan once the chain's record time
/// has passed its store time by `after`. The program never lets the record time go back, and the
/// reader delivers in sequence order, so every order that could name the batch was delivered,
/// and cleared it, before that point. A reader that stalls deletes nothing.
pub struct Orphans {
    dir: PathBuf,
    after: i64,
    state: Mutex<Tracked>,
}

#[derive(Default)]
struct Tracked {
    /// Root to store time, in microseconds since the epoch, the chain's unit.
    pending: BTreeMap<Hash, i64>,
    /// The latest record time the reader has delivered.
    chain_time: Option<i64>,
}

/// The root a batch file is named by, the inverse of `Hash`'s `Display`. A temporary file, or any
/// other name, is `None`.
fn root_of_hex(hex: &str) -> Option<Hash> {
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) { return None; }
    let mut root = [0u8; 32];
    for (i, byte) in root.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(Hash(root))
}

/// Whether a batch stored at `stored` is an orphan once the chain time is `now`: `after` or more
/// has passed. All three are microseconds.
fn is_orphan(now: i64, stored: i64, after: i64) -> bool { now.saturating_sub(stored) >= after }

fn micros(t: SystemTime) -> i64 {
    t.duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_micros() as i64).unwrap_or(0)
}

impl Orphans {
    /// Every `<root>.batch` file in `dir`, with its modification time as its store time. `persist`
    /// writes a batch once and renames it into place, so that time is before its receipt was
    /// signed, which is before its blockhash was fetched. An unreadable directory tracks nothing:
    /// the relay's first store reports the fault.
    fn scan(dir: PathBuf, after: Duration) -> Orphans {
        let mut pending = BTreeMap::new();
        match std::fs::read_dir(&dir) {
            Ok(entries) => for entry in entries.flatten() {
                let name = entry.file_name();
                let Some(root) = name.to_str().and_then(|n| n.strip_suffix(".batch"))
                    .and_then(root_of_hex) else { continue };
                let stored = entry.metadata().and_then(|m| m.modified()).map(micros).unwrap_or(i64::MAX);
                pending.insert(root, stored);
            },
            Err(e) => tracing::warn!(node = SYNCHRONIZER, dir = %dir.display(), error = %e,
                "the relay could not list its batch directory; it tracks no orphans from before this start"),
        }
        Orphans { dir, after: after.as_micros() as i64, state: Mutex::new(Tracked { pending, chain_time: None }) }
    }

    /// A batch this relay has just written for the first time.
    fn stored(&self, root: Hash) {
        self.state.lock().expect("orphan tracker").pending.insert(root, micros(SystemTime::now()));
    }

    /// The reader delivered an order of `root` stamped `record_time`. Called in sequence order.
    pub fn ordered(&self, root: Hash, record_time: i64) {
        let mut state = self.state.lock().expect("orphan tracker");
        state.pending.remove(&root);
        state.chain_time = Some(state.chain_time.map_or(record_time, |t| t.max(record_time)));
    }

    /// How many batches are tracked as not ordered yet.
    pub fn pending(&self) -> usize { self.state.lock().expect("orphan tracker").pending.len() }

    /// Delete every tracked batch whose store time is `after` or more behind the chain time, and
    /// return their roots. A file already gone counts as deleted.
    pub async fn sweep(&self) -> Vec<Hash> {
        let victims: Vec<Hash> = {
            let mut state = self.state.lock().expect("orphan tracker");
            let Some(now) = state.chain_time else { return vec![] };
            let after = self.after;
            let victims: Vec<Hash> = state.pending.iter()
                .filter(|(_, stored)| is_orphan(now, **stored, after))
                .map(|(root, _)| *root).collect();
            for root in &victims { state.pending.remove(root); }
            victims
        };
        if victims.is_empty() { return victims; }
        let dir = self.dir.clone();
        let roots = victims.clone();
        let removed = tokio::task::spawn_blocking(move || {
            for root in &roots {
                match std::fs::remove_file(path_of(&dir, root)) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => tracing::warn!(node = SYNCHRONIZER, %root, error = %e,
                        "the relay could not delete an orphaned batch"),
                }
            }
        }).await;
        if let Err(e) = removed {
            tracing::warn!(node = SYNCHRONIZER, error = %e, "the relay's orphan sweep did not finish");
        }
        for root in &victims {
            tracing::info!(node = SYNCHRONIZER, %root, "relay deleted a batch no order named");
        }
        victims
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
///
/// `Ok(true)` when this call wrote the file, `Ok(false)` when it was already there.
fn persist(dir: &Path, root: &Hash, bytes: &[u8]) -> std::io::Result<bool> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let path = path_of(dir, root);
    // **Synced here too, not just after this write's own rename.** Another store of this root may
    // have renamed its file moments ago and not yet reached its own sync, so returning without one
    // would sign a receipt for a batch a crash could still lose.
    //
    // **No test pins it**, like the four crash-consistency steps the plan already accepts: only a
    // machine dying in that window tells the two readings apart, and no test kills one.
    if path.exists() {
        return sync_dir(dir).map(|()| false);
    }
    let tmp = dir.join(format!("{root}.{}.{}.tmp", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    // Written through a closure so one arm removes the temporary file on every failure after it
    // exists. A name unique per write is never reused, so a leak here would grow a directory
    // nothing prunes.
    let write = |tmp: &Path| -> std::io::Result<()> {
        let mut file = std::fs::File::create(tmp)?;
        std::io::Write::write_all(&mut file, bytes)?;
        file.sync_all()?;
        std::fs::rename(tmp, &path)?;
        sync_dir(dir)
    };
    write(&tmp).inspect_err(|_| { let _ = std::fs::remove_file(&tmp); }).map(|()| true)
}

/// `stream`, passing every delivery's ordered root and record time to `orphans` on its way. The
/// synchronizer wraps its own chain reader in it.
pub fn track<S, E>(stream: S, orphans: Arc<Orphans>) -> impl tokio_stream::Stream<Item = Result<Delivery, E>> + Unpin
where
    S: tokio_stream::Stream<Item = Result<Delivery, E>> + Unpin,
{
    tokio_stream::StreamExt::map(stream, move |item| {
        if let Ok(delivery) = &item
            && let Some(root) = delivery.root
        {
            orphans.ordered(root, delivery.message.record_time);
        }
        item
    })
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
        let written = tokio::task::spawn_blocking(move || persist(&dir, &root, &bytes)).await
            .map_err(|e| Status::internal(format!("writing batch {root}: {e}")))?;
        match written {
            // **Only a first write is tracked.** A store repeating one that is already on disk may
            // repeat a batch the chain has ordered, and tracking it again would let a member's
            // replay get an ordered batch deleted as an orphan.
            Ok(true) => self.orphans.stored(root),
            Ok(false) => {}
            Err(e) => {
                tracing::error!(node = SYNCHRONIZER, %root, error = %e, "the relay could not write a batch");
                return Err(Status::internal(format!("writing batch {root}: {e}")));
            }
        }
        let receipt = self.keypair.sign_message(&relay::receipt_message(&root, &submitter));
        tracing::info!(node = SYNCHRONIZER, submitter = %id, %root, "relay stored a batch");
        Ok(Response::new(StoreResponse { root: root.0.to_vec(), receipt: receipt.as_ref().to_vec() }))
    }

    async fn fetch(&self, request: Request<FetchRequest>) -> Result<Response<FetchResponse>, Status> {
        let req = request.into_inner();
        let root = relay::hash_of(&req.root).map_err(|e| Status::invalid_argument(e.to_string()))?;
        let signature = relay::signature_of(&req.signature)
            .map_err(|e| Status::invalid_argument(e.to_string()))?;
        let path = path_of(&self.dir, &root);
        let read = tokio::task::spawn_blocking(move || std::fs::read(path)).await
            .map_err(|e| Status::internal(format!("reading batch {root}: {e}")))?;
        let bytes = match read {
            Ok(bytes) => bytes,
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
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The boundary: exactly `after` behind is an orphan, a microsecond less is not.
    #[test]
    fn a_batch_exactly_the_wait_behind_the_chain_is_an_orphan() {
        assert!(is_orphan(1_600, 1_000, 600));
        assert!(!is_orphan(1_599, 1_000, 600));
        assert!(!is_orphan(i64::MIN, i64::MAX, 600), "an unreadable store time is never an orphan");
    }

    #[test]
    fn a_batch_file_name_parses_back_to_its_root() {
        let root = Hash([0xab; 32]);
        assert_eq!(root_of_hex(&root.to_string()), Some(root));
        assert_eq!(root_of_hex(&format!("{root}.1.2")), None);
        assert_eq!(root_of_hex("zz"), None);
        assert_eq!(root_of_hex(&"g".repeat(64)), None);
    }
}
