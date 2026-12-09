//! The Solana submitter: an [`Orderer`] that stores a batch at the relay and orders its root on
//! the chain.
//!
//! **Every instruction is built by hand, from bytes.** The workspace never depends on
//! `anchor-lang`, so the discriminators and account lists below mirror the program's
//! `#[derive(Accounts)]` structs, and `tests/program.rs` runs the same bytes on LiteSVM.

use crate::relay::{self, MemberView};
use crate::{OrderError, OrderItem, Orderer, Release, ORDERING_PROGRAM_ID};
use altcanton_proto::relay_proto::relay_client::RelayClient;
use altcanton_proto::relay_proto::StoreRequest;
use altcanton_proto::Envelope;
use altcanton_validation::batch::{Batch, Salt};
use altcanton_validation::Hash;
use base64::Engine;
use sha2::{Digest, Sha256};
use solana_address::Address;
use solana_client::nonblocking::rpc_client::RpcClient;
use solana_client::rpc_config::{RpcSendTransactionConfig, RpcTransactionConfig};
use solana_commitment_config::{CommitmentConfig, CommitmentLevel};
use solana_instruction::{AccountMeta, Instruction};
use solana_keypair::Keypair;
use solana_message::Message;
use solana_signature::Signature;
use solana_signer::Signer;
use solana_transaction::Transaction;
use solana_transaction_status_client_types::{option_serializer::OptionSerializer,
    TransactionConfirmationStatus, UiTransactionEncoding, UiTransactionReturnData};
use std::sync::Arc;
use std::time::Duration;
use tonic::transport::Channel;

pub fn program_id() -> Address { ORDERING_PROGRAM_ID.parse().expect("a valid base58 constant") }

/// Anchor's instruction discriminator: the first eight bytes of `sha256("global:<name>")`.
pub fn discriminator(name: &str) -> [u8; 8] {
    Sha256::digest(format!("global:{name}")).as_slice()[..8].try_into().expect("a sha256 is 32 bytes")
}

/// The relay's counter. Its seeds hold the relay's key, so a new relay key starts a new sequence.
pub fn counter_address(relay: &Address) -> Address {
    Address::find_program_address(&[b"counter", relay.as_ref()], &program_id()).0
}

/// `Initialize`'s accounts: the payer, who must be the relay; the counter; the system program.
/// Its arguments: the relay, the one key that may release locks, and N9's `D` (piece 4), in
/// microseconds of record time since issue #310.
pub fn initialize_instruction(relay: &Address, mediator: &Address, lock_ttl: u64) -> Instruction {
    let mut data = discriminator("initialize").to_vec();
    data.extend_from_slice(relay.as_ref());
    data.extend_from_slice(mediator.as_ref());
    data.extend_from_slice(&lock_ttl.to_le_bytes());
    Instruction {
        program_id: program_id(),
        accounts: vec![
            AccountMeta::new(*relay, true),
            AccountMeta::new(counter_address(relay), false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
        ],
        data,
    }
}

/// The most nullifiers one chain order carries (piece 4, N11). Each costs a 32-byte account key,
/// a one-byte index and 32 bytes of data, and the 1232-byte transaction holds this many beside the
/// receipt. `an_order_of_the_cap_fits_a_transaction_and_one_more_does_not` measures it.
pub const MAX_NULLIFIERS: usize = 10;

/// One held nullifier's lock account: `[b"lock", counter, nullifier]` (piece 4, N10).
pub fn lock_address(counter: &Address, nullifier: &Hash) -> Address {
    Address::find_program_address(&[b"lock", counter.as_ref(), &nullifier.0], &program_id()).0
}

/// A lock account's holder and payer, read from its data: Anchor's 8-byte discriminator, the
/// holder's sequence, the payer's key, the bump, and the record time it was taken at (issue
/// #310). `None` for anything else, a lock written before #310 included.
pub fn lock_of(data: &[u8]) -> Option<(u64, Address)> {
    if data.len() != LOCK_LEN || data[..8] != account_discriminator("Lock") {
        return None;
    }
    let holder = u64::from_le_bytes(data[8..16].try_into().ok()?);
    let payer = Address::new_from_array(data[16..48].try_into().ok()?);
    Some((holder, payer))
}

/// A lock account's length: discriminator, holder, payer, bump, `taken_at`.
pub const LOCK_LEN: usize = 8 + 8 + 32 + 1 + 8;

/// A lock's `taken_at`, the record time in microseconds of the order that took it (issue #310).
pub fn lock_taken_at(data: &[u8]) -> Option<i64> {
    lock_of(data)?;
    Some(i64::from_le_bytes(data[49..57].try_into().ok()?))
}

/// The counter's `lock_ttl`, in microseconds of record time since issue #310: Anchor's
/// discriminator, the relay, `next`, the bump and the mediator come first. `None` for anything
/// that is not a counter.
pub fn counter_lock_ttl(data: &[u8]) -> Option<u64> {
    const AT: usize = 8 + 32 + 8 + 1 + 32;
    if data.len() < AT + 8 || data[..8] != account_discriminator("Counter") { return None; }
    Some(u64::from_le_bytes(data[AT..AT + 8].try_into().ok()?))
}

/// Anchor's account discriminator: the first eight bytes of `sha256("account:<name>")`.
pub fn account_discriminator(name: &str) -> [u8; 8] {
    Sha256::digest(format!("account:{name}")).as_slice()[..8].try_into().expect("a sha256 is 32 bytes")
}

/// What a chain order releases: the request's sequence, and each of its lock accounts with the
/// payer its rent goes back to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChainRelease {
    pub holder: u64,
    pub locks: Vec<(Address, Address)>,
}

