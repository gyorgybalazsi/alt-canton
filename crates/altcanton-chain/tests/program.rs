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
    /// Both programs loaded, two funded keys, and the relay's counter initialized.
    fn new() -> Chain {
        let mut svm = LiteSVM::new();
        svm.add_program(ordering_id(), ORDERING_SO).unwrap();
        svm.add_program(probe_id(), PROBE_SO).unwrap();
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

/// **The submitter sends exactly the bytes these tests send.** Both build every instruction by
/// hand, so this is what keeps a change to one from passing here while the chain refuses the other.
#[test]
fn the_submitters_instructions_are_the_bytes_these_tests_send() {
    use altcanton_chain::solana;
    use altcanton_validation::Hash;
    let (relay, submitter) = (Keypair::new(), Keypair::new().pubkey());
    let root = [7u8; 32];
    assert_eq!(solana::initialize_instruction(&relay.pubkey()), initialize_ix(&relay.pubkey(), &relay.pubkey()));
    assert_eq!(solana::order_instruction(&submitter, &relay.pubkey(), &Hash(root)),
        order_ix(&submitter, &counter_address(&relay.pubkey()), root));
    let message = receipt_message(root, &submitter);
    assert_eq!(altcanton_chain::relay::receipt_message(&Hash(root), &submitter).to_vec(), message);
    let signature = relay.sign_message(&message);
    assert_eq!(solana::receipt_instruction(&relay.pubkey(), &message.clone().try_into().unwrap(), &signature),
        receipt_ix(&relay, &message));
}

/// A mismatch between the program's `declare_id!` and this crate's constant would still load: the
/// test harness puts the `.so` wherever it is told. Anchor's entrypoint then refuses every call,
/// which the other tests would report, but not as this. `Anchor.toml` is the third copy, and only
/// this test reads it.
#[test]
fn the_four_copies_of_the_program_address_agree() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../solana-programs/ordering");
    let source = std::fs::read_to_string(format!("{root}/programs/altcanton-ordering/src/lib.rs")).unwrap();
    let anchor = std::fs::read_to_string(format!("{root}/Anchor.toml")).unwrap();
    // **The fourth copy.** `xtask` repeats the constant rather than depending on this crate for
    // it: that edge takes xtask's tree from 3 crates to 692, and `cargo xtask` builds itself
    // before every dev task. Repeating it is only safe because this assertion exists.
    let xtask = std::fs::read_to_string(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../xtask/src/main.rs")).unwrap();
    let id = altcanton_chain::ORDERING_PROGRAM_ID;
    assert_eq!(source.matches(&format!("declare_id!(\"{id}\")")).count(), 1, "declare_id! differs");
    assert_eq!(anchor.matches(&format!("altcanton_ordering = \"{id}\"")).count(), 1, "Anchor.toml differs");
    assert_eq!(xtask.matches(&format!("ORDERING_PROGRAM_ID: &str = \"{id}\"")).count(), 1,
        "xtask/src/main.rs differs");
}

// Task 3: the receipt.

const PROBE_SO: &[u8] = include_bytes!("fixtures/altcanton_ordering_probe.so");
const PROBE_ID: &str = "6iwJtxKGZ1HwyW5uqXQZRjKrEkg8fCfA8bqoSMGpfEbV";
const MISSING_RECEIPT: u32 = 6002;
const MALFORMED_RECEIPT: u32 = 6003;
const WRONG_SIGNATURE_COUNT: u32 = 6004;
const RECEIPT_NOT_INLINE: u32 = 6005;
const WRONG_RECEIPT_LENGTH: u32 = 6006;
const WRONG_RELAY: u32 = 6007;
const WRONG_ROOT: u32 = 6008;
const WRONG_SUBMITTER: u32 = 6009;
/// The probe's single error.
const PROBE_REJECTED: u32 = 6000;

fn probe_id() -> Address { PROBE_ID.parse().unwrap() }

/// The probe's address has the same three copies: `PROBE_ID`, the probe's `declare_id!`, and its
/// `Anchor.toml` entry. A mismatch would still load, and the forgery test would then fail at its
/// `.expect`, which names the symptom and not the cause.
#[test]
fn the_three_copies_of_the_probe_address_agree() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../solana-programs/ordering");
    let source = std::fs::read_to_string(format!("{root}/programs/altcanton-ordering-probe/src/lib.rs")).unwrap();
    let anchor = std::fs::read_to_string(format!("{root}/Anchor.toml")).unwrap();
    assert_eq!(source.matches(&format!("declare_id!(\"{PROBE_ID}\")")).count(), 1, "declare_id! differs");
    assert_eq!(anchor.matches(&format!("altcanton_ordering_probe = \"{PROBE_ID}\"")).count(), 1, "Anchor.toml differs");
}

