//! The chain reader: every sequence the ordering program assigned, in order, each carrying the
//! envelopes the relay delivers for it, proven against the root the chain ordered.
//!
//! **A node believes the chain about order, and nobody else.** The reader pages the counter's
//! signature history at finalized, parses each transaction itself, and asks the relay only for
//! payloads, which it checks against the ordered root. A relay can delay or withhold a batch, and
//! the reader then stops with an error naming the relay. It cannot reorder one or forge one.
//!
//! **Every fault stops the reader** (the Solana ordering design's decision 3). A delivery the root
//! does not prove, a batch the relay does not serve within the fetch timeout, a chain that cannot
//! be read within it, a gap in the sequences, and a ledger that no longer holds the signature this
//! node stopped at each end the stream with one `Err`.

use crate::relay::{self, MemberView};
use crate::solana::{counter_address, discriminator, program_id, sequence_from_return_data};
use crate::Delivery;
use altcanton_proto::relay_proto::relay_client::RelayClient;
use altcanton_proto::relay_proto::{FetchRequest, FetchResponse};
use altcanton_proto::order::nullifiers_to_wire;
use altcanton_proto::{Envelope, SequencedMessage};
use altcanton_validation::batch::{self, BROADCAST};
use altcanton_validation::Hash;
use solana_address::Address;
use solana_client::client_error::{ClientError, ClientErrorKind};
use solana_client::nonblocking::rpc_client::RpcClient;
use solana_client::rpc_client::GetConfirmedSignaturesForAddress2Config;
use solana_client::rpc_config::RpcTransactionConfig;
use solana_client::rpc_custom_error::{JSON_RPC_SERVER_ERROR_FILTER_TRANSACTION_NOT_FOUND,
    JSON_RPC_SERVER_ERROR_UNSUPPORTED_TRANSACTION_VERSION};
use solana_client::rpc_request::RpcError;
use solana_commitment_config::CommitmentConfig;
use solana_keypair::Keypair;
use solana_signature::Signature;
use solana_signer::Signer;
use solana_transaction::versioned::VersionedTransaction;
use solana_transaction_status_client_types::{option_serializer::OptionSerializer, UiTransactionEncoding,
    UiTransactionReturnData};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::Instant;
use tokio_stream::wrappers::ReceiverStream;
use tonic::transport::Channel;

/// How often the reader pages the signature history, when `--poll-interval-ms` is not given: one
/// slot at the default tick rate.
pub const DEFAULT_POLL_INTERVAL: Duration = Duration::from_millis(400);
/// How long the reader retries a fetch, a chain read or a gap before it stops, when
/// `--fetch-timeout-ms` is not given.
pub const DEFAULT_FETCH_TIMEOUT: Duration = Duration::from_millis(30_000);

/// The most signatures one `getSignaturesForAddress` call returns.
const PAGE: usize = 1000;

/// How many deliveries wait for the consumer before the reader waits for it.
const QUEUE: usize = 64;

/// Why the reader stopped. Each is final: the stream yields it once and then ends.
#[derive(Debug, thiserror::Error)]
pub enum ReadError {
    /// The configuration cannot read as this node.
    #[error("{0}")]
    Config(String),
    /// The relay served a delivery that the ordered root does not prove. Applying anything further
    /// would apply what the chain never ordered.
    #[error("the relay at {relay} served sequence {sequence}, root {root}, a delivery the root does not prove: {reason}")]
    Lied { relay: String, sequence: u64, root: Hash, reason: String },
    /// The relay signed a receipt for this root and did not serve it within the fetch timeout.
    #[error("the relay at {relay} did not serve sequence {sequence}, root {root}, within the fetch timeout: {last}")]
    Unserved { relay: String, sequence: u64, root: Hash, last: String },
    /// `getSignaturesForAddress` no longer knows the signature this node stopped at, and the
    /// counter has moved away from where this node stopped. A validator whose ledger was reset
    /// answers this way. A cursor pruned while nothing was ordered is not this error: the reader
    /// reads on without it.
    #[error("the chain no longer holds transaction {signature}, where this node stopped reading; a validator reset causes this")]
    LedgerGone { signature: String },
    /// The relay compacted this batch behind its retention, and this node still needed its own
    /// leaf of it (issue #128's design, D7). Canton disables a member a forced prune passes; this
    /// node must rejoin as a new participant.
    #[error("this node fell behind the relay's retention at sequence {sequence}: the relay at {relay} \
             compacted root {root}; it must rejoin as a new participant")]
    Pruned { relay: String, sequence: u64, root: Hash },
    /// The chain could not be read within the fetch timeout.
    #[error("the chain could not be read within the fetch timeout: {last}")]
    Unreadable { last: String },
    /// A later sequence is finalized and `expected` is not, for longer than the fetch timeout. The
    /// counter assigns sequences one at a time, so the chain holds it and the history hides it.
    #[error("the chain history holds sequence {found} and not {expected}, the next this node expects")]
    Gap { expected: u64, found: u64 },
}

