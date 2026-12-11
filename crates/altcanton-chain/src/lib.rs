//! Ordering, behind one seam. A node hands a batch of envelopes to an [`Orderer`] and gets back
//! the sequence the network assigned it. The synchronizer's gRPC client implements it here, and
//! [`solana::SolanaOrderer`] implements it for the Solana ordering design's chain. [`relay`] holds
//! what that design's relay and its members agree on. This crate exists apart from
//! `altcanton-sync` and `altcanton-participant` because both need the trait, and neither may
//! depend on the other.

use altcanton_proto::order::nullifiers_to_wire;
use altcanton_proto::{Envelope, SequencedMessage, SequencerClient, SubmitRequest};
use altcanton_validation::batch::BatchError;
use altcanton_validation::Hash;
use tonic::transport::Channel;

pub mod config;
pub mod reader;
pub mod relay;
pub mod solana;

/// The `solana-test-validator` harness, behind the `testing` feature.
#[cfg(feature = "testing")]
pub mod testing;

/// One sequenced message, and where the chain ordered it.
///
/// **`cursor` is the signature of the transaction that ordered the message**, and a participant
/// stores it beside its watermark, so a restart resumes reading after it. **A cursor also means
/// this delivery may wait**: `apply_stream` waits for room in its queue for a delivery that carries
/// one, and stops the node on a full queue for one that does not (issue #161). Off the chain there
/// is none, and every `SequencedMessage` converts into a delivery without one. `SequencedMessage`
/// itself keeps its three fields, as §7.1 and the Solana ordering design both require.
///
/// **`root` is the batch root the chain ordered**, which the synchronizer's relay reads to tell an
/// ordered batch from an orphan (issue #128). Off the chain there is none.
#[derive(Clone, Debug, PartialEq)]
pub struct Delivery {
    pub message: SequencedMessage,
    pub cursor: Option<String>,
    pub root: Option<altcanton_validation::Hash>,
}

impl From<SequencedMessage> for Delivery {
    fn from(message: SequencedMessage) -> Delivery { Delivery { message, cursor: None, root: None } }
}

/// The ordering program's address, in base58. **It has exactly four copies**: this constant, the
/// program's `declare_id!`, its `Anchor.toml` entry, and `scripts/tasks.nu`, where
/// `just solana-validator` preloads the program. `tests/program.rs` checks that all four agree.
/// `anchor build` rewrites a `declare_id!` that disagrees with `Anchor.toml`, so the
/// `Anchor.toml` copy cannot be dropped.
pub const ORDERING_PROGRAM_ID: &str = "3NSz6X49CBjTFPvY7fudNKBQ8X1t2mqQHCYQWQJokTS3";