/// `Order`'s accounts: the submitter, writable because it pays for every lock it creates; the
/// counter; the instructions sysvar; the system program. Then the release's `(lock, payer)`
/// pairs, then one lock account per nullifier, in the order `nullifiers` lists them.
pub fn order_instruction(submitter: &Address, relay: &Address, root: &Hash, nullifiers: &[Hash],
    release: Option<&ChainRelease>, max_record_time: Option<i64>) -> Instruction
{
    let counter = counter_address(relay);
    let mut data = discriminator("order").to_vec();
    data.extend_from_slice(&root.0);
    data.extend_from_slice(&(nullifiers.len() as u32).to_le_bytes());
    for n in nullifiers { data.extend_from_slice(&n.0); }
    match release {
        Some(r) => { data.push(1); data.extend_from_slice(&r.holder.to_le_bytes()); }
        None => data.push(0),
    }
    match max_record_time {
        Some(t) => { data.push(1); data.extend_from_slice(&t.to_le_bytes()); }
        None => data.push(0),
    }
    let mut accounts = vec![
        AccountMeta::new(*submitter, true),
        AccountMeta::new(counter, false),
        AccountMeta::new_readonly(solana_sdk_ids::sysvar::instructions::ID, false),
        AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
    ];
    for (lock, payer) in release.map(|r| r.locks.as_slice()).unwrap_or_default() {
        accounts.push(AccountMeta::new(*lock, false));
        accounts.push(AccountMeta::new(*payer, false));
    }
    accounts.extend(nullifiers.iter().map(|n| AccountMeta::new(lock_address(&counter, n), false)));
    Instruction { program_id: program_id(), accounts, data }
}

/// The relay's receipt as the program demands it: one signature, every offset inline.
pub fn receipt_instruction(relay: &Address, receipt: &[u8; relay::RECEIPT_LEN], signature: &Signature)
    -> Instruction
{
    let signature: [u8; 64] = (*signature).into();
    solana_ed25519_program::new_ed25519_instruction_with_signature(receipt, &signature, &relay.to_bytes())
}

/// Create the relay's counter, paid for by the relay. A second call fails, because the address
/// already holds an account. Waits for finalized.
///
/// **Not the client's `..._with_spinner_...` form**, which draws a progress bar on stderr. Every
/// binary here writes JSON events to stderr, and a spinner would break that stream.
pub async fn initialize(rpc: &RpcClient, relay: &Keypair, mediator: &Address, lock_ttl: u64)
    -> Result<Signature, OrderError>
{
    let blockhash = rpc.get_latest_blockhash_with_commitment(CommitmentConfig::finalized()).await
        .map_err(chain)?.0;
    let message = Message::new(&[initialize_instruction(&relay.pubkey(), mediator, lock_ttl)],
        Some(&relay.pubkey()));
    let tx = Transaction::new(&[relay], message, blockhash);
    let config = RpcSendTransactionConfig {
        preflight_commitment: Some(CommitmentLevel::Finalized),
        ..RpcSendTransactionConfig::default()
    };
    rpc.send_and_confirm_transaction_with_config(&tx, CommitmentConfig::finalized(), config)
        .await
        .map_err(|e| match e.get_transaction_error() {
            Some(error) => OrderError::Failed { signature: tx.signatures[0].to_string(), error },
            None => chain(e),
        })
}