/// Where the reader starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Start {
    /// At the counter's current value, which reproduces the synchronizer's live-only delivery.
    Live,
    /// At sequence 0, the whole history (piece 3, T9). A fresh store and the synchronizer start
    /// here, because the topology ordered before they started is in that history, and a member's
    /// admission is how it learns it may read its own leaf.
    Genesis,
    /// After `signature`, the transaction that ordered `next - 1`. A participant with a persisted
    /// store resumes here, from its watermark and the signature stored beside it.
    After { next: u64, signature: Signature },
}

/// Where a store's own watermark says this reader should begin.
///
/// **A watermark with no signature beside it moved off the chain**, under `--ordering grpc`.
/// The reader pages by signature, so it has nothing to resume from, and starting at `Live`
/// would skip every sequence between and stop the node with a gap that names the wrong cause.
///
/// **A fresh store reads from genesis** (piece 3, T9), so it folds every topology transaction
/// ordered before it started.
pub fn start_from(applied: i64, signature: Option<&str>) -> Result<Start, String> {
    match (applied, signature) {
        (applied, Some(s)) if applied >= 0 => Ok(Start::After {
            next: applied as u64 + 1,
            signature: s.parse().map_err(|e| format!("the stored signature {s}: {e}"))?,
        }),
        (applied, None) if applied >= 0 => Err(format!(
            "this store's watermark is at {applied} with no chain signature beside it, so it \
             was written under --ordering grpc; the chain reader has nothing to resume from"
        )),
        _ => Ok(Start::Genesis),
    }
}

/// One order the chain finalized, as the reader parses it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ordered {
    pub sequence: u64,
    pub root: Hash,
    pub submitter: Address,
    /// Piece 4: the nullifiers the order took locks for, and the request it released.
    pub nullifiers: Vec<Hash>,
    pub release: Option<u64>,
    /// The ledger time design's L1: the record time the program stamped, from its return data.
    pub record_time: i64,
}

/// Parse one of the counter's transactions. `None` unless it is a successful `order` against
/// `counter`, which is what keeps a stranger's transaction from forging a sequence.
///
/// **Five checks, and each has a test.** The transaction succeeded; a top-level instruction runs
/// the ordering program; its data is `order`'s discriminator and its arguments, exactly; its second
/// account is this counter and its first signed the transaction; and the return data is the
/// ordering program's sixteen bytes, a sequence and a record time. The program's rule 3 bans CPI, so a successful order is always
/// top level, and its rule 4 keeps its return data last.
///
/// **The arguments are a 32-byte root, a nullifier vector, an optional release** (piece 4) **and an
/// optional `max_record_time`** (the ledger time design's L8), in Borsh: a `u32` count and 32 bytes
/// per nullifier, then for each option a tag byte and, for `Some`, eight bytes. Data with any byte
/// past them is not an order this reader reads.
pub fn parse_order(tx: &VersionedTransaction, failed: bool, return_data: Option<&UiTransactionReturnData>,
    counter: &Address) -> Option<Ordered>
{
    if failed { return None; }
    let keys = tx.message.static_account_keys();
    let program = program_id();
    let (order, (root, nullifiers, release, _max_record_time)) = tx.message.instructions().iter().find_map(|ix| {
        if keys.get(ix.program_id_index as usize) != Some(&program)
            || ix.data.get(..8) != Some(&discriminator("order")[..])
        {
            return None;
        }
        Some((ix, order_arguments(&ix.data[8..])?))
    })?;
    let submitter_index = *order.accounts.first()? as usize;
    let counter_index = *order.accounts.get(1)? as usize;
    if keys.get(counter_index) != Some(counter) || !tx.message.is_signer(submitter_index) {
        return None;
    }
    let (sequence, record_time) = sequence_from_return_data(return_data?)?;
    Some(Ordered { sequence, root, submitter: *keys.get(submitter_index)?, nullifiers, release,
        record_time })
}