/// The design permits an instruction before `order` besides the receipt, and names a
/// compute-budget instruction as the one a client adds. It sits between the receipt and `order`
/// here, so a check that reads only the instruction just before `order` fails this test.
#[test]
fn an_instruction_between_the_receipt_and_the_order_is_permitted() {
    let mut chain = Chain::new();
    let root = [3u8; 32];
    let submitter = chain.submitter.insecure_clone();
    let mut limit = vec![2u8];
    limit.extend_from_slice(&200_000u32.to_le_bytes());
    let budget = Instruction { program_id: solana_sdk_ids::compute_budget::ID, accounts: vec![], data: limit };
    let ixs = [receipt_ix(&chain.relay, &receipt_message(root, &submitter.pubkey())), budget,
        order_ix(&submitter.pubkey(), &chain.counter, root)];
    let meta = chain.send(&submitter, &ixs, &[]).unwrap();
    assert_eq!(meta.return_data.data, 0u64.to_le_bytes().to_vec());
}

#[test]
fn an_order_with_no_receipt_is_rejected() {
    let mut chain = Chain::new();
    let submitter = chain.submitter.insecure_clone();
    let ixs = [order_ix(&submitter.pubkey(), &chain.counter, [1u8; 32])];
    assert_eq!(custom(chain.send(&submitter, &ixs, &[])), (0, MISSING_RECEIPT));
    assert_eq!(chain.next(), 0);
}

#[test]
fn a_receipt_over_another_root_is_rejected() {
    let mut chain = Chain::new();
    let submitter = chain.submitter.insecure_clone();
    let ixs = [receipt_ix(&chain.relay, &receipt_message([9u8; 32], &submitter.pubkey())),
        order_ix(&submitter.pubkey(), &chain.counter, [1u8; 32])];
    assert_eq!(custom(chain.send(&submitter, &ixs, &[])), (1, WRONG_ROOT));
}

#[test]
fn a_receipt_signed_by_another_key_is_rejected() {
    let mut chain = Chain::new();
    let submitter = chain.submitter.insecure_clone();
    let root = [1u8; 32];
    let stranger = Keypair::new();
    let ixs = [receipt_ix(&stranger, &receipt_message(root, &submitter.pubkey())),
        order_ix(&submitter.pubkey(), &chain.counter, root)];
    assert_eq!(custom(chain.send(&submitter, &ixs, &[])), (1, WRONG_RELAY));
}

/// A receipt is 64 public bytes once it lands, so anyone can lift it. It names its submitter,
/// which is what stops a second key re-ordering the same root.
#[test]
fn a_receipt_lifted_by_another_submitter_is_rejected() {
    let mut chain = Chain::new();
    let root = [1u8; 32];
    let lifter = Keypair::new();
    chain.svm.airdrop(&lifter.pubkey(), 1_000_000_000).unwrap();
    let ixs = [receipt_ix(&chain.relay, &receipt_message(root, &chain.submitter.pubkey())),
        order_ix(&lifter.pubkey(), &chain.counter, root)];
    assert_eq!(custom(chain.send(&lifter, &ixs, &[])), (1, WRONG_SUBMITTER));
}

#[test]
fn a_receipt_over_a_longer_message_is_rejected() {
    let mut chain = Chain::new();
    let submitter = chain.submitter.insecure_clone();
    let root = [1u8; 32];
    let mut message = receipt_message(root, &submitter.pubkey());
    message.push(0);
    let ixs = [receipt_ix(&chain.relay, &message), order_ix(&submitter.pubkey(), &chain.counter, root)];
    assert_eq!(custom(chain.send(&submitter, &ixs, &[])), (1, WRONG_RECEIPT_LENGTH));
}

