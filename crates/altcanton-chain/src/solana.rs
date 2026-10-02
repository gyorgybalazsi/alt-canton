//! The Solana submitter: an [`Orderer`] that stores a batch at the relay and orders its root on
//! the chain.
//!
//! **Every instruction is built by hand, from bytes.** The workspace never depends on
//! `anchor-lang`, so the discriminators and account lists below mirror the program's
//! `#[derive(Accounts)]` structs, and `tests/program.rs` runs the same bytes on LiteSVM.

use crate::relay::{self, MemberView};
use crate::{OrderError, OrderItem, Orderer, ORDERING_PROGRAM_ID};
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
pub fn initialize_instruction(relay: &Address) -> Instruction {
    let mut data = discriminator("initialize").to_vec();
    data.extend_from_slice(relay.as_ref());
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

/// `Order`'s accounts: the submitter, the counter, the instructions sysvar.
pub fn order_instruction(submitter: &Address, relay: &Address, root: &Hash) -> Instruction {
    let mut data = discriminator("order").to_vec();
    data.extend_from_slice(&root.0);
    Instruction {
        program_id: program_id(),
        accounts: vec![
            AccountMeta::new_readonly(*submitter, true),
            AccountMeta::new(counter_address(relay), false),
            AccountMeta::new_readonly(solana_sdk_ids::sysvar::instructions::ID, false),
        ],
        data,
    }
}

/// The relay's receipt as the program demands it: one signature, every offset inline.
pub fn receipt_instruction(relay: &Address, receipt: &[u8; 64], signature: &Signature) -> Instruction {
    let signature: [u8; 64] = (*signature).into();
    solana_ed25519_program::new_ed25519_instruction_with_signature(receipt, &signature, &relay.to_bytes())
}

/// Create the relay's counter, paid for by the relay. A second call fails, because the address
/// already holds an account. Waits for finalized.
///
/// **Not the client's `..._with_spinner_...` form**, which draws a progress bar on stderr. Every
/// binary here writes JSON events to stderr, and a spinner would break that stream.
pub async fn initialize(rpc: &RpcClient, relay: &Keypair) -> Result<Signature, OrderError> {
    let blockhash = rpc.get_latest_blockhash_with_commitment(CommitmentConfig::finalized()).await
        .map_err(chain)?.0;
    let message = Message::new(&[initialize_instruction(&relay.pubkey())], Some(&relay.pubkey()));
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
pub async fn initialize_if_absent(rpc: &RpcClient, relay: &Keypair) -> Result<bool, OrderError> {
    let counter = counter_address(&relay.pubkey());
    let found = rpc
        .get_account_with_commitment(&counter, CommitmentConfig::finalized())
        .await
        .map_err(chain)?;
    if found.value.is_some() {
        return Ok(false);
    }
    match initialize(rpc, relay).await {
        Ok(_) => Ok(true),
        Err(e) if already_created(&e) => Ok(false),
        Err(e) => Err(e),
    }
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
    /// **Piece 4's fields do not reach the chain yet.** The program takes no nullifiers
    /// and releases nothing until 4-3, so this drops both, and a participant skips the
    /// coverage check on a chain domain until then.
    fn order(&self, item: OrderItem) -> impl Future<Output = Result<u64, OrderError>> + Send {
        let inner = self.inner.clone();
        let OrderItem { sender, envelopes, .. } = item;
        async move {
            if sender != inner.id {
                return Err(OrderError::WrongSender { sender, id: inner.id.clone() });
            }
            let deadline = tokio::time::Instant::now() + inner.timing.finality_timeout;
            inner.order(envelopes, deadline).await
        }
    }

    fn takes_nullifiers(&self) -> bool { false }
}

impl Inner {
    /// **Two stages, one deadline.** Until the transaction is signed, a timeout proves nothing was
    /// sent. After it, a timeout names the signature, because the order may still land.
    async fn order(&self, envelopes: Vec<Envelope>, deadline: tokio::time::Instant) -> Result<u64, OrderError> {
        let (tx, last_valid) = tokio::time::timeout_at(deadline, self.prepare(envelopes)).await
            .unwrap_or(Err(OrderError::Unresolved { signature: None }))?;
        let signature = tx.signatures[0];
        tokio::time::timeout_at(deadline, self.send_and_resolve(&tx, last_valid)).await
            .unwrap_or_else(|_| Err(OrderError::Unresolved { signature: Some(signature.to_string()) }))
    }

    /// Store the batch, check the receipt, and sign the order transaction.
    async fn prepare(&self, envelopes: Vec<Envelope>) -> Result<(Transaction, u64), OrderError> {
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
        let receipt = relay::receipt_message(&root, &submitter);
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
              order_instruction(&submitter, &self.relay_key, &root)],
            Some(&submitter));
        Ok((Transaction::new(&[&self.keypair], message, blockhash), last_valid))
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
            Some(sequence) => Ok(Some(sequence)),
            None => Err(OrderError::NoReturnData { signature: signature.to_string() }),
        }
    }
}

/// The sequence `order` returned, read from a transaction's return data: the ordering program's
/// id, and eight little-endian bytes. `None` for anything else.
pub fn sequence_from_return_data(data: &UiTransactionReturnData) -> Option<u64> {
    // The RPC's only return-data encoding is base64, so the program id is the one field to check.
    if data.program_id != ORDERING_PROGRAM_ID {
        return None;
    }
    let bytes = base64::engine::general_purpose::STANDARD.decode(&data.data.0).ok()?;
    Some(u64::from_le_bytes(bytes.try_into().ok()?))
}

/// One salt per leaf, from the operating system's RNG.
fn fresh_salts(n: usize) -> Vec<Salt> {
    (0..n).map(|_| {
        let mut salt = [0u8; 32];
        getrandom::fill(&mut salt).expect("the operating system's RNG is available");
        salt
    }).collect()
}