/// `order`'s arguments: the batch root, the nullifiers, the release and the `max_record_time`.
type OrderArguments = (Hash, Vec<Hash>, Option<u64>, Option<i64>);

/// `order`'s Borsh arguments, all of them and nothing after.
fn order_arguments(data: &[u8]) -> Option<OrderArguments> {
    let root = Hash(data.get(..32)?.try_into().ok()?);
    let count = u32::from_le_bytes(data.get(32..36)?.try_into().ok()?) as usize;
    let end = 36usize.checked_add(count.checked_mul(32)?)?;
    let nullifiers = data.get(36..end)?.chunks(32)
        .map(|c| Hash(c.try_into().expect("chunks of 32"))).collect();
    let (release, end) = borsh_option_8(data, end)?;
    let release = release.map(u64::from_le_bytes);
    let (max_record_time, end) = borsh_option_8(data, end)?;
    let max_record_time = max_record_time.map(i64::from_le_bytes);
    (end == data.len()).then_some((root, nullifiers, release, max_record_time))
}

/// A Borsh `Option` of an eight-byte value at `at`: a tag byte, then the bytes for `Some`. Returns
/// the value and the offset after it, or `None` for a bad tag or short data.
fn borsh_option_8(data: &[u8], at: usize) -> Option<(Option<[u8; 8]>, usize)> {
    match data.get(at)? {
        0 => Some((None, at + 1)),
        1 => Some((Some(data.get(at + 1..at + 9)?.try_into().ok()?), at + 9)),
        _ => None,
    }
}

/// What a reader needs, all of it the node's own configuration.
pub struct ReaderConfig {
    /// This node's id in `members`.
    pub id: String,
    /// This node's key, which signs every `Fetch`.
    pub keypair: Keypair,
    /// The relay's key, from which the counter's address derives.
    pub relay_key: Address,
    /// The domain's members as the topology ledger has them (piece 3). The node's own apply
    /// worker folds them, so the reader waits for it before it attributes an order.
    pub members: MemberView,
    /// The relay's gRPC endpoint. The reader names it in every error it blames on the relay.
    pub relay_uri: String,
    /// The relay's TLS, for an `https://` `relay_uri` (issue #317's design, D1).
    pub relay_tls: Option<altcanton_auth::tls::ClientTls>,
    pub rpc_url: String,
    pub poll_interval: Duration,
    pub fetch_timeout: Duration,
    /// The domain this counter orders, stamped on every message (piece 2a). **It is this
    /// configuration's own claim**, so a participant's comparison of it against its stream's
    /// domain cannot fail on this path; the counter check on the relay key is the real guard.
    pub domain: String,
    /// Below this sequence a relay's `pruned` answer is accepted, and the node reads the broadcast
    /// leaf alone (issue #128's design, D7). The synchronizer sets it to the live head it read at
    /// start, below which it folds topology and settles nothing; a participant sets 0, because it
    /// needs its own leaf of every sequence it reads.
    pub own_leaves_from: u64,
}

