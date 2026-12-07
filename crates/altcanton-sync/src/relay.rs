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
//! **Nothing prunes the batch directory yet.** Issue #128's design does, in its R2 and R4; this
//! piece only gives every batch the deadline those need.
//!
//! **Every file operation runs on tokio's blocking pool.** `sync_all` is `F_FULLFSYNC` on macOS,
//! and the synchronizer's sequencer and mediator share this runtime.

use altcanton_chain::relay::{self, MemberView};
use altcanton_proto::relay_proto::relay_server::Relay;
use altcanton_proto::relay_proto::{FetchRequest, FetchResponse, StoreRequest, StoreResponse};
use altcanton_validation::batch::{Batch, BatchError, Members, BROADCAST};
use std::time::Duration;
use altcanton_validation::Hash;
use prost::Message;
use solana_keypair::Keypair;
use solana_signer::Signer;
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
}

/// **Serializes every raise of a deadline file in this process**, so two stores of one root cannot
/// both read the old deadline and the earlier one land last. Process-wide rather than per service,
/// so two services over one directory, which only tests build, share it too. One lock for every
/// root serializes their fsyncs; R2's sweep needs a per-root lock, and replaces this one.
static DEADLINES: Mutex<()> = Mutex::new(());

fn deadline_lock() -> std::sync::MutexGuard<'static, ()> {
    DEADLINES.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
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
    /// Record time never goes back (L1), and neither does this.
    pub fn observe(&self, record_time: i64) { self.0.fetch_max(record_time, Ordering::Relaxed); }
    pub fn get(&self) -> i64 { self.0.load(Ordering::Relaxed) }
}

impl RelayService {
    /// `dir` must exist. The service writes one file per root into it, and one deadline file per
    /// root beside it. Receipts last [`DEFAULT_RECEIPT_TTL`] until [`RelayService::with_receipt_ttl`]
    /// says otherwise.
    pub fn new(keypair: Arc<Keypair>, members: MemberView, dir: PathBuf) -> RelayService {
        RelayService { keypair, members, dir, receipt_ttl: DEFAULT_RECEIPT_TTL,
            observed: ObservedRecordTime::default() }
    }

    /// `--receipt-ttl-ms`.
    pub fn with_receipt_ttl(mut self, receipt_ttl: Duration) -> RelayService {
        self.receipt_ttl = receipt_ttl;
        self
    }

    /// The chain reader's latest record time, which every deadline stays ahead of.
    pub fn with_observed(mut self, observed: ObservedRecordTime) -> RelayService {
        self.observed = observed;
        self
    }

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
            let _held = deadline_lock();
            let mut adopted = 0usize;
            for entry in std::fs::read_dir(&dir)? {
                let path = entry?.path();
                let Some(root) = path.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(".batch"))
                else { continue };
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
/// relay must hold the batch until the last of them expires. The caller holds the deadline lock.
fn raise_deadline(dir: &Path, root: &Hash, not_after: i64) -> std::io::Result<()> {
    let name = root.to_string();
    match read_deadline(dir, &name)? {
        Some(held) if held >= not_after => Ok(()),
        _ => write_deadline(dir, &name, not_after),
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
        // The batch first, then its deadline, both durable before anything is signed.
        let written = tokio::task::spawn_blocking(move || {
            persist(&dir, &root, &bytes)?;
            let _held = deadline_lock();
            raise_deadline(&dir, &root, not_after)
        }).await
            .map_err(|e| Status::internal(format!("writing batch {root}: {e}")))?;
        if let Err(e) = written {
            tracing::error!(node = SYNCHRONIZER, %root, error = %e, "the relay could not write a batch");
            return Err(Status::internal(format!("writing batch {root}: {e}")));
        }
        let receipt = self.keypair.sign_message(&relay::receipt_message(&root, &submitter, not_after));
        tracing::info!(node = SYNCHRONIZER, submitter = %id, %root, not_after, "relay stored a batch");
        Ok(Response::new(StoreResponse { root: root.0.to_vec(), receipt: receipt.as_ref().to_vec(), not_after }))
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