/// One ed25519 instruction carrying two inline signatures, the relay's first. The precompile
/// verifies both, so only the count pin rejects it.
#[test]
fn a_receipt_with_two_signatures_is_rejected() {
    let mut chain = Chain::new();
    let submitter = chain.submitter.insecure_clone();
    let root = [1u8; 32];
    let message = receipt_message(root, &submitter.pubkey());
    let other = Keypair::new();
    let one = receipt_ix(&chain.relay, &message).data;
    let two = receipt_ix(&other, &message).data;
    // Each single-signature receipt is 2 header bytes, a 14-byte offsets record, then key,
    // signature and message. Two records push every payload offset 14 bytes further.
    let payload = |d: &[u8]| d[16..].to_vec();
    let record = |d: &[u8], shift: u16| {
        let mut r = d[2..16].to_vec();
        for field in [0usize, 4, 8] {
            let v = u16::from_le_bytes([r[field], r[field + 1]]) + shift;
            r[field..field + 2].copy_from_slice(&v.to_le_bytes());
        }
        r
    };
    let first_len = payload(&one).len() as u16;
    let mut data = vec![2u8, 0];
    data.extend(record(&one, 14));
    data.extend(record(&two, 14 + first_len));
    data.extend(payload(&one));
    data.extend(payload(&two));
    let receipt = Instruction { program_id: solana_sdk_ids::ed25519_program::ID, accounts: vec![], data };
    let ixs = [receipt, order_ix(&submitter.pubkey(), &chain.counter, root)];
    assert_eq!(custom(chain.send(&submitter, &ixs, &[])), (1, WRONG_SIGNATURE_COUNT));
}

/// The precompile accepts an instruction with no signatures and no data past its header, so the
/// program reads a receipt too short to hold one offsets record.
#[test]
fn a_receipt_too_short_to_hold_its_offsets_is_rejected() {
    let mut chain = Chain::new();
    let submitter = chain.submitter.insecure_clone();
    let empty = Instruction { program_id: solana_sdk_ids::ed25519_program::ID, accounts: vec![],
        data: vec![0, 0] };
    let ixs = [empty, order_ix(&submitter.pubkey(), &chain.counter, [1u8; 32])];
    assert_eq!(custom(chain.send(&submitter, &ixs, &[])), (1, MALFORMED_RECEIPT));
}

/// The forgery the 2026-09-12 spike proved. Instruction 0 points all three offsets into
/// instruction 1, which carries a stranger's key, signature and message, so the precompile
/// verifies the stranger. Instruction 0's own bytes at those offsets carry the relay's key and
/// the target root. **The control is the first half**: an unpinned check accepts the forgery.
#[test]
fn a_forged_receipt_passes_an_unpinned_check_and_fails_the_pinned_one() {
    let mut chain = Chain::new();
    let submitter = chain.submitter.insecure_clone();
    let root = [1u8; 32];
    let stranger = Keypair::new();
    let decoy = receipt_ix(&stranger, &receipt_message([7u8; 32], &submitter.pubkey()));
    let mut forged = receipt_ix(&chain.relay, &receipt_message(root, &submitter.pubkey()));
    // Point the signature, key and message indices (offsets 4, 8 and 14) at instruction 1. The
    // offsets themselves stay: the decoy lays its data out exactly as the forgery does.
    for at in [4usize, 8, 14] { forged.data[at..at + 2].copy_from_slice(&1u16.to_le_bytes()); }

    let mut unpinned_data = discriminator("order_unpinned").to_vec();
    unpinned_data.extend_from_slice(chain.relay.pubkey().as_ref());
    unpinned_data.extend_from_slice(&root);
    let unpinned = Instruction {
        program_id: probe_id(),
        accounts: vec![AccountMeta::new_readonly(submitter.pubkey(), true),
            AccountMeta::new_readonly(solana_sdk_ids::sysvar::instructions::ID, false)],
        data: unpinned_data,
    };
    chain.send(&submitter, &[forged.clone(), decoy.clone(), unpinned], &[])
        .expect("an unpinned check accepts the forgery");

    let ixs = [forged, decoy, order_ix(&submitter.pubkey(), &chain.counter, root)];
    assert_eq!(custom(chain.send(&submitter, &ixs, &[])), (2, RECEIPT_NOT_INLINE));
    assert_eq!(chain.next(), 0);
}