/// Why the caller got no sequence for a batch.
///
/// **An error does not prove the batch went unordered.** A gRPC call can fail at the transport
/// after the service sequenced the batch. The in-process actor can also panic partway through its
/// fan-out, after some subscribers received the batch and before it replied. A caller must not
/// resubmit on an error as if nothing was delivered.
#[derive(Debug, thiserror::Error)]
pub enum OrderError {
    /// The in-process sequencer's task has stopped: its runtime shut down, or the task panicked.
    /// Dropping every `SequencerHandle` also ends the task, but a submit holds a handle, so only
    /// those two causes can fail one.
    #[error("the sequencer task has stopped")]
    SequencerStopped,
    /// The synchronizer's gRPC call failed, at the transport or in the service.
    #[error("the synchronizer's submit call failed: {0}")]
    Rpc(tonic::Status),
    /// A Solana submitter was handed another node's name. The chain attributes an order to the
    /// key that signs it, so the name cannot change who the order comes from.
    #[error("this submitter orders as {id}, and was asked to order as {sender}")]
    WrongSender { sender: String, id: String },
    /// The envelopes name a recipient the member-key map does not, so no batch commits to them.
    #[error("the envelopes do not form a batch: {0}")]
    Batch(BatchError),
    /// This node is not a member, with this keypair's key, at the topology it builds a batch
    /// over (piece 3). Nothing was ordered.
    #[error("this node cannot order: {0}")]
    NotAMember(String),
    /// The relay's `Store` call failed. Nothing was ordered.
    #[error("the relay's store call failed: {0}")]
    Relay(tonic::Status),
    /// The relay answered with another root than the one this submitter computed. Nothing was
    /// ordered.
    #[error("the relay stored root {relay}, and this submitter computed {ours}")]
    RelayRootMismatch { ours: Hash, relay: Hash },
    /// The relay's receipt is malformed or does not verify. Nothing was ordered.
    #[error("the relay's receipt is unusable: {0}")]
    BadReceipt(String),
    /// A chain call failed. From `submit` it comes before the order transaction was sent, so
    /// nothing was ordered. **From `solana::initialize` it can come after the send**, so the
    /// counter may exist.
    #[error("the chain call failed: {0}")]
    Chain(String),
    /// The chain executed the order transaction and it failed, so no sequence was assigned.
    #[error("order transaction {signature} failed: {error}")]
    Failed { signature: String, error: solana_transaction_error::TransactionError },
    /// The blockhash expired with no status for the transaction, so no sequence was assigned.
    #[error("order transaction {signature} expired unprocessed")]
    Expired { signature: String },
    /// **The order may still land.** The finality timeout passed before the transaction was
    /// resolved either way. `signature` is `None` when the timeout passed before the transaction
    /// was built.
    #[error("the order was not resolved within the finality timeout (transaction {signature:?})")]
    Unresolved { signature: Option<String> },
    /// The finalized, successful transaction carries no 8-byte return data from the ordering
    /// program. The program's rules 3 and 4 make this unreachable.
    #[error("order transaction {signature} carries no sequence")]
    NoReturnData { signature: String },
    /// Piece 4, N4. A request in flight already holds this nullifier, and its lock has not
    /// expired. The ordering authority refused the whole order, so nothing was ordered.
    #[error("a request in flight already consumes the contract behind nullifier {nullifier}")]
    Conflict { nullifier: Hash },
    /// Piece 4. One order item declared this nullifier twice. Nothing was ordered.
    #[error("nullifier {nullifier} is declared twice in one order")]
    DuplicateNullifier { nullifier: Hash },
    /// Piece 4, N8. Only the domain's mediator may release, and `sender` is not it. Nothing
    /// was ordered.
    #[error("{sender} is not this domain's mediator, so it may not release locks")]
    NotTheMediator { sender: String },
    /// Piece 4, N8. The request at sequence `release` no longer holds every lock it took: one
    /// expired and another request took it over (N9), or the locks were already released.
    /// Nothing was ordered.
    #[error("the request at sequence {release} no longer holds its locks")]
    StaleRelease { release: u64 },
    /// Piece 4, N11. A chain order carries one lock account per nullifier, and the
    /// 1232-byte transaction holds at most `max`. Refused before the relay stores
    /// anything, so nothing was ordered. gRPC has no cap.
    #[error("{count} nullifiers do not fit one chain order, which holds at most {max}")]
    TooManyNullifiers { count: usize, max: usize },
    /// The ledger time design, L8. The record time this order would get passes its
    /// `max_record_time`, so every confirmer would reject it as `ledger_time`. Nothing was
    /// ordered, and the same request never will be.
    #[error("the order would be stamped after its max_record_time of {max_record_time} µs")]
    OrderedTooLate { max_record_time: i64 },
    /// Issue #128, D1: a chain order reached the counter after the relay's receipt expired, at
    /// `not_after`. Nothing was ordered, and a fresh store gets a fresh receipt. gRPC has no
    /// receipt.
    #[error("the order reached the counter after its receipt expired at {not_after} µs; store it again")]
    ReceiptExpired { not_after: i64 },
}

/// One item an ordering authority assigns a sequence to: a batch, and piece 4's two
/// fields beside it (N6, N8).
///
/// `nullifiers` are the request's, one per contract it consumes, and the authority
/// refuses the order while another request in flight holds any of them. `release`
/// names a request whose locks this order releases, and only the domain's mediator
/// may set it.
#[derive(Clone, Debug, PartialEq)]
pub struct OrderItem {
    pub sender: String,
    pub envelopes: Vec<Envelope>,
    pub nullifiers: Vec<Hash>,
    pub release: Option<Release>,
    /// The ledger time design, L8: the latest record time this order may get. A request
    /// sets its ledger time plus the tolerance, past which every confirmer rejects it; the
    /// mediator's orders carry no ledger time and set none. The authority refuses a later
    /// order as [`OrderError::OrderedTooLate`] before it takes a sequence or a lock.
    pub max_record_time: Option<i64>,
}