/// Start reading. It returns once the start position is fixed, so an order submitted after it
/// returns is delivered, which is the rule `run::subscribe` states for the synchronizer.
pub async fn read(config: ReaderConfig, start: Start)
    -> Result<ReceiverStream<Result<Delivery, ReadError>>, ReadError>
{
    let channel = altcanton_auth::tls::endpoint(&config.relay_uri, config.relay_tls.as_ref())
        .map_err(|e| ReadError::Config(format!("--relay {e}")))?
        .connect_lazy();
    let reader = Reader {
        counter: counter_address(&config.relay_key),
        relay: RelayClient::new(channel),
        rpc: RpcClient::new_with_commitment(config.rpc_url.clone(), CommitmentConfig::finalized()),
        config,
    };
    let next = match &start {
        Start::Live => reader.counter_now().await?,
        Start::Genesis => 0,
        Start::After { next, .. } => *next,
    };
    let cursor = match start {
        Start::Live | Start::Genesis => None,
        Start::After { signature, .. } => Some(signature),
    };
    let (tx, rx) = mpsc::channel(QUEUE);
    tokio::spawn(reader.run(next, cursor, tx));
    Ok(ReceiverStream::new(rx))
}

struct Reader {
    config: ReaderConfig,
    counter: Address,
    relay: RelayClient<Channel>,
    rpc: RpcClient,
}

/// Why one pass over the history ended early.
enum Fault {
    /// Transient: the pass is retried after the poll interval, and the fetch timeout bounds it.
    Retry(String),
    Stop(ReadError),
}

/// The counter's next sequence at finalized: the live head. A synchronizer reading from genesis
/// settles nothing below it (piece 3, T9).
pub async fn live_head(config: &ReaderConfig) -> Result<u64, ReadError> {
    let rpc = RpcClient::new_with_commitment(config.rpc_url.clone(), CommitmentConfig::finalized());
    counter_now(&rpc, &counter_address(&config.relay_key), config).await
}

/// The counter's next sequence at finalized, retried within the fetch timeout. An account that
/// does not exist yet reads as 0, which is what `initialize` will write.
async fn counter_now(rpc: &RpcClient, counter: &Address, config: &ReaderConfig) -> Result<u64, ReadError> {
    let deadline = Instant::now() + config.fetch_timeout;
    loop {
        let last = match rpc.get_account_with_commitment(counter, CommitmentConfig::finalized()).await {
            // The account is Anchor's eight-byte discriminator, the relay's key, then `next`.
            Ok(response) => match response.value {
                None => {
                    // **The design's accepted gap, made visible** (the pilot, 2026-09-19). A
                    // participant may start before the synchronizer calls `initialize`, and a
                    // `--relay-key` naming another relay derives an address no counter will
                    // ever hold. The two read the same, and the address is the only thing
                    // that tells an operator them apart. Refusing the second would need the
                    // relay to report its key, which changes `relay.proto`.
                    //
                    // **Once, not once per poll.** This arm returns, so the loop runs at most
                    // one iteration past it.
                    tracing::warn!(node = %config.id, counter = %counter,
                        "no ordering counter at this address yet");
                    return Ok(0);
                }
                Some(account) => match account.data.get(40..48) {
                    Some(bytes) => return Ok(u64::from_le_bytes(bytes.try_into().expect("eight bytes"))),
                    None => format!("the counter holds {} bytes, too few for its sequence", account.data.len()),
                },
            },
            Err(e) => e.to_string(),
        };
        if Instant::now() + config.poll_interval >= deadline {
            return Err(ReadError::Unreadable { last });
        }
        tracing::warn!(node = %config.id, error = %last, "reading the counter failed; retrying");
        tokio::time::sleep(config.poll_interval).await;
    }
}

/// What one pass over the history found.
struct Pass {
    /// Orders at or after `next`, sorted by sequence, each with the signature that carries it.
    orders: Vec<(Ordered, Signature)>,
    /// The newest signature the pass listed, which becomes the cursor once every order is delivered.
    newest: Option<Signature>,
}

impl Reader {
    /// The counter's next sequence at finalized, retried within the fetch timeout. An account that
    /// does not exist yet reads as 0, which is what `initialize` will write.
    async fn counter_now(&self) -> Result<u64, ReadError> {
        counter_now(&self.rpc, &self.counter, &self.config).await
    }