/// Create the relay's counter unless the chain already holds it. `true` when this call created it.
///
/// **Two guards, and they answer different questions.** The read is the ordinary path: a
/// synchronizer restarting against a live chain finds its counter and sends nothing. The error
/// tolerance covers the start whose confirmation was lost, and the second synchronizer racing the
/// first. `AccountAlreadyInUse` is the system program's error 0, raised by Anchor's `init` in
/// instruction 0, which `a_second_initialize_fails` pins.
///
/// **A counter found is kept as it is**, whatever mediator and `D` it holds: `D` is fixed at
/// initialize (piece 4, N9), and a new relay key starts a new counter. A counter made before the
/// ledger time design's T1 lacks `record_time`, so every order against it fails Anchor's
/// `AccountDidNotDeserialize` (3003); such a counter needs a new relay key or a reset ledger.
pub async fn initialize_if_absent(rpc: &RpcClient, relay: &Keypair, mediator: &Address, lock_ttl: u64)
    -> Result<bool, OrderError>
{
    let counter = counter_address(&relay.pubkey());
    let found = rpc
        .get_account_with_commitment(&counter, CommitmentConfig::finalized())
        .await
        .map_err(chain)?;
    if found.value.is_some() {
        return Ok(false);
    }
    match initialize(rpc, relay, mediator, lock_ttl).await {
        Ok(_) => Ok(true),
        Err(e) if already_created(&e) => Ok(false),
        Err(e) => Err(e),
    }
}

/// The relay's counter's `lock_ttl` as the chain holds it, finalized; `None` when the counter is
/// absent or is not a counter. A synchronizer reads it after `initialize_if_absent`, because a
/// counter found is kept with whatever `D` it was created with (issue #310).
pub async fn read_counter_lock_ttl(rpc: &RpcClient, relay: &Address) -> Result<Option<u64>, OrderError> {
    let found = rpc
        .get_account_with_commitment(&counter_address(relay), CommitmentConfig::finalized())
        .await
        .map_err(chain)?;
    Ok(found.value.and_then(|a| counter_lock_ttl(&a.data)))
}

/// Does this failed `initialize` mean another process created the counter first?
///
/// **A function of its own, because the race that produces it cannot be staged.** Two
/// `initialize_if_absent` calls at once build byte-identical transactions — `initialize` draws
/// no nonce and no salt — so they share one signature and the cluster deduplicates them. Both can
/// then answer `Ok`. A test that raced two calls and asserted that exactly one created would be
/// flaky. Classifying here instead makes the decision testable with no chain at all, while
/// `a_second_initialize_fails` keeps pinning that the chain really produces this error.
pub fn already_created(e: &OrderError) -> bool {
    matches!(e, OrderError::Failed { error, .. } if *error == ALREADY_IN_USE)
}

/// The system program's `AccountAlreadyInUse`, from Anchor's `init` in instruction 0.
/// `a_second_initialize_fails` pins the value.
const ALREADY_IN_USE: solana_transaction_error::TransactionError =
    solana_transaction_error::TransactionError::InstructionError(
        0,
        solana_instruction::error::InstructionError::Custom(0),
    );

fn chain(e: impl std::fmt::Display) -> OrderError { OrderError::Chain(e.to_string()) }

/// How long a submit may wait, and how often it asks.
#[derive(Clone, Debug)]
pub struct Timing {
    /// The bound on one submit, from the relay call to the finalized return data. When it passes
    /// with the transaction unresolved, `submit` returns [`OrderError::Unresolved`].
    pub finality_timeout: Duration,
    /// How often a submit asks for its transaction's status.
    pub poll_interval: Duration,
}

struct Inner {
    id: String,
    keypair: Keypair,
    relay_key: Address,
    members: MemberView,
    relay: RelayClient<Channel>,
    rpc: RpcClient,
    timing: Timing,
}

/// A member's submitter. It clones as a handle onto one keypair, one relay channel and one RPC
/// client.
#[derive(Clone)]
pub struct SolanaOrderer {
    inner: Arc<Inner>,
}

impl SolanaOrderer {
    /// **Membership is checked at each submit, not here** (piece 3). A node is admitted by a
    /// topology transaction, so it may start before it is a member, and its key may change.
    pub fn new(id: String, keypair: Keypair, relay_key: Address, members: MemberView,
        relay: RelayClient<Channel>, rpc: RpcClient, timing: Timing) -> Result<SolanaOrderer, String>
    {
        Ok(SolanaOrderer { inner: Arc::new(Inner { id, keypair, relay_key, members, relay, rpc, timing }) })
    }
}