/// The control's own control: the probe's unpinned check does reject a receipt for another root,
/// so its acceptance above is about the pins and not a check that accepts everything.
#[test]
fn the_unpinned_probe_still_rejects_a_receipt_over_another_root() {
    let mut chain = Chain::new();
    let submitter = chain.submitter.insecure_clone();
    let mut data = discriminator("order_unpinned").to_vec();
    data.extend_from_slice(chain.relay.pubkey().as_ref());
    data.extend_from_slice(&[1u8; 32]);
    let unpinned = Instruction {
        program_id: probe_id(),
        accounts: vec![AccountMeta::new_readonly(submitter.pubkey(), true),
            AccountMeta::new_readonly(solana_sdk_ids::sysvar::instructions::ID, false)],
        data,
    };
    let ixs = [receipt_ix(&chain.relay, &receipt_message([9u8; 32], &submitter.pubkey())), unpinned];
    assert_eq!(custom(chain.send(&submitter, &ixs, &[])), (1, PROBE_REJECTED));
}

// Task 4: rules 3 and 4.

const CALLED_THROUGH_CPI: u32 = 6000;
const INSTRUCTION_FOLLOWS_ORDER: u32 = 6001;
const COUNTER_EXHAUSTED: u32 = 6010;
/// Anchor's own `ConstraintAddress`.
const CONSTRAINT_ADDRESS: u32 = 2012;

#[test]
fn an_order_through_cpi_is_rejected() {
    let mut chain = Chain::new();
    let submitter = chain.submitter.insecure_clone();
    let root = [1u8; 32];
    let mut data = discriminator("call_order").to_vec();
    data.extend_from_slice(&root);
    let call = Instruction {
        program_id: probe_id(),
        accounts: vec![
            AccountMeta::new_readonly(submitter.pubkey(), true),
            AccountMeta::new(chain.counter, false),
            AccountMeta::new_readonly(solana_sdk_ids::sysvar::instructions::ID, false),
            AccountMeta::new_readonly(ordering_id(), false),
        ],
        data,
    };
    let ixs = [receipt_ix(&chain.relay, &receipt_message(root, &submitter.pubkey())), call];
    assert_eq!(custom(chain.send(&submitter, &ixs, &[])), (1, CALLED_THROUGH_CPI));
    assert_eq!(chain.next(), 0);
}

#[test]
fn an_order_followed_by_another_instruction_is_rejected() {
    let mut chain = Chain::new();
    let submitter = chain.submitter.insecure_clone();
    let root = [1u8; 32];
    let receipt = receipt_ix(&chain.relay, &receipt_message(root, &submitter.pubkey()));
    let ixs = [receipt.clone(), order_ix(&submitter.pubkey(), &chain.counter, root), receipt];
    assert_eq!(custom(chain.send(&submitter, &ixs, &[])), (1, INSTRUCTION_FOLLOWS_ORDER));
}

/// Rule 4 reads the instructions sysvar, and a wrong account there must not read as "nothing
/// follows". The accounts struct's address pin rejects it first.
#[test]
fn an_order_given_another_account_for_the_instructions_sysvar_is_rejected() {
    let mut chain = Chain::new();
    let submitter = chain.submitter.insecure_clone();
    let root = [1u8; 32];
    let ixs = [receipt_ix(&chain.relay, &receipt_message(root, &submitter.pubkey())),
        order_ix_with_sysvar(&submitter.pubkey(), &chain.counter, root, solana_sdk_ids::sysvar::clock::ID)];
    assert_eq!(custom(chain.send(&submitter, &ixs, &[])), (1, CONSTRAINT_ADDRESS));
}

#[test]
fn an_exhausted_counter_refuses_to_order() {
    let mut chain = Chain::new();
    let mut account: solana_account::Account = chain.svm.get_account(&chain.counter).unwrap();
    account.data[40..48].copy_from_slice(&u64::MAX.to_le_bytes());
    let counter = chain.counter;
    chain.svm.set_account(counter, account).unwrap();
    assert_eq!(custom(chain.order([1u8; 32])), (1, COUNTER_EXHAUSTED));
}
