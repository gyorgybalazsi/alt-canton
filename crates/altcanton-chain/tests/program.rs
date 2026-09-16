//! The ordering program, run on LiteSVM against its committed `.so`.
//!
//! **Every instruction here is built by hand, from bytes.** `anchor-lang` 1.2.0 and `litesvm`
//! 0.16.0 carry different majors of the address type, so no typed encoder spans both, and the
//! production client builds the same bytes the same way.
//!
//! Each rejection asserts its own error code. A test that only asks whether a transaction failed
//! passes for any reason at all, including a mistake in the test.

use litesvm::LiteSVM;
use sha2::{Digest, Sha256};
use solana_address::Address;
use solana_instruction::error::InstructionError;
use solana_instruction::{AccountMeta, Instruction};
use solana_keypair::Keypair;
use solana_message::Message;
use solana_signer::Signer;
use solana_transaction::Transaction;
use solana_transaction_error::TransactionError;

const ORDERING_SO: &[u8] = include_bytes!("fixtures/altcanton_ordering.so");

/// Anchor numbers the program's errors from 6000 in `OrderingError`'s declaration order.
const INITIALIZER_IS_NOT_THE_RELAY: u32 = 6011;
/// Anchor's own `AccountNotSigner`.
const ACCOUNT_NOT_SIGNER: u32 = 3010;
/// Anchor's own `ConstraintSeeds`.
const CONSTRAINT_SEEDS: u32 = 2006;

fn ordering_id() -> Address { altcanton_chain::ORDERING_PROGRAM_ID.parse().unwrap() }

/// Anchor's instruction discriminator: the first eight bytes of `sha256("global:<name>")`.
fn discriminator(name: &str) -> [u8; 8] {
    Sha256::digest(format!("global:{name}")).as_slice()[..8].try_into().unwrap()
}

fn counter_address(relay: &Address) -> Address {
    Address::find_program_address(&[b"counter", relay.as_ref()], &ordering_id()).0
}