impl Orderer for SolanaOrderer {
    fn order(&self, item: OrderItem) -> impl Future<Output = Result<u64, OrderError>> + Send {
        let inner = self.inner.clone();
        let OrderItem { sender, envelopes, nullifiers, release, max_record_time } = item;
        async move {
            if sender != inner.id {
                return Err(OrderError::WrongSender { sender, id: inner.id.clone() });
            }
            // N11, before the relay stores anything: a batch it stored for an order the chain
            // cannot hold would wait there for nothing.
            if nullifiers.len() > MAX_NULLIFIERS {
                return Err(OrderError::TooManyNullifiers { count: nullifiers.len(), max: MAX_NULLIFIERS });
            }
            // The program refuses a duplicate too, after a fee and a stored batch.
            if let Some(nullifier) = first_duplicate(&nullifiers) {
                return Err(OrderError::DuplicateNullifier { nullifier });
            }
            let deadline = tokio::time::Instant::now() + inner.timing.finality_timeout;
            inner.order(envelopes, nullifiers, release, max_record_time, deadline).await
        }
    }

    /// The latest finalized slot's block time (the ledger time design, L2 and
    /// Q11): a fresh reading of the cluster's own clock, which the program
    /// stamps as the record time. **A departure from Canton**, which reads the
    /// participant's clock: the cluster's `Clock` is a stake-weighted estimate
    /// that may sit further from any machine's than the tolerance. Slots advance
    /// with no traffic, so the reading moves on a quiet domain too.
    fn domain_time(&self) -> impl Future<Output = Result<i64, OrderError>> + Send {
        let inner = self.inner.clone();
        async move {
            let slot = inner.rpc.get_slot_with_commitment(CommitmentConfig::finalized()).await.map_err(chain)?;
            let seconds = inner.rpc.get_block_time(slot).await.map_err(chain)?;
            seconds.checked_mul(1_000_000)
                .ok_or_else(|| OrderError::Chain(format!("slot {slot}'s block time {seconds} s overflows µs")))
        }
    }
}

/// The first nullifier a list repeats, in list order.
fn first_duplicate(nullifiers: &[Hash]) -> Option<Hash> {
    nullifiers.iter().enumerate().find(|(i, n)| nullifiers[..*i].contains(n)).map(|(_, n)| *n)
}

/// The ordering program's piece 4 errors, numbered from 6000 in declaration order.
/// `tests/program.rs` pins each against the program.
pub const NULLIFIER_HELD: u32 = 6012;
pub const DUPLICATE_NULLIFIER: u32 = 6013;
pub const NOT_THE_MEDIATOR: u32 = 6014;
pub const STALE_RELEASE: u32 = 6015;
/// The ledger time design's L8 error, the program's `OrderedTooLate`.
pub const ORDERED_TOO_LATE: u32 = 6018;
/// Issue #128's D1, the program's `ReceiptExpired`.
pub const RECEIPT_EXPIRED: u32 = 6019;

/// `order` is the transaction's second instruction, after the receipt.
const ORDER_INSTRUCTION: u8 = 1;

impl Inner {
    /// **Two stages, one deadline.** Until the transaction is signed, a timeout proves nothing was
    /// sent. After it, a timeout names the signature, because the order may still land.
    async fn order(&self, envelopes: Vec<Envelope>, nullifiers: Vec<Hash>, release: Option<Release>,
        max_record_time: Option<i64>, deadline: tokio::time::Instant) -> Result<u64, OrderError>
    {
        let holder = release.as_ref().map(|r| r.holder);
        let (tx, last_valid, not_after) = tokio::time::timeout_at(deadline,
            self.prepare(envelopes, &nullifiers, release, max_record_time)).await
            .unwrap_or(Err(OrderError::Unresolved { signature: None }))?;
        let signature = tx.signatures[0];
        let result = tokio::time::timeout_at(deadline, self.send_and_resolve(&tx, last_valid)).await
            .unwrap_or_else(|_| Err(OrderError::Unresolved { signature: Some(signature.to_string()) }));
        match result {
            Err(e) => Err(self.refusal(e, &nullifiers, holder, max_record_time, not_after).await),
            ok => ok,
        }
    }