    /// **A cursor the ledger no longer holds is harmless while the counter still reads `next`.**
    /// The cursor is the last entry this node listed, and the RPC can stop holding it: a
    /// validator that limits its ledger (`solana-test-validator` keeps 10000 shreds by default)
    /// prunes it, and on 2026-09-28 one also answered so within a second of the last order, for a
    /// reason not established. Every order this node has not read is then at or above
    /// `next`, and none exists yet. A counter below `next` is a ledger that was reset, and one
    /// above it may have pruned an order this node never read: both still stop the reader.
    async fn idle_and_pruned(&self, next: u64) -> Result<bool, ReadError> {
        Ok(self.counter_now().await? == next)
    }

    async fn run(self, mut next: u64, mut cursor: Option<Signature>, tx: mpsc::Sender<Result<Delivery, ReadError>>) {
        let id = self.config.id.clone();
        let mut unreadable_since: Option<Instant> = None;
        let mut gap_since: Option<Instant> = None;
        loop {
            let outcome = match self.pass(cursor, next).await {
                Ok(pass) => self.deliver(pass, &mut next, &mut cursor, &mut gap_since, &tx).await,
                Err(Fault::Stop(ReadError::LedgerGone { signature })) => match self.idle_and_pruned(next).await {
                    // Nothing was lost: the counter has not moved past what this node delivered.
                    // Page from the newest entry again; the first order found fixes a new cursor.
                    Ok(true) => {
                        tracing::info!(node = %id, next, %signature,
                            "the ledger pruned this reader's cursor while nothing was ordered; reading on without it");
                        cursor = None;
                        Ok(true)
                    }
                    Ok(false) => Err(Fault::Stop(ReadError::LedgerGone { signature })),
                    Err(e) => Err(Fault::Stop(e)),
                },
                Err(fault) => Err(fault),
            };
            let stop = match outcome {
                Ok(true) => { unreadable_since = None; None }
                // The consumer is gone, so nobody reads what follows.
                Ok(false) => return,
                Err(Fault::Stop(e)) => Some(e),
                Err(Fault::Retry(last)) => {
                    let since = *unreadable_since.get_or_insert_with(Instant::now);
                    if since.elapsed() >= self.config.fetch_timeout {
                        Some(ReadError::Unreadable { last })
                    } else {
                        tracing::warn!(node = %id, error = %last, "reading the chain failed; retrying");
                        None
                    }
                }
            };
            if let Some(e) = stop {
                tracing::error!(node = %id, next, error = %e, "the chain reader stopped");
                let _ = tx.send(Err(e)).await;
                return;
            }
            // **An idle reader never sends, so the send cannot be what notices a consumer that is
            // gone.** Without this arm it would page the history for as long as the process lives.
            tokio::select! {
                _ = tokio::time::sleep(self.config.poll_interval) => {}
                _ = tx.closed() => return,
            }
        }
    }