/// The request an order releases (N8): its sequence, and the nullifiers it declared.
///
/// **The gRPC sequencer reads `holder` alone**, because its own lock set knows which
/// nullifiers a holder took, so its wire carries only the sequence and a decoded
/// release has no nullifiers. **The chain needs them**: each lock is an account at
/// an address the nullifier derives, and a transaction names every account it
/// writes (piece 4, 4-3).
#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub holder: u64,
    pub nullifiers: Vec<Hash>,
}

impl OrderItem {
    /// A batch that takes and releases nothing, which is every order before piece 4.
    pub fn new(sender: String, envelopes: Vec<Envelope>) -> OrderItem {
        OrderItem { sender, envelopes, nullifiers: Vec::new(), release: None, max_record_time: None }
    }
}

/// Assigns a sequence to one batch.
///
/// **The method returns `impl Future + Send` rather than being an `async fn`.** An `async fn` in a
/// trait yields a future the compiler cannot prove `Send`, and every caller here moves the call
/// into `tokio::spawn`. A spike on 2026-09-12 measured both forms. **So callers take
/// `impl Orderer` or a generic `O: Orderer`, never `dyn Orderer`**: a return-position
/// `impl Future` is not dyn-compatible.
pub trait Orderer {
    /// The assigned sequence, once the order is final. One item gets one sequence (§7.1).
    fn order(&self, item: OrderItem) -> impl Future<Output = Result<u64, OrderError>> + Send;

    /// [`Orderer::order`] for a batch that takes and releases nothing.
    fn submit(
        &self,
        sender: String,
        envelopes: Vec<Envelope>,
    ) -> impl Future<Output = Result<u64, OrderError>> + Send {
        self.order(OrderItem::new(sender, envelopes))
    }

    /// The domain's current time in microseconds since the epoch, read fresh at
    /// submission (the ledger time design, L2). A participant picks a request's
    /// ledger time from it, so a quiet domain, whose last record time stands
    /// still, does not hold the ledger time back.
    ///
    /// **A gRPC domain answers this machine's clock**, [`wall_clock_micros`], which is
    /// what Canton reads on every path (`ApiInteractiveSubmissionService`,
    /// `currentLedgerTime`, read 2026-12-03 at `3694e3f`). Its sequencer stamps its own
    /// machine clock, so the two agree to within the machines' skew. A Solana domain
    /// answers its cluster's time, because the cluster's `Clock` is no machine's.
    ///
    /// **No default, on purpose** (found by independent review): a wrapper that forgot to
    /// forward this would quietly answer the wall clock, which on a Solana domain fails
    /// every request.
    fn domain_time(&self) -> impl Future<Output = Result<i64, OrderError>> + Send;
}

/// This machine's clock in microseconds since the epoch: the default
/// [`Orderer::domain_time`]. A clock before 1970 reads as 0, and one past
/// `i64::MAX` µs as `i64::MAX`.
pub fn wall_clock_micros() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_micros()).unwrap_or(i64::MAX))
}

impl Orderer for SequencerClient<Channel> {
    /// A gRPC domain: this machine's clock.
    fn domain_time(&self) -> impl Future<Output = Result<i64, OrderError>> + Send {
        std::future::ready(Ok(wall_clock_micros()))
    }

    fn order(&self, item: OrderItem) -> impl Future<Output = Result<u64, OrderError>> + Send {
        // tonic's generated client takes `&mut self`, and a clone is a second handle onto the same
        // channel.
        let mut client = self.clone();
        async move {
            // **The path form, not `client.submit(...)`.** With this trait in scope, method syntax
            // on an owned client finds `Orderer::submit(&self)` at the `&` autoref step, before the
            // generated `submit(&mut self)` at the `&mut` step, and the call no longer compiles.
            let OrderItem { sender, envelopes, nullifiers, release, max_record_time } = item;
            let response = SequencerClient::submit(&mut client, SubmitRequest { sender: sender.clone(),
                envelopes, nullifiers: nullifiers_to_wire(&nullifiers),
                release: release.map(|r| r.holder), max_record_time })
                .await
                .map_err(|status| refusal_of(status, &sender))?;
            Ok(response.into_inner().sequence)
        }
    }
}