    /// A failed order whose error is one of the program's piece 4 refusals, as the `OrderError`
    /// the gRPC sequencer would give. Anything else passes through.
    async fn refusal(&self, e: OrderError, nullifiers: &[Hash], holder: Option<u64>,
        max_record_time: Option<i64>, not_after: i64) -> OrderError
    {
        use solana_instruction::error::InstructionError;
        use solana_transaction_error::TransactionError;
        let OrderError::Failed { error: TransactionError::InstructionError(ORDER_INSTRUCTION,
            InstructionError::Custom(code)), .. } = &e else { return e };
        match *code {
            NULLIFIER_HELD => match self.held(nullifiers).await {
                Some(nullifier) => OrderError::Conflict { nullifier },
                None => e,
            },
            DUPLICATE_NULLIFIER => match first_duplicate(nullifiers) {
                Some(nullifier) => OrderError::DuplicateNullifier { nullifier },
                None => e,
            },
            NOT_THE_MEDIATOR => OrderError::NotTheMediator { sender: self.id.clone() },
            STALE_RELEASE => match holder {
                Some(release) => OrderError::StaleRelease { release },
                None => e,
            },
            ORDERED_TOO_LATE => match max_record_time {
                Some(max_record_time) => OrderError::OrderedTooLate { max_record_time },
                None => e,
            },
            RECEIPT_EXPIRED => OrderError::ReceiptExpired { not_after },
            _ => e,
        }
    }

    /// **Which nullifier was held.** The program names none in its error, and it stops at the first
    /// held one in list order, so this reads the lock accounts and names the first that exists.
    /// `None` when the read fails or finds none, and the caller then keeps the raw failure.
    async fn held(&self, nullifiers: &[Hash]) -> Option<Hash> {
        let counter = counter_address(&self.relay_key);
        let addresses: Vec<Address> = nullifiers.iter().map(|n| lock_address(&counter, n)).collect();
        let found = self.rpc.get_multiple_accounts_with_commitment(&addresses, CommitmentConfig::confirmed())
            .await.ok()?.value;
        nullifiers.iter().zip(found).find(|(_, a)| a.is_some()).map(|(n, _)| *n)
    }

    /// The lock accounts a release names, with each one's payer, read at finalized. **A lock that
    /// is gone, or that another request now holds, makes the release stale here**, before the relay
    /// stores anything: the program would refuse it the same way, after a fee.
    async fn release_locks(&self, release: &Release) -> Result<ChainRelease, OrderError> {
        let stale = || OrderError::StaleRelease { release: release.holder };
        if release.nullifiers.is_empty() {
            return Err(stale());
        }
        let counter = counter_address(&self.relay_key);
        let addresses: Vec<Address> = release.nullifiers.iter().map(|n| lock_address(&counter, n)).collect();
        let found = self.rpc
            .get_multiple_accounts_with_commitment(&addresses, CommitmentConfig::finalized())
            .await.map_err(chain)?.value;
        let mut locks = Vec::with_capacity(addresses.len());
        for (address, account) in addresses.into_iter().zip(found) {
            let account = account.ok_or_else(stale)?;
            match lock_of(&account.data) {
                Some((holder, payer)) if account.owner == program_id() && holder == release.holder =>
                    locks.push((address, payer)),
                _ => return Err(stale()),
            }
        }
        Ok(ChainRelease { holder: release.holder, locks })
    }