    /// Every order newer than `cursor`, newest first from the RPC, returned sorted by sequence.
    ///
    /// **Paging stops at the cursor, or at the first slot older than an order below `next`.** A
    /// fresh start has no cursor, and every older slot was ordered before that order. **The stop
    /// waits for an older slot, not for the next entry**, because the RPC does not define the order
    /// within a slot: an order above `next` can be listed below one under it.
    async fn pass(&self, cursor: Option<Signature>, next: u64) -> Result<Pass, Fault> {
        let mut orders = Vec::new();
        let mut newest = None;
        let mut before = None;
        let mut stop_below: Option<u64> = None;
        'pages: loop {
            let page = self.rpc.get_signatures_for_address_with_config(&self.counter,
                GetConfirmedSignaturesForAddress2Config {
                    before,
                    until: cursor,
                    limit: Some(PAGE),
                    commitment: Some(CommitmentConfig::finalized()),
                }).await.map_err(|e| match (cursor, rpc_code(&e) == Some(JSON_RPC_SERVER_ERROR_FILTER_TRANSACTION_NOT_FOUND)) {
                    (Some(signature), true) => Fault::Stop(ReadError::LedgerGone { signature: signature.to_string() }),
                    _ => Fault::Retry(e.to_string()),
                })?;
            let Some(last) = page.last() else { break };
            before = Some(last.signature.parse::<Signature>().map_err(|e| Fault::Retry(e.to_string()))?);
            for entry in &page {
                // The listing is newest slot first, which the RPC does define.
                if stop_below.is_some_and(|slot| entry.slot < slot) { break 'pages; }
                let signature = entry.signature.parse::<Signature>().map_err(|e| Fault::Retry(e.to_string()))?;
                newest.get_or_insert(signature);
                // **A failed transaction is in the history too, and `parse_order` refuses it.** The
                // listing's own `err` would save a read, and a second guard on one condition leaves
                // each unpinned: sabotaging either one alone changes no test.
                if let Some(order) = self.order_at(&signature).await? {
                    if order.sequence < next {
                        stop_below.get_or_insert(entry.slot);
                        continue;
                    }
                    orders.push((order, signature));
                }
            }
            if page.len() < PAGE { break; }
        }
        // The RPC does not define the order within a slot. The counter does.
        orders.sort_by_key(|(o, _)| o.sequence);
        Ok(Pass { orders, newest })
    }

    async fn order_at(&self, signature: &Signature) -> Result<Option<Ordered>, Fault> {
        let config = RpcTransactionConfig {
            encoding: Some(UiTransactionEncoding::Base64),
            commitment: Some(CommitmentConfig::finalized()),
            max_supported_transaction_version: Some(0),
        };
        // **Two answers are final, and both mean "not an order".** A transaction of a version this
        // read does not ask for, and one that does not decode, stay so on every retry. Retrying
        // them would let a stranger's transaction stop every node at the fetch timeout. Our own
        // orders are legacy transactions, so only a faulty RPC skips one here; the next order then
        // reads as a gap and stops the reader, and until one is ordered the reader waits.
        let found = match self.rpc.get_transaction_with_config(signature, config).await {
            Ok(found) => found,
            Err(e) if rpc_code(&e) == Some(JSON_RPC_SERVER_ERROR_UNSUPPORTED_TRANSACTION_VERSION) => {
                tracing::warn!(node = %self.config.id, %signature, error = %e,
                    "a transaction naming the counter has a version this reader does not read; skipping it");
                return Ok(None);
            }
            Err(e) => return Err(Fault::Retry(format!("reading transaction {signature}: {e}"))),
        };
        let Some(decoded) = found.transaction.transaction.decode() else {
            tracing::warn!(node = %self.config.id, %signature,
                "a transaction naming the counter does not decode; skipping it");
            return Ok(None);
        };
        let meta = found.transaction.meta
            .ok_or_else(|| Fault::Retry(format!("transaction {signature} carries no status")))?;
        let return_data = match &meta.return_data {
            OptionSerializer::Some(data) => Some(data),
            _ => None,
        };
        let ordered = parse_order(&decoded, meta.err.is_some(), return_data, &self.counter);
        if ordered.is_none() {
            tracing::debug!(node = %self.config.id, %signature, "a transaction naming the counter is not an order");
        }
        Ok(ordered)
    }

