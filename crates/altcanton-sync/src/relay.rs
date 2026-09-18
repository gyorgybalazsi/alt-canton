//! The relay of the Solana ordering design, as a gRPC service.
//!
//! **The relay proves it holds a batch before the batch can be ordered.** `Store` writes the
//! batch to disk and only then signs `root ‖ submitter`, the receipt the ordering program demands.
//! A member that later cannot fetch an ordered batch therefore knows the fault is the relay's.
//!
//! **Nothing prunes the batch directory.** The pilot accepted that on 2026-09-12, and issue #128
//! carries the retention rule.
//!
//! **Every file operation runs on tokio's blocking pool.** `sync_all` is `F_FULLFSYNC` on macOS,
//! and the synchronizer's sequencer and mediator share this runtime.

use altcanton_chain::relay::{self, MemberKeys};
use altcanton_proto::relay_proto::relay_server::Relay;
use altcanton_proto::relay_proto::{FetchRequest, FetchResponse, StoreRequest, StoreResponse};
use altcanton_validation::batch::{Batch, BatchError, Members, BROADCAST};
use altcanton_validation::Hash;
use prost::Message;
use solana_keypair::Keypair;
use solana_signer::Signer;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tonic::{Request, Response, Status};

use crate::sequencer::SYNCHRONIZER;

pub struct RelayService {
    keypair: Arc<Keypair>,
    keys: MemberKeys,
    members: Members,
    dir: PathBuf,
}

impl RelayService {
    /// `dir` must exist. The service writes one file per root into it.
    pub fn new(keypair: Arc<Keypair>, keys: MemberKeys, dir: PathBuf) -> RelayService {
        let members = keys.members();
        RelayService { keypair, keys, members, dir }
    }
}

fn path_of(dir: &Path, root: &Hash) -> PathBuf { dir.join(format!("{root}.batch")) }

/// `sync_all` on the directory, which is what makes a rename inside it durable.
fn sync_dir(dir: &Path) -> std::io::Result<()> { std::fs::File::open(dir)?.sync_all() }

/// The batch a stored request commits to, rebuilt from its envelopes and salts.
fn batch_of(members: &Members, stored: &StoreRequest) -> Result<Batch, String> {
    let salts = stored.salts.iter().map(|s| relay::salt_of(s)).collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    Batch::new(members, &salts,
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
    static NEXT: AtomicU64 = AtomicU64::new(0);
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
    write(&tmp).inspect_err(|_| { let _ = std::fs::remove_file(&tmp); })
}

#[tonic::async_trait]
impl Relay for RelayService {
    async fn store(&self, request: Request<StoreRequest>) -> Result<Response<StoreResponse>, Status> {
        let stored = request.into_inner();
        let submitter = relay::key_of(&stored.submitter).map_err(|e| Status::invalid_argument(e.to_string()))?;
        // Only a member may store. A stranger would otherwise fill the directory, and holding a
        // receipt would let it order.
        let Some(id) = self.keys.id_of(&submitter).map(str::to_string) else {
            return Err(Status::permission_denied(format!("{submitter} is not a member's key")));
        };
        let root = batch_of(&self.members, &stored).map_err(Status::invalid_argument)?.root();
        let signature = relay::signature_of(&stored.signature)
            .map_err(|e| Status::invalid_argument(e.to_string()))?;
        if !signature.verify(submitter.as_ref(), &relay::store_message(&root)) {
            return Err(Status::unauthenticated(format!("the store signature does not verify under {id}'s key")));
        }
        let dir = self.dir.clone();
        let bytes = stored.encode_to_vec();
        let written = tokio::task::spawn_blocking(move || persist(&dir, &root, &bytes)).await
            .map_err(|e| Status::internal(format!("writing batch {root}: {e}")))?;
        if let Err(e) = written {
            tracing::error!(node = SYNCHRONIZER, %root, error = %e, "the relay could not write a batch");
            return Err(Status::internal(format!("writing batch {root}: {e}")));
        }
        let receipt = self.keypair.sign_message(&relay::receipt_message(&root, &submitter));
        tracing::info!(node = SYNCHRONIZER, submitter = %id, %root, "relay stored a batch");
        Ok(Response::new(StoreResponse { root: root.0.to_vec(), receipt: receipt.as_ref().to_vec() }))
    }

    async fn fetch(&self, request: Request<FetchRequest>) -> Result<Response<FetchResponse>, Status> {
        let req = request.into_inner();
        let root = relay::hash_of(&req.root).map_err(|e| Status::invalid_argument(e.to_string()))?;
        let Some(key) = self.keys.key_of(&req.member) else {
            return Err(Status::permission_denied(format!("{} is not a member", req.member)));
        };
        let signature = relay::signature_of(&req.signature)
            .map_err(|e| Status::invalid_argument(e.to_string()))?;
        if !signature.verify(key.as_ref(), &relay::fetch_message(&root, &req.member)) {
            return Err(Status::unauthenticated(format!("the fetch signature does not verify under {}'s key",
                req.member)));
        }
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
        // The message names the member list, because that is the likeliest cause and it reads as
        // corruption otherwise. The root commits to the list, so a batch stored under one list
        // cannot be rebuilt under another, and every batch stored before a membership change
        // becomes unservable. Issue #151 carries the durable fix.
        let batch = batch_of(&self.members, &stored).map_err(|e| Status::internal(format!(
            "batch {root} no longer forms a batch under this relay's member list, which is the \
             likeliest cause if that list changed after the batch was stored: {e}")))?;
        if batch.root() != root {
            return Err(Status::internal(format!("batch {root} on disk hashes to {}", batch.root())));
        }
        let own = batch.prove(&req.member).expect("a member of the map is a member of the batch");
        let broadcast = batch.prove(BROADCAST).expect("every batch has a broadcast leaf");
        Ok(Response::new(FetchResponse {
            own: Some(relay::leaf_to_wire(&own)),
            broadcast: Some(relay::leaf_to_wire(&broadcast)),
        }))
    }
}