    /// Store the batch, check the receipt, and sign the order transaction. Also returns the
    /// receipt's deadline, which a `ReceiptExpired` refusal names.
    async fn prepare(&self, envelopes: Vec<Envelope>, nullifiers: &[Hash], release: Option<Release>,
        max_record_time: Option<i64>) -> Result<(Transaction, u64, i64), OrderError>
    {
        let release = match release {
            Some(r) => Some(self.release_locks(&r).await?),
            None => None,
        };
        // T8: the batch is built over the freshest state this node has folded, and binds it.
        let (topology_seq, keys) = self.members.head();
        match keys.key_of(&self.id) {
            Some(key) if *key == self.keypair.pubkey() => {}
            Some(key) => return Err(OrderError::NotAMember(format!(
                "the topology at sequence {topology_seq} gives {} the key {key}, not this keypair's", self.id))),
            None => return Err(OrderError::NotAMember(format!(
                "{} is not a member at topology sequence {topology_seq}", self.id))),
        }
        let members = keys.members().at(topology_seq);
        let salts = fresh_salts(members.leaf_count());
        let root = Batch::new(&members, &salts,
            envelopes.iter().map(|e| (e.recipients.as_slice(), e.payload.as_slice())))
            .map_err(OrderError::Batch)?
            .root();

        let submitter = self.keypair.pubkey();
        let request = StoreRequest {
            submitter: submitter.to_bytes().to_vec(),
            envelopes,
            salts: salts.iter().map(|s| s.to_vec()).collect(),
            signature: self.keypair.sign_message(&relay::store_message(&root)).as_ref().to_vec(),
            topology_seq,
        };
        // **`FailedPrecondition` is the relay behind this node's topology**, which it says rather than
        // judge a batch against a list it has not folded yet. It catches up by reading the chain,
        // so the store is retried; the order's deadline bounds the wait.
        let response = loop {
            match self.relay.clone().store(request.clone()).await {
                Ok(response) => break response.into_inner(),
                Err(status) if status.code() == tonic::Code::FailedPrecondition => {
                    tracing::warn!(node = %self.id, topology_seq, error = %status,
                        "the relay has not folded this batch's topology yet; retrying");
                    tokio::time::sleep(self.timing.poll_interval).await;
                }
                Err(status) => return Err(OrderError::Relay(status)),
            }
        };

        // The relay recomputed the root. A different one is a relay that stored another batch.
        let relay_root = relay::hash_of(&response.root)
            .map_err(|e| OrderError::BadReceipt(format!("the relay's root is unusable: {e}")))?;
        if relay_root != root {
            return Err(OrderError::RelayRootMismatch { ours: root, relay: relay_root });
        }
        // The deadline is the relay's to choose, and the signature covers it, so a relay that
        // signed one value and reported another fails here.
        let receipt = relay::receipt_message(&root, &submitter, response.not_after);
        let signature = relay::signature_of(&response.receipt)
            .map_err(|e| OrderError::BadReceipt(e.to_string()))?;
        // Checked here, where it costs nothing. The chain would refuse it too, after a fee.
        if !signature.verify(self.relay_key.as_ref(), &receipt) {
            return Err(OrderError::BadReceipt("the receipt does not verify under the relay's key".into()));
        }

        let (blockhash, last_valid) = self.rpc
            .get_latest_blockhash_with_commitment(CommitmentConfig::finalized()).await.map_err(chain)?;
        let message = Message::new(
            &[receipt_instruction(&self.relay_key, &receipt, &signature),
              order_instruction(&submitter, &self.relay_key, &root, nullifiers, release.as_ref(),
                  max_record_time)],
            Some(&submitter));
        Ok((Transaction::new(&[&self.keypair], message, blockhash), last_valid, response.not_after))
    }

    async fn send_and_resolve(&self, tx: &Transaction, last_valid: u64) -> Result<u64, OrderError> {
        let tx_signature = tx.signatures[0];

        let config = RpcSendTransactionConfig {
            preflight_commitment: Some(CommitmentLevel::Finalized),
            ..RpcSendTransactionConfig::default()
        };
        if let Err(e) = self.rpc.send_transaction_with_config(tx, config).await {
            // A preflight rejection is final: the RPC simulated the transaction and never
            // forwarded it. Any other error may have come after the transaction reached the
            // cluster, so the status loop below resolves it.
            if let Some(error) = e.get_transaction_error() {
                return Err(OrderError::Failed { signature: tx_signature.to_string(), error });
            }
            tracing::warn!(node = %self.id, signature = %tx_signature, error = %e,
                "sending the order failed; resolving it by signature");
        }
        self.resolve(tx_signature, last_valid).await
    }

    /// Wait until the transaction is finalized or provably never will be.
    ///
    /// **Only two outcomes end the wait without a sequence.** The finalized transaction failed,
    /// or the finalized block height passed the blockhash's last valid height with no status, so
    /// no validator can include it any more. **A failure seen below finalized does not end it**: a
    /// failure on a fork that is abandoned can still land and succeed on another. An RPC error
    /// proves nothing either, so it retries, and the caller's `finality_timeout` bounds the retries.
    async fn resolve(&self, signature: Signature, last_valid: u64) -> Result<u64, OrderError> {
        loop {
            match self.rpc.get_signature_statuses_with_history(&[signature]).await {
                Ok(response) => match response.value.into_iter().next().flatten() {
                    Some(status) if status.confirmation_status == Some(TransactionConfirmationStatus::Finalized) => {
                        if let Some(error) = status.err {
                            return Err(OrderError::Failed { signature: signature.to_string(), error });
                        }
                        if let Some(sequence) = self.sequence_of(&signature).await? {
                            return Ok(sequence);
                        }
                    }
                    Some(_) => {}
                    None => match self.rpc.get_block_height_with_commitment(CommitmentConfig::finalized()).await {
                        Ok(height) if height > last_valid => {
                            return Err(OrderError::Expired { signature: signature.to_string() });
                        }
                        Ok(_) => {}
                        Err(e) => tracing::warn!(node = %self.id, %signature, error = %e,
                            "reading the finalized block height failed; retrying"),
                    },
                },
                Err(e) => tracing::warn!(node = %self.id, %signature, error = %e,
                    "reading the order's status failed; retrying"),
            }
            tokio::time::sleep(self.timing.poll_interval).await;
        }
    }