    /// Deliver the pass's orders from `next` on, while they are consecutive. `Ok(false)` when the
    /// consumer has gone.
    async fn deliver(&self, pass: Pass, next: &mut u64, cursor: &mut Option<Signature>,
        gap_since: &mut Option<Instant>, tx: &mpsc::Sender<Result<Delivery, ReadError>>) -> Result<bool, Fault>
    {
        let from = *next;
        let mut orders = pass.orders.into_iter().skip_while(move |(o, _)| o.sequence < from).peekable();
        while let Some((order, signature)) = orders.next_if(|(o, _)| o.sequence == *next) {
            let delivery = self.delivery(&order, &signature).await?;
            if tx.send(Ok(delivery)).await.is_err() { return Ok(false); }
            *next += 1;
        }
        // A pass that delivered anything closed the gap it started at, so a gap still waiting is a
        // new one, and it gets the whole fetch timeout.
        if *next > from { *gap_since = None; }
        // **A later order with this one missing holds the cursor where it is**, so the next pass
        // lists the missing one again if it appears. It lists the ones delivered above again too,
        // and they fall below `next`.
        match orders.peek() {
            Some((later, _)) => {
                let since = *gap_since.get_or_insert_with(Instant::now);
                if since.elapsed() >= self.config.fetch_timeout {
                    return Err(Fault::Stop(ReadError::Gap { expected: *next, found: later.sequence }));
                }
            }
            None => {
                *gap_since = None;
                if pass.newest.is_some() { *cursor = pass.newest; }
            }
        }
        Ok(true)
    }

    async fn delivery(&self, order: &Ordered, signature: &Signature) -> Result<Delivery, Fault> {
        // **The members as of the order's own sequence** (piece 3). They are final once this
        // node's apply worker has folded every sequence before it, which this reader has already
        // delivered, so the wait is the worker's to end. One that does not end stops the reader
        // at the fetch timeout, as a chain that cannot be read does.
        let members = self.config.members.wait(order.sequence, self.config.fetch_timeout).await
            .map_err(|last| Fault::Stop(ReadError::Unreadable { last }))?;
        let (sender, envelopes) = match members.id_of(&order.submitter) {
            Some(id) => (id.to_string(), self.fetch(order).await?),
            // §5A's ninth rule keeps a sender opaque, and nothing parses this one. The mediator's
            // deadline counts the sequence as it counts every sequence.
            None => {
                tracing::warn!(node = %self.config.id, seq = order.sequence, submitter = %order.submitter,
                    "an order signed by a key no member holds; delivering it empty");
                (order.submitter.to_string(), vec![])
            }
        };
        Ok(Delivery {
            message: SequencedMessage { sequence: order.sequence, sender, envelopes,
                domain: self.config.domain.clone(),
                // Every order's, an unattributed one's too: its locks are held on the chain
                // whatever its sender, and the mediator releases what no verdict will (N15).
                nullifiers: nullifiers_to_wire(&order.nullifiers), release: order.release,
                record_time: order.record_time },
            cursor: Some(signature.to_string()),
            root: Some(order.root),
        })
    }

    /// This node's leaf and the broadcast leaf, proven against the ordered root and merged into
    /// batch order. Retried until the fetch timeout, because the relay signed a receipt for the
    /// root and so must serve it. A delivery the root does not prove stops at once.
    async fn fetch(&self, order: &Ordered) -> Result<Vec<Envelope>, Fault> {
        let request = FetchRequest {
            root: order.root.0.to_vec(),
            member: self.config.id.clone(),
            signature: self.config.keypair.sign_message(&relay::fetch_message(&order.root, &self.config.id))
                .as_ref().to_vec(),
        };
        let deadline = Instant::now() + self.config.fetch_timeout;
        let unserved = |last: String| Fault::Stop(ReadError::Unserved { relay: self.config.relay_uri.clone(),
            sequence: order.sequence, root: order.root, last });
        // **The relay's own last answer, not the deadline's.** A call still in flight when the
        // deadline passes would otherwise replace every refusal before it with a silence.
        let mut last = "the relay did not answer".to_string();
        loop {
            match tokio::time::timeout_at(deadline, self.relay.clone().fetch(request.clone())).await {
                Ok(Ok(response)) => {
                    return self.proven(order, response.into_inner()).map_err(|refused| Fault::Stop(match refused {
                        Refused::Pruned => {
                            let e = ReadError::Pruned { relay: self.config.relay_uri.clone(),
                                sequence: order.sequence, root: order.root };
                            tracing::error!(node = %self.config.id, seq = order.sequence, error = %e,
                                "this node fell behind the relay's retention");
                            e
                        }
                        Refused::Lied(reason) => ReadError::Lied { relay: self.config.relay_uri.clone(),
                            sequence: order.sequence, root: order.root, reason },
                    }));
                }
                Ok(Err(status)) => last = status.to_string(),
                // The one place the deadline ends a fetch. A deadline that passes during the sleep
                // below ends the next call here, as soon as that call waits.
                Err(_) => return Err(unserved(last)),
            }
            tracing::warn!(node = %self.config.id, seq = order.sequence, root = %order.root, error = %last,
                "fetching an ordered batch failed; retrying");
            tokio::time::sleep(self.config.poll_interval).await;
        }
    }