fn initialize_ix(payer: &Address, relay: &Address) -> Instruction {
    let mut data = discriminator("initialize").to_vec();
    data.extend_from_slice(relay.as_ref());
    Instruction {
        program_id: ordering_id(),
        accounts: vec![
            AccountMeta::new(*payer, true),
            AccountMeta::new(counter_address(relay), false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
        ],
        data,
    }
}

fn order_ix(submitter: &Address, counter: &Address, root: [u8; 32]) -> Instruction {
    order_ix_with_sysvar(submitter, counter, root, solana_sdk_ids::sysvar::instructions::ID)
}

fn order_ix_with_sysvar(submitter: &Address, counter: &Address, root: [u8; 32], sysvar: Address)
    -> Instruction
{
    let mut data = discriminator("order").to_vec();
    data.extend_from_slice(&root);
    Instruction {
        program_id: ordering_id(),
        accounts: vec![
            AccountMeta::new_readonly(*submitter, true),
            AccountMeta::new(*counter, false),
            AccountMeta::new_readonly(sysvar, false),
        ],
        data,
    }
}

/// The receipt a relay issues: its ed25519 signature over `root ‖ submitter`, in an instruction
/// whose three index fields are `u16::MAX`.
fn receipt_ix(signer: &Keypair, message: &[u8]) -> Instruction {
    let signature: [u8; 64] = signer.sign_message(message).into();
    solana_ed25519_program::new_ed25519_instruction_with_signature(
        message, &signature, &signer.pubkey().to_bytes())
}

fn receipt_message(root: [u8; 32], submitter: &Address) -> Vec<u8> {
    let mut m = root.to_vec();
    m.extend_from_slice(submitter.as_ref());
    m
}

struct Chain {
    svm: LiteSVM,
    relay: Keypair,
    submitter: Keypair,
    counter: Address,
}

impl Chain {
    /// The ordering program loaded, two funded keys, and the relay's counter initialized.
    fn new() -> Chain {
        let mut svm = LiteSVM::new();
        svm.add_program(ordering_id(), ORDERING_SO).unwrap();
        let relay = Keypair::new();
        let submitter = Keypair::new();
        svm.airdrop(&relay.pubkey(), 10_000_000_000).unwrap();
        svm.airdrop(&submitter.pubkey(), 10_000_000_000).unwrap();
        let counter = counter_address(&relay.pubkey());
        let mut chain = Chain { svm, relay, submitter, counter };
        let init = initialize_ix(&chain.relay.pubkey(), &chain.relay.pubkey());
        let relay = chain.relay.insecure_clone();
        chain.send(&relay, &[init], &[]).unwrap();
        chain
    }

    fn send(&mut self, payer: &Keypair, ixs: &[Instruction], others: &[&Keypair])
        -> Result<litesvm::types::TransactionMetadata, TransactionError>
    {
        let mut signers = vec![payer];
        signers.extend_from_slice(others);
        let message = Message::new(ixs, Some(&payer.pubkey()));
        let tx = Transaction::new(&signers, message, self.svm.latest_blockhash());
        let result = self.svm.send_transaction(tx).map_err(|failed| failed.err);
        // Two identical transactions in one blockhash would be a duplicate signature.
        self.svm.expire_blockhash();
        result
    }

    /// A receipt for `root` from this chain's relay, then `order`, signed by the submitter.
    fn order(&mut self, root: [u8; 32]) -> Result<litesvm::types::TransactionMetadata, TransactionError> {
        let submitter = self.submitter.insecure_clone();
        let ixs = [receipt_ix(&self.relay, &receipt_message(root, &submitter.pubkey())),
            order_ix(&submitter.pubkey(), &self.counter, root)];
        self.send(&submitter, &ixs, &[])
    }

    fn next(&self) -> u64 {
        let data = self.svm.get_account(&self.counter).unwrap().data;
        // 8 discriminator bytes, then the 32-byte relay, then `next`.
        u64::from_le_bytes(data[40..48].try_into().unwrap())
    }
}

fn custom(result: Result<litesvm::types::TransactionMetadata, TransactionError>) -> (u8, u32) {
    match result {
        Err(TransactionError::InstructionError(index, InstructionError::Custom(code))) => (index, code),
        other => panic!("expected a custom program error, got {other:?}"),
    }
}

#[test]
fn the_counter_starts_at_zero_and_each_order_returns_its_sequence_little_endian() {
    let mut chain = Chain::new();
    let first = chain.order([1u8; 32]).unwrap();
    assert_eq!(first.return_data.program_id.to_bytes(), ordering_id().to_bytes());
    assert_eq!(first.return_data.data, 0u64.to_le_bytes().to_vec());
    let second = chain.order([2u8; 32]).unwrap();
    assert_eq!(second.return_data.data, 1u64.to_le_bytes().to_vec());
    assert_eq!(chain.next(), 2);
}

/// The error table's row: the address already holds an account. The system program's
/// `AccountAlreadyInUse` is its custom error 0.
#[test]
fn a_second_initialize_fails() {
    let mut chain = Chain::new();
    let relay = chain.relay.insecure_clone();
    let again = initialize_ix(&relay.pubkey(), &relay.pubkey());
    assert_eq!(custom(chain.send(&relay, &[again], &[])), (0, 0));
}

#[test]
fn only_the_relay_may_create_its_counter() {
    let mut chain = Chain::new();
    let intruder = chain.submitter.insecure_clone();
    let relay = Keypair::new().pubkey();
    let init = initialize_ix(&intruder.pubkey(), &relay);
    assert_eq!(custom(chain.send(&intruder, &[init], &[])), (0, INITIALIZER_IS_NOT_THE_RELAY));
}

/// Rule 1: the submitter signs, because a reader maps the signer to a node. Here the relay pays
/// and signs, and the submitter's account travels without a signature.
#[test]
fn an_order_its_submitter_did_not_sign_is_rejected() {
    let mut chain = Chain::new();
    let root = [1u8; 32];
    let submitter = chain.submitter.pubkey();
    let relay = chain.relay.insecure_clone();
    let mut order = order_ix(&submitter, &chain.counter, root);
    order.accounts[0].is_signer = false;
    let ixs = [receipt_ix(&relay, &receipt_message(root, &submitter)), order];
    assert_eq!(custom(chain.send(&relay, &ixs, &[])), (1, ACCOUNT_NOT_SIGNER));
    assert_eq!(chain.next(), 0);
}

/// `Initialize`'s seeds: a counter at any address but the relay's PDA is refused, even when that
/// address signs for its own creation.
#[test]
fn a_counter_created_away_from_its_address_is_refused() {
    let mut chain = Chain::new();
    let relay = Keypair::new();
    chain.svm.airdrop(&relay.pubkey(), 1_000_000_000).unwrap();
    let elsewhere = Keypair::new();
    let mut init = initialize_ix(&relay.pubkey(), &relay.pubkey());
    init.accounts[1] = AccountMeta::new(elsewhere.pubkey(), true);
    assert_eq!(custom(chain.send(&relay, &[init], &[&elsewhere])), (0, CONSTRAINT_SEEDS));
}

/// `Order`'s seeds: a byte-for-byte copy of the counter at another address is refused, so nobody
/// orders against a counter the program did not create.
#[test]
fn an_order_against_a_copied_counter_is_refused() {
    let mut chain = Chain::new();
    let copy = Keypair::new().pubkey();
    let account = chain.svm.get_account(&chain.counter).unwrap();
    chain.svm.set_account(copy, account).unwrap();
    let submitter = chain.submitter.insecure_clone();
    let root = [1u8; 32];
    let ixs = [receipt_ix(&chain.relay, &receipt_message(root, &submitter.pubkey())),
        order_ix(&submitter.pubkey(), &copy, root)];
    assert_eq!(custom(chain.send(&submitter, &ixs, &[])), (1, CONSTRAINT_SEEDS));
}

/// A mismatch between the program's `declare_id!` and this crate's constant would still load: the
/// test harness puts the `.so` wherever it is told. Anchor's entrypoint then refuses every call,
/// which the other tests would report, but not as this. `Anchor.toml` is the third copy, and only
/// this test reads it.
#[test]
fn the_three_copies_of_the_program_address_agree() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../solana-programs/ordering");
    let source = std::fs::read_to_string(format!("{root}/programs/altcanton-ordering/src/lib.rs")).unwrap();
    let anchor = std::fs::read_to_string(format!("{root}/Anchor.toml")).unwrap();
    let id = altcanton_chain::ORDERING_PROGRAM_ID;
    assert_eq!(source.matches(&format!("declare_id!(\"{id}\")")).count(), 1, "declare_id! differs");
    assert_eq!(anchor.matches(&format!("altcanton_ordering = \"{id}\"")).count(), 1, "Anchor.toml differs");
}