    /// The sequence of a finalized, successful order, or `None` when the transaction cannot be
    /// read yet. **A read failure retries rather than failing**: the order holds its sequence
    /// already, and reporting an error would report one for a transaction every node applies.
    async fn sequence_of(&self, signature: &Signature) -> Result<Option<u64>, OrderError> {
        let config = RpcTransactionConfig {
            encoding: Some(UiTransactionEncoding::Base64),
            commitment: Some(CommitmentConfig::finalized()),
            max_supported_transaction_version: Some(0),
        };
        let tx = match self.rpc.get_transaction_with_config(signature, config).await {
            Ok(tx) => tx,
            Err(e) => {
                tracing::warn!(node = %self.id, %signature, error = %e,
                    "reading the finalized order failed; retrying");
                return Ok(None);
            }
        };
        let data = match tx.transaction.meta.map(|meta| meta.return_data) {
            Some(OptionSerializer::Some(data)) => Some(data),
            _ => None,
        };
        // Unreachable under the program's rules 3 and 4, which keep `order`'s return data last.
        match data.as_ref().and_then(sequence_from_return_data) {
            Some((sequence, _record_time)) => Ok(Some(sequence)),
            None => Err(OrderError::NoReturnData { signature: signature.to_string() }),
        }
    }
}

/// The sequence and record time `order` returned, read from a transaction's return data: the
/// ordering program's id, and sixteen bytes, a little-endian `u64` then a little-endian `i64`.
/// `None` for anything else.
pub fn sequence_from_return_data(data: &UiTransactionReturnData) -> Option<(u64, i64)> {
    // The RPC's only return-data encoding is base64, so the program id is the one field to check.
    if data.program_id != ORDERING_PROGRAM_ID {
        return None;
    }
    let bytes: [u8; 16] = base64::engine::general_purpose::STANDARD.decode(&data.data.0).ok()?
        .try_into().ok()?;
    let sequence = u64::from_le_bytes(bytes[..8].try_into().expect("eight bytes"));
    let record_time = i64::from_le_bytes(bytes[8..].try_into().expect("eight bytes"));
    Some((sequence, record_time))
}