    fn proven(&self, order: &Ordered, response: FetchResponse) -> Result<Vec<Envelope>, Refused> {
        verify_fetched(&self.config, order, response)
    }
}

/// **The relay names the topology sequence the batch was built at**, and the root binds it, so
/// a relay that names another fails the proof. It is at most the order's own sequence (T8),
/// whose state this reader already holds, so its members are known without waiting.
pub fn verify_fetched(config: &ReaderConfig, order: &Ordered, response: FetchResponse)
    -> Result<Vec<Envelope>, Refused>
{
    let h = response.topology_seq;
    if h > order.sequence {
        return Err(format!("the batch names topology sequence {h}, after its own sequence {}",
            order.sequence).into());
    }
    let keys = config.members.members_at(h)
        .ok_or_else(|| format!("topology sequence {h} is not folded yet"))?;
    let members = keys.members().at(h);
    // **A node that was no member at `h` has no leaf in this batch**, and receives its
    // broadcasts alone. That is how a participant admitted later reads the topology ordered
    // before it, its own admission included.
    let own = match (keys.key_of(&config.id), response.own) {
        (Some(_), Some(_)) if response.pruned =>
            return Err("the relay served this node's leaf and said it was pruned".into()),
        (Some(_), Some(own)) => {
            let own = relay::leaf_from_wire(own).map_err(|e| e.to_string())?;
            batch::verify(&order.root, &members, &config.id, &own)
                .map_err(|e| format!("this node's leaf: {e}"))?
        }
        // **A compacted batch** (D7). Below `own_leaves_from` this node needs only the
        // broadcasts; at or past it, its own leaf is gone and it cannot read on.
        (Some(_), None) if response.pruned && order.sequence < config.own_leaves_from => vec![],
        (Some(_), None) if response.pruned => return Err(Refused::Pruned),
        (Some(_), None) => return Err("the relay served no leaf for this node".into()),
        (None, Some(_)) => return Err(format!(
            "the relay served a leaf for this node, which is no member at topology sequence {h}").into()),
        (None, None) => vec![],
    };
    // After this node's own leaf, as before piece 3, so a relay serving another batch is named
    // by the leaf this node relies on first.
    let broadcast = response.broadcast.ok_or("the relay served no broadcast leaf")?;
    let broadcast = relay::leaf_from_wire(broadcast).map_err(|e| e.to_string())?;
    let broadcasts = batch::verify(&order.root, &members, BROADCAST, &broadcast)
        .map_err(|e| format!("the broadcast leaf: {e}"))?;
    let merged = batch::interleave(&own, &broadcasts).map_err(|e| e.to_string())?;
    Ok(merged.into_iter().map(|d| Envelope { recipients: d.recipients, payload: d.payload }).collect())
}

/// Why a fetched answer is not delivered.
#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    /// The batch was compacted and this node needed its own leaf.
    Pruned,
    /// The root does not prove what the relay served.
    Lied(String),
}

impl From<String> for Refused {
    fn from(reason: String) -> Refused { Refused::Lied(reason) }
}

impl From<&str> for Refused {
    fn from(reason: &str) -> Refused { Refused::Lied(reason.to_string()) }
}

/// The JSON-RPC error code a server answered with, if the failure was one.
fn rpc_code(e: &ClientError) -> Option<i64> {
    match e.kind() {
        ClientErrorKind::RpcError(RpcError::RpcResponseError { code, .. }) => Some(*code),
        _ => None,
    }
}