/// Piece 4's refusals, as the synchronizer's gRPC service writes them, so a gRPC
/// submitter reads the same `OrderError` an in-process one does. **The code and the
/// details together identify a refusal**: the details carry the value it names, a
/// nullifier's 32 bytes or a release's 8, and a status without them stays `Rpc`.
pub fn status_of_refusal(error: &OrderError) -> Option<tonic::Status> {
    use tonic::{codegen::Bytes, Code, Status};
    Some(match error {
        OrderError::Conflict { nullifier } => Status::with_details(Code::Aborted,
            error.to_string(), Bytes::copy_from_slice(&nullifier.0)),
        OrderError::DuplicateNullifier { nullifier } => Status::with_details(Code::InvalidArgument,
            error.to_string(), Bytes::copy_from_slice(&nullifier.0)),
        OrderError::StaleRelease { release } => Status::with_details(Code::FailedPrecondition,
            error.to_string(), Bytes::copy_from_slice(&release.to_be_bytes())),
        // Marked, because the sequencer's member authentication refuses with `PERMISSION_DENIED`
        // too (issue #387), and that refusal is not this one.
        OrderError::NotTheMediator { .. } => Status::with_details(Code::PermissionDenied,
            error.to_string(), Bytes::from_static(NOT_THE_MEDIATOR)),
        OrderError::OrderedTooLate { max_record_time } => Status::with_details(Code::DeadlineExceeded,
            error.to_string(), Bytes::copy_from_slice(&max_record_time.to_be_bytes())),
        _ => return None,
    })
}

/// The details that mark a `PERMISSION_DENIED` as piece 4's `NotTheMediator`.
const NOT_THE_MEDIATOR: &[u8] = b"not-the-mediator";

/// The inverse of [`status_of_refusal`]. `sender` is the caller's own, which a
/// `NotTheMediator` names.
pub fn refusal_of(status: tonic::Status, sender: &str) -> OrderError {
    use tonic::Code;
    let details = status.details();
    match (status.code(), details.len()) {
        (Code::Aborted, 32) => OrderError::Conflict { nullifier: Hash(details.try_into().expect("32")) },
        (Code::InvalidArgument, 32) =>
            OrderError::DuplicateNullifier { nullifier: Hash(details.try_into().expect("32")) },
        (Code::FailedPrecondition, 8) =>
            OrderError::StaleRelease { release: u64::from_be_bytes(details.try_into().expect("8")) },
        (Code::PermissionDenied, _) if details == NOT_THE_MEDIATOR =>
            OrderError::NotTheMediator { sender: sender.to_string() },
        (Code::DeadlineExceeded, 8) =>
            OrderError::OrderedTooLate { max_record_time: i64::from_be_bytes(details.try_into().expect("8")) },
        _ => OrderError::Rpc(status),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// L8's refusal crosses gRPC and comes back as itself, and a `DEADLINE_EXCEEDED` without
    /// the server's 8 bytes, such as a transport timeout, stays `Rpc`: read as a refusal it
    /// would free a command whose request may have landed (found by independent review).
    /// Issue #387: the member authentication's `PERMISSION_DENIED` is no `NotTheMediator`, and
    /// the mediator's refusal still reads back as itself.
    #[test]
    fn only_the_marked_permission_denied_reads_back_as_not_the_mediator() {
        let refusal = OrderError::NotTheMediator { sender: "p1".into() };
        let status = status_of_refusal(&refusal).expect("a refusal");
        assert!(matches!(refusal_of(status, "p1"), OrderError::NotTheMediator { .. }));
        let auth = tonic::Status::permission_denied("a token of p1 cannot submit as p2");
        assert!(matches!(refusal_of(auth, "p2"), OrderError::Rpc(_)));
    }

    #[test]
    fn only_the_servers_late_refusal_reads_back_as_ordered_too_late() {
        let late = OrderError::OrderedTooLate { max_record_time: 1_764_000_123_456_789 };
        let status = status_of_refusal(&late).expect("a refusal");
        assert!(matches!(refusal_of(status, "p1"),
            OrderError::OrderedTooLate { max_record_time: 1_764_000_123_456_789 }));
        assert!(matches!(refusal_of(tonic::Status::deadline_exceeded("timed out"), "p1"), OrderError::Rpc(_)));
    }
}