/// One salt per leaf, from the operating system's RNG.
fn fresh_salts(n: usize) -> Vec<Salt> {
    (0..n).map(|_| {
        let mut salt = [0u8; 32];
        getrandom::fill(&mut salt).expect("the operating system's RNG is available");
        salt
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::relay::MemberKeys;
    use solana_client::rpc_request::RpcRequest;
    use solana_client::rpc_response::{Response, RpcResponseContext};
    use solana_instruction::error::InstructionError;
    use solana_transaction_error::TransactionError;
    use solana_transaction_status_client_types::TransactionStatus;

    fn statuses(confirmation: TransactionConfirmationStatus, err: Option<TransactionError>) -> serde_json::Value {
        let status = TransactionStatus { slot: 1, confirmations: None, status: err.clone().map_or(Ok(()), Err),
            err, confirmation_status: Some(confirmation) };
        serde_json::to_value(Response { context: RpcResponseContext { slot: 1, api_version: None },
            value: vec![Some(status)] }).unwrap()
    }

    /// A finalized transaction whose `order` returned `sequence`, as `getTransaction` answers it.
    fn ordered(sequence: u64) -> serde_json::Value {
        let mut bytes = sequence.to_le_bytes().to_vec();
        bytes.extend_from_slice(&0i64.to_le_bytes());
        serde_json::json!({
            "slot": 2, "blockTime": null, "transaction": ["", "base64"],
            "meta": { "err": null, "status": { "Ok": null }, "fee": 0, "preBalances": [], "postBalances": [],
                "returnData": { "programId": ORDERING_PROGRAM_ID,
                    "data": [base64::engine::general_purpose::STANDARD.encode(bytes), "base64"] } },
        })
    }

    /// An orderer whose RPC answers each method from its queue, in order. No relay call is made.
    fn orderer(mocks: Vec<(RpcRequest, serde_json::Value)>) -> SolanaOrderer {
        let key = Keypair::new();
        let keys = MemberKeys::new([("p1", key.pubkey())]).unwrap();
        let relay = RelayClient::new(tonic::transport::Endpoint::from_static("http://127.0.0.1:9").connect_lazy());
        let rpc = RpcClient::new_mock_with_mocks_map("succeeds", mocks.into_iter().collect());
        SolanaOrderer::new("p1".into(), key, Keypair::new().pubkey(), MemberView::fixed(keys), relay, rpc,
            Timing { finality_timeout: Duration::from_secs(5), poll_interval: Duration::from_millis(1) }).unwrap()
    }

    /// `getSignatureStatuses` for a signature the cluster has not seen.
    fn unseen() -> serde_json::Value {
        serde_json::to_value(Response { context: RpcResponseContext { slot: 1, api_version: None },
            value: vec![None::<TransactionStatus>] }).unwrap()
    }

    /// **Issue #154: a send is still live at its blockhash's last valid height.** The transaction
    /// can land in the block at `last_valid` itself, so a finalized height equal to it must keep
    /// the wait going. Under `>=` this returns `Expired` for an order that then finalizes, and a
    /// caller that resubmits could have one batch sequenced twice. The wait walks the heights
    /// below and at `last_valid`, so `!=` reddens it too. Its pair below shows the height is read.
    #[tokio::test]
    async fn a_send_is_not_expired_at_its_last_valid_height() {
        let last_valid = 100;
        let orderer = orderer(vec![
            (RpcRequest::GetSignatureStatuses, unseen()),
            (RpcRequest::GetBlockHeight, serde_json::json!(last_valid - 1)),
            (RpcRequest::GetSignatureStatuses, unseen()),
            (RpcRequest::GetBlockHeight, serde_json::json!(last_valid)),
            (RpcRequest::GetSignatureStatuses, statuses(TransactionConfirmationStatus::Finalized, None)),
            (RpcRequest::GetTransaction, ordered(7)),
        ]);
        let resolved = tokio::time::timeout(Duration::from_secs(5),
            orderer.inner.resolve(Signature::default(), last_valid)).await.expect("resolve ends");
        assert_eq!(resolved.unwrap(), 7);
    }

    /// **Issue #154: one block past the last valid height, the send has expired.** Under `==` a
    /// poll that first sees a height past `last_valid` would never report `Expired`; here the
    /// next poll would answer the mock's default status instead.
    #[tokio::test]
    async fn a_send_is_expired_one_block_past_its_last_valid_height() {
        let last_valid = 100;
        let orderer = orderer(vec![
            (RpcRequest::GetSignatureStatuses, unseen()),
            (RpcRequest::GetBlockHeight, serde_json::json!(last_valid + 1)),
        ]);
        let resolved = tokio::time::timeout(Duration::from_secs(5),
            orderer.inner.resolve(Signature::default(), last_valid)).await.expect("resolve ends");
        assert!(matches!(resolved, Err(OrderError::Expired { .. })), "{resolved:?}");
    }

    /// **Issue #159: the `Finalized` guard is what keeps a fork's failure from ending the wait.**
    /// The order fails on a fork that is later abandoned, and lands and succeeds on the one that
    /// finalizes. `sequence_of` reads at finalized too, but only on the success path, so without the
    /// guard the confirmed failure would return `Failed` for an order that every node applies.
    #[tokio::test]
    async fn a_failure_seen_below_finalized_does_not_end_the_wait() {
        let failed = TransactionError::InstructionError(ORDER_INSTRUCTION, InstructionError::Custom(NULLIFIER_HELD));
        let orderer = orderer(vec![
            (RpcRequest::GetSignatureStatuses, statuses(TransactionConfirmationStatus::Confirmed, Some(failed))),
            (RpcRequest::GetSignatureStatuses, statuses(TransactionConfirmationStatus::Finalized, None)),
            (RpcRequest::GetTransaction, ordered(7)),
        ]);
        let resolved = tokio::time::timeout(Duration::from_secs(5),
            orderer.inner.resolve(Signature::default(), u64::MAX)).await.expect("resolve ends");
        assert_eq!(resolved.unwrap(), 7);
    }

    /// **Issue #296: a finalized failure ends the wait with `Failed`, carrying the chain's error.**
    /// A failed order has no sequence, so without the return `resolve` would go on to read one
    /// and report something else, or wait for a sequence that never comes.
    #[tokio::test]
    async fn a_failure_seen_at_finalized_ends_the_wait_with_its_error() {
        let failed = TransactionError::InstructionError(ORDER_INSTRUCTION, InstructionError::Custom(6000));
        let orderer = orderer(vec![
            (RpcRequest::GetSignatureStatuses, statuses(TransactionConfirmationStatus::Finalized, Some(failed.clone()))),
        ]);
        let signature = Signature::from([7; 64]);
        let resolved = tokio::time::timeout(Duration::from_secs(5),
            orderer.inner.resolve(signature, u64::MAX)).await.expect("resolve ends");
        match resolved {
            Err(OrderError::Failed { signature: reported, error }) => {
                assert_eq!(reported, signature.to_string());
                assert_eq!(error, failed);
            }
            other => panic!("expected Failed, got {other:?}"),
        }
    }
}
