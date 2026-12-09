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

fn initialize_ix(payer: &Address, relay: &Address, mediator: &Address, lock_ttl: u64) -> Instruction {
    let mut data = discriminator("initialize").to_vec();
    data.extend_from_slice(relay.as_ref());
    data.extend_from_slice(mediator.as_ref());
    data.extend_from_slice(&lock_ttl.to_le_bytes());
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
    order_ix_full(submitter, counter, root, &[], None, sysvar, None)
}

/// Piece 4's `order`: the root, the nullifiers and the release in Borsh, and the remaining
/// accounts as the program reads them, the release's `(lock, payer)` pairs first and then one lock
/// per nullifier. The ledger time design's L8 adds `max_record_time` after the release.
fn order_ix_full(submitter: &Address, counter: &Address, root: [u8; 32], nullifiers: &[[u8; 32]],
    release: Option<(u64, &[(Address, Address)])>, sysvar: Address, max_record_time: Option<i64>)
    -> Instruction
{
    let mut data = discriminator("order").to_vec();
    data.extend_from_slice(&root);
    data.extend_from_slice(&(nullifiers.len() as u32).to_le_bytes());
    for n in nullifiers { data.extend_from_slice(n); }
    match release {
        Some((holder, _)) => { data.push(1); data.extend_from_slice(&holder.to_le_bytes()); }
        None => data.push(0),
    }
    match max_record_time {
        Some(t) => { data.push(1); data.extend_from_slice(&t.to_le_bytes()); }
        None => data.push(0),
    }
    let mut accounts = vec![
        AccountMeta::new(*submitter, true),
        AccountMeta::new(*counter, false),
        AccountMeta::new_readonly(sysvar, false),
        AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
    ];
    for (lock, payer) in release.map(|(_, pairs)| pairs).unwrap_or_default() {
        accounts.push(AccountMeta::new(*lock, false));
        accounts.push(AccountMeta::new(*payer, false));
    }
    accounts.extend(nullifiers.iter().map(|n| AccountMeta::new(lock_address(counter, n), false)));
    Instruction { program_id: ordering_id(), accounts, data }
}

fn lock_address(counter: &Address, nullifier: &[u8; 32]) -> Address {
    Address::find_program_address(&[b"lock", counter.as_ref(), nullifier], &ordering_id()).0
}

/// The receipt a relay issues: its ed25519 signature over `root ‖ submitter ‖ not_after`, in an
/// instruction whose three index fields are `u16::MAX`.
fn receipt_ix(signer: &Keypair, message: &[u8]) -> Instruction {
    let signature: [u8; 64] = signer.sign_message(message).into();
    solana_ed25519_program::new_ed25519_instruction_with_signature(
        message, &signature, &signer.pubkey().to_bytes())
}

/// A receipt that never expires, for every test that is not about the deadline.
fn receipt_message(root: [u8; 32], submitter: &Address) -> Vec<u8> {
    receipt_message_until(root, submitter, i64::MAX)
}

/// Issue #128, D1: the deadline is eight little-endian bytes after the submitter, built here by
/// hand so a drift in `altcanton_chain::relay::receipt_message` shows in the cross-check below.
fn receipt_message_until(root: [u8; 32], submitter: &Address, not_after: i64) -> Vec<u8> {
    let mut m = root.to_vec();
    m.extend_from_slice(submitter.as_ref());
    m.extend_from_slice(&not_after.to_le_bytes());
    m
}

struct Chain {
    svm: LiteSVM,
    relay: Keypair,
    submitter: Keypair,
    mediator: Keypair,
    counter: Address,
}

/// N9's `D` at its default, 60 s in microseconds of record time (issue #310).
const LOCK_TTL: u64 = 60_000_000;

impl Chain {
    /// Both programs loaded, three funded keys, and the relay's counter initialized.
    fn new() -> Chain { Chain::with_ttl(LOCK_TTL) }

    fn with_ttl(lock_ttl: u64) -> Chain {
        let mut svm = LiteSVM::new();
        svm.add_program(ordering_id(), ORDERING_SO).unwrap();
        svm.add_program(probe_id(), PROBE_SO).unwrap();
        let relay = Keypair::new();
        let submitter = Keypair::new();
        let mediator = Keypair::new();
        svm.airdrop(&relay.pubkey(), 10_000_000_000).unwrap();
        svm.airdrop(&submitter.pubkey(), 10_000_000_000).unwrap();
        svm.airdrop(&mediator.pubkey(), 10_000_000_000).unwrap();
        let counter = counter_address(&relay.pubkey());
        let mut chain = Chain { svm, relay, submitter, mediator, counter };
        let init = initialize_ix(&chain.relay.pubkey(), &chain.relay.pubkey(), &chain.mediator.pubkey(),
            lock_ttl);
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

    /// `order` with piece 4's arguments, signed by `who` under a receipt for it.
    fn order_as(&mut self, who: &Keypair, root: [u8; 32], nullifiers: &[[u8; 32]],
        release: Option<(u64, &[(Address, Address)])>)
        -> Result<litesvm::types::TransactionMetadata, TransactionError>
    {
        let who = who.insecure_clone();
        let ixs = [receipt_ix(&self.relay, &receipt_message(root, &who.pubkey())),
            order_ix_full(&who.pubkey(), &self.counter, root, nullifiers, release,
                solana_sdk_ids::sysvar::instructions::ID, None)];
        self.send(&who, &ixs, &[])
    }

    /// `order` from the submitter with a `max_record_time` (the ledger time design's L8).
    fn order_until(&mut self, root: [u8; 32], nullifiers: &[[u8; 32]], max_record_time: i64)
        -> Result<litesvm::types::TransactionMetadata, TransactionError>
    {
        let who = self.submitter.insecure_clone();
        let ixs = [receipt_ix(&self.relay, &receipt_message(root, &who.pubkey())),
            order_ix_full(&who.pubkey(), &self.counter, root, nullifiers, None,
                solana_sdk_ids::sysvar::instructions::ID, Some(max_record_time))];
        self.send(&who, &ixs, &[])
    }

    /// `order` from the submitter under a receipt whose deadline is `not_after` (issue #128, D1).
    fn order_by(&mut self, root: [u8; 32], nullifiers: &[[u8; 32]], not_after: i64)
        -> Result<litesvm::types::TransactionMetadata, TransactionError>
    {
        let who = self.submitter.insecure_clone();
        let ixs = [receipt_ix(&self.relay, &receipt_message_until(root, &who.pubkey(), not_after)),
            order_ix_full(&who.pubkey(), &self.counter, root, nullifiers, None,
                solana_sdk_ids::sysvar::instructions::ID, None)];
        self.send(&who, &ixs, &[])
    }

    /// Set the cluster's clock to `seconds` since the Unix epoch.
    fn set_clock(&mut self, seconds: i64) {
        let mut clock: solana_clock::Clock = self.svm.get_sysvar();
        clock.unix_timestamp = seconds;
        self.svm.set_sysvar(&clock);
    }

    /// The counter's last record time: after the discriminator, the relay, `next`, the bump, the
    /// mediator and `lock_ttl`, so at 8 + 32 + 8 + 1 + 32 + 8 = 89.
    fn record_time(&self) -> i64 {
        let data = self.svm.get_account(&self.counter).unwrap().data;
        i64::from_le_bytes(data[89..97].try_into().unwrap())
    }

    /// A lock account's holder and payer, as the production reader parses them.
    fn lock(&self, nullifier: &[u8; 32]) -> Option<(u64, Address)> {
        let account = self.svm.get_account(&lock_address(&self.counter, nullifier))?;
        if account.lamports == 0 { return None; }
        assert_eq!(account.owner, ordering_id());
        Some(altcanton_chain::solana::lock_of(&account.data).expect("a lock account's layout"))
    }

    /// A lock account's `taken_at`, as the production reader parses it (issue #310).
    fn taken_at(&self, nullifier: &[u8; 32]) -> Option<i64> {
        let account = self.svm.get_account(&lock_address(&self.counter, nullifier))?;
        altcanton_chain::solana::lock_taken_at(&account.data)
    }

    /// The counter's `lock_ttl`, as the synchronizer's start guard reads it (issue #310).
    fn lock_ttl(&self) -> Option<u64> {
        altcanton_chain::solana::counter_lock_ttl(&self.svm.get_account(&self.counter).unwrap().data)
    }

    fn lamports(&self, key: &Address) -> u64 {
        self.svm.get_account(key).map(|a| a.lamports).unwrap_or(0)
    }

    fn next(&self) -> u64 {
        let data = self.svm.get_account(&self.counter).unwrap().data;
        // 8 discriminator bytes, then the 32-byte relay, then `next`.
        u64::from_le_bytes(data[40..48].try_into().unwrap())
    }
}

/// `order`'s return data: a `u64` sequence then an `i64` record time, sixteen little-endian bytes.
fn returned(meta: &litesvm::types::TransactionMetadata) -> (u64, i64) {
    let data = &meta.return_data.data;
    assert_eq!(data.len(), 16, "order returns a sequence and a record time");
    (u64::from_le_bytes(data[..8].try_into().unwrap()), i64::from_le_bytes(data[8..].try_into().unwrap()))
}

fn custom(result: Result<litesvm::types::TransactionMetadata, TransactionError>) -> (u8, u32) {
    match result {
        Err(TransactionError::InstructionError(index, InstructionError::Custom(code))) => (index, code),
        other => panic!("expected a custom program error, got {other:?}"),
    }
}

#[test]
fn the_counter_starts_at_zero_and_each_order_returns_its_sequence() {
    let mut chain = Chain::new();
    let first = chain.order([1u8; 32]).unwrap();
    assert_eq!(first.return_data.program_id.to_bytes(), ordering_id().to_bytes());
    assert_eq!(returned(&first).0, 0);
    let second = chain.order([2u8; 32]).unwrap();
    assert_eq!(returned(&second).0, 1);
    assert_eq!(chain.next(), 2);
}

/// The error table's row: the address already holds an account. The system program's
/// `AccountAlreadyInUse` is its custom error 0.
#[test]
fn a_second_initialize_fails() {
    let mut chain = Chain::new();
    let relay = chain.relay.insecure_clone();
    let again = initialize_ix(&relay.pubkey(), &relay.pubkey(), &relay.pubkey(), LOCK_TTL);
    assert_eq!(custom(chain.send(&relay, &[again], &[])), (0, 0));
}

#[test]
fn only_the_relay_may_create_its_counter() {
    let mut chain = Chain::new();
    let intruder = chain.submitter.insecure_clone();
    let relay = Keypair::new().pubkey();
    let init = initialize_ix(&intruder.pubkey(), &relay, &relay, LOCK_TTL);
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
    let mut init = initialize_ix(&relay.pubkey(), &relay.pubkey(), &relay.pubkey(), LOCK_TTL);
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
    let (relay, submitter, mediator) = (Keypair::new(), Keypair::new().pubkey(), Keypair::new().pubkey());
    let root = [7u8; 32];
    assert_eq!(solana::initialize_instruction(&relay.pubkey(), &mediator, 9),
        initialize_ix(&relay.pubkey(), &relay.pubkey(), &mediator, 9));
    let counter = counter_address(&relay.pubkey());
    assert_eq!(solana::order_instruction(&submitter, &relay.pubkey(), &Hash(root), &[], None, None),
        order_ix(&submitter, &counter, root));
    // Piece 4: two nullifiers and a release of two locks with different payers, so a builder that
    // drops either list, reorders the pairs or swaps a lock for its payer differs here.
    let (n1, n2) = ([1u8; 32], [2u8; 32]);
    let pairs = [(Keypair::new().pubkey(), Keypair::new().pubkey()),
        (Keypair::new().pubkey(), Keypair::new().pubkey())];
    let release = solana::ChainRelease { holder: 5, locks: pairs.to_vec() };
    assert_eq!(solana::order_instruction(&submitter, &relay.pubkey(), &Hash(root), &[Hash(n1), Hash(n2)],
            Some(&release), Some(-7)),
        order_ix_full(&submitter, &counter, root, &[n1, n2], Some((5, &pairs)),
            solana_sdk_ids::sysvar::instructions::ID, Some(-7)));
    assert_eq!(solana::lock_address(&counter, &Hash(n1)), lock_address(&counter, &n1));
    let message = receipt_message_until(root, &submitter, -0x0102_0304_0506_0708);
    assert_eq!(altcanton_chain::relay::receipt_message(&Hash(root), &submitter, -0x0102_0304_0506_0708).to_vec(),
        message);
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
    // **The fourth copy.** `just solana-validator` preloads the program from a constant in
    // `scripts/tasks.nu`, which no Rust build can share. Repeating it is only safe because this
    // assertion exists.
    let tasks = std::fs::read_to_string(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../scripts/tasks.nu")).unwrap();
    let id = altcanton_chain::ORDERING_PROGRAM_ID;
    assert_eq!(source.matches(&format!("declare_id!(\"{id}\")")).count(), 1, "declare_id! differs");
    assert_eq!(anchor.matches(&format!("altcanton_ordering = \"{id}\"")).count(), 1, "Anchor.toml differs");
    assert_eq!(tasks.matches(&format!("const ordering_program_id = \"{id}\"")).count(), 1,
        "scripts/tasks.nu differs");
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
    assert_eq!(returned(&meta).0, 0);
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

/// Issue #128: a relay's receipt from before the deadline, `root ‖ submitter`, orders nothing on
/// this program. That is what lets a relay adopt such a batch with a fresh deadline.
#[test]
fn a_receipt_without_a_deadline_is_rejected() {
    let mut chain = Chain::new();
    let submitter = chain.submitter.insecure_clone();
    let root = [1u8; 32];
    let mut message = receipt_message(root, &submitter.pubkey());
    message.truncate(64);
    let ixs = [receipt_ix(&chain.relay, &message), order_ix(&submitter.pubkey(), &chain.counter, root)];
    assert_eq!(custom(chain.send(&submitter, &ixs, &[])), (1, WRONG_RECEIPT_LENGTH));
    assert_eq!(chain.next(), 0);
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
            AccountMeta::new(submitter.pubkey(), true),
            AccountMeta::new(chain.counter, false),
            AccountMeta::new_readonly(solana_sdk_ids::sysvar::instructions::ID, false),
            AccountMeta::new_readonly(ordering_id(), false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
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

// Piece 4: the lock accounts, rules 5 to 7.

const NULLIFIER_HELD: u32 = 6012;
const DUPLICATE_NULLIFIER: u32 = 6013;
const NOT_THE_MEDIATOR: u32 = 6014;
const STALE_RELEASE: u32 = 6015;
const WRONG_LOCK_ACCOUNT: u32 = 6016;

const N1: [u8; 32] = [0x11; 32];
const N2: [u8; 32] = [0x22; 32];

/// The submitter maps these numbers back to `OrderError`s, so its copies must be the program's.
#[test]
fn the_submitters_error_numbers_are_the_programs() {
    use altcanton_chain::solana;
    assert_eq!((solana::NULLIFIER_HELD, solana::DUPLICATE_NULLIFIER, solana::NOT_THE_MEDIATOR,
        solana::STALE_RELEASE), (NULLIFIER_HELD, DUPLICATE_NULLIFIER, NOT_THE_MEDIATOR, STALE_RELEASE));
}

/// Rule 6 takes one lock account per nullifier, held by the order's own sequence and paid for by
/// its submitter, and rule 7 still assigns that sequence.
#[test]
fn an_order_takes_a_lock_per_nullifier_at_its_own_sequence() {
    let mut chain = Chain::new();
    chain.order([1u8; 32]).unwrap();
    let submitter = chain.submitter.insecure_clone();
    let meta = chain.order_as(&submitter, [2u8; 32], &[N1, N2], None).unwrap();
    assert_eq!(returned(&meta).0, 1);
    assert_eq!(chain.lock(&N1), Some((1, submitter.pubkey())));
    assert_eq!(chain.lock(&N2), Some((1, submitter.pubkey())));
    assert_eq!(chain.next(), 2);
}

/// N4: a held nullifier refuses the whole order, and rule 7 coming last leaves the counter where
/// it was. The order's other, free nullifier takes no lock either.
#[test]
fn a_held_nullifier_refuses_the_order_and_assigns_nothing() {
    let mut chain = Chain::new();
    let submitter = chain.submitter.insecure_clone();
    chain.order_as(&submitter, [1u8; 32], &[N1], None).unwrap();
    assert_eq!(custom(chain.order_as(&submitter, [2u8; 32], &[N2, N1], None)), (1, NULLIFIER_HELD));
    assert_eq!(chain.next(), 1);
    assert_eq!(chain.lock(&N2), None);
}

#[test]
fn a_nullifier_declared_twice_in_one_order_is_refused() {
    let mut chain = Chain::new();
    let submitter = chain.submitter.insecure_clone();
    assert_eq!(custom(chain.order_as(&submitter, [1u8; 32], &[N1, N1], None)), (1, DUPLICATE_NULLIFIER));
    assert_eq!(chain.next(), 0);
}

/// The account's address is the check, so an account anywhere else is refused, not trusted.
#[test]
fn a_lock_account_away_from_its_nullifiers_address_is_refused() {
    let mut chain = Chain::new();
    let submitter = chain.submitter.insecure_clone();
    let root = [1u8; 32];
    let mut order = order_ix_full(&submitter.pubkey(), &chain.counter, root, &[N1], None,
        solana_sdk_ids::sysvar::instructions::ID, None);
    *order.accounts.last_mut().unwrap() = AccountMeta::new(lock_address(&chain.counter, &N2), false);
    let ixs = [receipt_ix(&chain.relay, &receipt_message(root, &submitter.pubkey())), order];
    assert_eq!(custom(chain.send(&submitter, &ixs, &[])), (1, WRONG_LOCK_ACCOUNT));
}

/// N8: the mediator's release closes every lock the request holds and refunds its payer, and the
/// nullifiers are free again at once.
#[test]
fn the_mediators_release_closes_the_locks_and_refunds_their_payer() {
    let mut chain = Chain::new();
    let submitter = chain.submitter.insecure_clone();
    chain.order_as(&submitter, [1u8; 32], &[N1, N2], None).unwrap();
    let before = chain.lamports(&submitter.pubkey());
    let rent = chain.lamports(&lock_address(&chain.counter, &N1));
    assert!(rent > 0);
    let pairs = [(lock_address(&chain.counter, &N1), submitter.pubkey()),
        (lock_address(&chain.counter, &N2), submitter.pubkey())];
    let mediator = chain.mediator.insecure_clone();
    chain.order_as(&mediator, [2u8; 32], &[], Some((0, &pairs))).unwrap();
    assert_eq!((chain.lock(&N1), chain.lock(&N2)), (None, None));
    assert_eq!(chain.lamports(&submitter.pubkey()), before + 2 * rent);
    chain.order_as(&submitter, [3u8; 32], &[N1], None).expect("a released nullifier is free");
    assert_eq!(chain.lock(&N1), Some((2, submitter.pubkey())));
}

#[test]
fn only_the_mediator_may_release() {
    let mut chain = Chain::new();
    let submitter = chain.submitter.insecure_clone();
    chain.order_as(&submitter, [1u8; 32], &[N1], None).unwrap();
    let pairs = [(lock_address(&chain.counter, &N1), submitter.pubkey())];
    assert_eq!(custom(chain.order_as(&submitter, [2u8; 32], &[], Some((0, &pairs)))), (1, NOT_THE_MEDIATOR));
    assert_eq!(chain.lock(&N1), Some((0, submitter.pubkey())));
}

/// A release that names another request than the one holding the lock, or names no lock at all,
/// is stale, and a second release of the same locks is stale because they are gone.
#[test]
fn a_release_of_locks_the_request_no_longer_holds_is_stale() {
    let mut chain = Chain::new();
    let submitter = chain.submitter.insecure_clone();
    let mediator = chain.mediator.insecure_clone();
    chain.order_as(&submitter, [1u8; 32], &[N1], None).unwrap();
    let pairs = [(lock_address(&chain.counter, &N1), submitter.pubkey())];
    assert_eq!(custom(chain.order_as(&mediator, [2u8; 32], &[], Some((7, &pairs)))), (1, STALE_RELEASE));
    assert_eq!(custom(chain.order_as(&mediator, [3u8; 32], &[], Some((0, &[])))), (1, STALE_RELEASE));
    chain.order_as(&mediator, [4u8; 32], &[], Some((0, &pairs))).unwrap();
    assert_eq!(custom(chain.order_as(&mediator, [5u8; 32], &[], Some((0, &pairs)))), (1, STALE_RELEASE));
}

/// The refund goes to the payer the lock recorded, never to one the releaser names.
#[test]
fn a_release_naming_another_payer_is_refused() {
    let mut chain = Chain::new();
    let submitter = chain.submitter.insecure_clone();
    let mediator = chain.mediator.insecure_clone();
    chain.order_as(&submitter, [1u8; 32], &[N1], None).unwrap();
    let pairs = [(lock_address(&chain.counter, &N1), mediator.pubkey())];
    assert_eq!(custom(chain.order_as(&mediator, [2u8; 32], &[], Some((0, &pairs)))), (1, WRONG_LOCK_ACCOUNT));
    assert_eq!(chain.lock(&N1), Some((0, submitter.pubkey())));
}

/// N9's boundary, on both sides, in record time (issue #310). With `D` = 3 s, a lock taken at
/// clock 1 000 s still refuses at 1 003 s, exactly `taken_at + D`, and is taken over at 1 004 s,
/// strictly past it (the cluster's clock moves in whole seconds). The takeover records its own
/// `taken_at`, the rent stays with the first payer, and a release by the first holder is then
/// stale.
#[test]
fn a_lock_is_taken_over_only_strictly_past_its_record_time_ttl() {
    let mut chain = Chain::with_ttl(3_000_000);
    let submitter = chain.submitter.insecure_clone();
    let other = Keypair::new();
    chain.svm.airdrop(&other.pubkey(), 1_000_000_000).unwrap();
    chain.set_clock(1_000);
    chain.order_as(&submitter, [1u8; 32], &[N1], None).unwrap();
    assert_eq!(chain.taken_at(&N1), Some(1_000_000_000));
    chain.set_clock(1_003);
    assert_eq!(custom(chain.order_as(&other, [3u8; 32], &[N1], None)), (1, NULLIFIER_HELD));
    chain.set_clock(1_004);
    chain.order([4u8; 32]).unwrap();
    assert_eq!(chain.next(), 2);
    chain.order_as(&other, [5u8; 32], &[N1], None).expect("strictly past taken_at + D, so taken over");
    assert_eq!(chain.lock(&N1), Some((2, submitter.pubkey())));
    assert_eq!(chain.taken_at(&N1), Some(1_004_000_000), "a takeover restarts the lock's clock");
    let pairs = [(lock_address(&chain.counter, &N1), submitter.pubkey())];
    let mediator = chain.mediator.insecure_clone();
    assert_eq!(custom(chain.order_as(&mediator, [6u8; 32], &[], Some((0, &pairs)))), (1, STALE_RELEASE));
    chain.order_as(&mediator, [7u8; 32], &[], Some((2, &pairs))).expect("the new holder's release");
}

/// Issue #310: no count of orders expires a lock. With `D` = 40, the old default read as
/// sequences and now 40 µs, sixty orders at one clock second leave the lock held: every order is
/// stamped the same record time, so none is past `taken_at + D`, another submitter's order of the
/// nullifier is refused, and the holder's release is not stale. Under the old rule the sixtieth
/// order is 40 sequences past the holder and takes the lock over.
#[test]
fn many_orders_inside_the_ttl_do_not_expire_a_lock() {
    let mut chain = Chain::with_ttl(40);
    let submitter = chain.submitter.insecure_clone();
    let other = Keypair::new();
    chain.svm.airdrop(&other.pubkey(), 1_000_000_000).unwrap();
    chain.set_clock(2_000);
    chain.order_as(&submitter, [1u8; 32], &[N1], None).unwrap();
    for i in 0..60u8 {
        let mut root = [9u8; 32];
        root[0] = i;
        chain.order(root).unwrap();
    }
    assert_eq!(chain.next(), 61);
    assert_eq!(custom(chain.order_as(&other, [3u8; 32], &[N1], None)), (1, NULLIFIER_HELD));
    let pairs = [(lock_address(&chain.counter, &N1), submitter.pubkey())];
    let mediator = chain.mediator.insecure_clone();
    chain.order_as(&mediator, [4u8; 32], &[], Some((0, &pairs))).expect("the holder's release is not stale");
    assert_eq!(chain.lock(&N1), None);
}

/// Issue #310: the start guard reads the counter's `lock_ttl` at a fixed offset. It reads back
/// what `initialize` wrote, for the default and for a pre-#310 count of 40, and nothing from a
/// lock account.
#[test]
fn the_counters_lock_ttl_reads_back_at_its_offset() {
    assert_eq!(Chain::new().lock_ttl(), Some(LOCK_TTL));
    assert_eq!(Chain::with_ttl(40).lock_ttl(), Some(40));
    let mut chain = Chain::new();
    let submitter = chain.submitter.insecure_clone();
    chain.order_as(&submitter, [1u8; 32], &[N1], None).unwrap();
    let lock = chain.svm.get_account(&lock_address(&chain.counter, &N1)).unwrap();
    assert_eq!(altcanton_chain::solana::counter_lock_ttl(&lock.data), None);
}

/// Lamports sent to a nullifier's address in advance would make `create_account` fail, and so
/// block that contract for ever. The program tops the account up instead. The runtime refuses a
/// transfer that leaves a new system account below rent exemption, so the cheapest such grief is
/// the minimum for an empty account, and that is what this sends.
#[test]
fn a_nullifier_address_funded_in_advance_still_takes_its_lock() {
    let mut chain = Chain::new();
    let submitter = chain.submitter.insecure_clone();
    let grief = chain.svm.minimum_balance_for_rent_exemption(0);
    chain.svm.airdrop(&lock_address(&chain.counter, &N1), grief).unwrap();
    chain.order_as(&submitter, [1u8; 32], &[N1], None).unwrap();
    assert_eq!(chain.lock(&N1), Some((0, submitter.pubkey())));
}

/// N11's cap, measured: the submitter's own instruction with `MAX_NULLIFIERS` nullifiers runs
/// under the default compute budget. The transaction's size is measured offline, in
/// `solana_orderer_offline.rs`.
#[test]
fn an_order_of_the_cap_runs_within_the_default_compute_budget() {
    use altcanton_chain::solana::{self, MAX_NULLIFIERS};
    use altcanton_validation::Hash;
    let mut chain = Chain::new();
    let submitter = chain.submitter.insecure_clone();
    let nullifiers: Vec<Hash> = (0..MAX_NULLIFIERS as u8).map(|i| Hash([i + 1; 32])).collect();
    let root = [1u8; 32];
    let ixs = [receipt_ix(&chain.relay, &receipt_message(root, &submitter.pubkey())),
        solana::order_instruction(&submitter.pubkey(), &chain.relay.pubkey(), &Hash(root), &nullifiers, None,
            Some(i64::MAX))];
    let meta = chain.send(&submitter, &ixs, &[]).unwrap();
    println!("an order of {MAX_NULLIFIERS} nullifiers consumed {} compute units", meta.compute_units_consumed);
    assert!(meta.compute_units_consumed < 200_000);
    // And the mediator's release of all of them, each lock with its payer.
    let counter = chain.counter;
    let locks = nullifiers.iter().map(|n| (solana::lock_address(&counter, n), submitter.pubkey())).collect();
    let release = solana::ChainRelease { holder: 0, locks };
    let mediator = chain.mediator.insecure_clone();
    let ixs = [receipt_ix(&chain.relay, &receipt_message([2u8; 32], &mediator.pubkey())),
        solana::order_instruction(&mediator.pubkey(), &chain.relay.pubkey(), &Hash([2u8; 32]), &[],
            Some(&release), None)];
    let meta = chain.send(&mediator, &ixs, &[]).unwrap();
    println!("releasing them consumed {} compute units", meta.compute_units_consumed);
}

// The ledger time design: L1's record time and L8's `max_record_time`.

const CLOCK_OUT_OF_RANGE: u32 = 6017;
const ORDERED_TOO_LATE: u32 = 6018;
const SECOND: i64 = 1_000_000;

/// L1: the record time is the cluster's clock in microseconds, returned beside the sequence and
/// kept in the counter.
#[test]
fn an_order_stamps_the_clusters_clock_in_microseconds() {
    let mut chain = Chain::new();
    chain.set_clock(1_796_291_891);
    let meta = chain.order([1u8; 32]).unwrap();
    assert_eq!(returned(&meta), (0, 1_796_291_891 * SECOND));
    assert_eq!(chain.record_time(), 1_796_291_891 * SECOND);
}

/// L1: a clock that goes back does not take the record time with it. The clock moves on, then
/// back below the last stamp, and the next order keeps the last stamp.
#[test]
fn the_record_time_never_goes_backwards() {
    let mut chain = Chain::new();
    chain.set_clock(1_000);
    chain.order([1u8; 32]).unwrap();
    chain.set_clock(1_005);
    assert_eq!(returned(&chain.order([2u8; 32]).unwrap()), (1, 1_005 * SECOND));
    chain.set_clock(990);
    assert_eq!(returned(&chain.order([3u8; 32]).unwrap()), (2, 1_005 * SECOND));
    chain.set_clock(1_006);
    assert_eq!(returned(&chain.order([4u8; 32]).unwrap()), (3, 1_006 * SECOND));
}

/// L8: an order whose record time would pass its `max_record_time` takes no sequence and no lock.
/// At exactly the bound it is ordered, so the comparison is `<=` (a boundary row).
#[test]
fn an_order_past_its_max_record_time_is_refused_and_one_at_it_is_ordered() {
    let mut chain = Chain::new();
    chain.set_clock(2_000);
    assert_eq!(custom(chain.order_until([1u8; 32], &[N1], 2_000 * SECOND - 1)), (1, ORDERED_TOO_LATE));
    assert_eq!((chain.next(), chain.lock(&N1)), (0, None));
    let meta = chain.order_until([1u8; 32], &[N1], 2_000 * SECOND).unwrap();
    assert_eq!(returned(&meta), (0, 2_000 * SECOND));
    assert!(chain.lock(&N1).is_some());
}

/// L8 compares the clamped record time, not the raw clock: a clock that went back cannot let a
/// late order in under an earlier bound.
#[test]
fn max_record_time_is_judged_against_the_clamped_record_time() {
    let mut chain = Chain::new();
    chain.set_clock(3_000);
    chain.order([1u8; 32]).unwrap();
    chain.set_clock(2_000);
    assert_eq!(custom(chain.order_until([2u8; 32], &[], 2_500 * SECOND)), (1, ORDERED_TOO_LATE));
    assert_eq!(chain.next(), 1);
}

// Issue #128, D1: the receipt's deadline.

const RECEIPT_EXPIRED: u32 = 6019;

/// The submitter reads both deadline refusals by these numbers.
#[test]
fn the_submitters_deadline_codes_are_the_programs() {
    use altcanton_chain::solana;
    assert_eq!((solana::ORDERED_TOO_LATE, solana::RECEIPT_EXPIRED), (ORDERED_TOO_LATE, RECEIPT_EXPIRED));
}

/// **An order stamped after its receipt's deadline takes no sequence and no lock; one stamped at
/// exactly the deadline is ordered**, so the comparison is `<=` (a boundary row). A relay deletes a
/// batch nobody ordered only once the chain is past this deadline.
#[test]
fn an_order_past_its_receipt_deadline_is_refused_and_one_at_it_is_ordered() {
    let mut chain = Chain::new();
    chain.set_clock(4_000);
    assert_eq!(custom(chain.order_by([1u8; 32], &[N1], 4_000 * SECOND - 1)), (1, RECEIPT_EXPIRED));
    assert_eq!((chain.next(), chain.lock(&N1)), (0, None));
    let meta = chain.order_by([1u8; 32], &[N1], 4_000 * SECOND).unwrap();
    assert_eq!(returned(&meta), (0, 4_000 * SECOND));
    assert!(chain.lock(&N1).is_some());
}

/// The deadline is judged against the clamped record time, as `max_record_time` is: a clock that
/// went back cannot let an order in under a receipt the chain has already outlived.
#[test]
fn a_receipt_deadline_is_judged_against_the_clamped_record_time() {
    let mut chain = Chain::new();
    chain.set_clock(5_000);
    chain.order([1u8; 32]).unwrap();
    chain.set_clock(4_000);
    assert_eq!(custom(chain.order_by([2u8; 32], &[], 4_500 * SECOND)), (1, RECEIPT_EXPIRED));
    assert_eq!(chain.next(), 1);
}

/// The deadline is signed: a submitter that raises it after the relay signed fails the precompile,
/// before the program runs.
#[test]
fn a_receipt_whose_deadline_was_changed_after_signing_is_rejected() {
    let mut chain = Chain::new();
    chain.set_clock(4_000);
    let submitter = chain.submitter.insecure_clone();
    let root = [1u8; 32];
    let mut receipt = receipt_ix(&chain.relay, &receipt_message_until(root, &submitter.pubkey(), 3_000 * SECOND));
    let at = receipt.data.len() - 8;
    receipt.data[at..].copy_from_slice(&(5_000 * SECOND).to_le_bytes());
    let ixs = [receipt, order_ix(&submitter.pubkey(), &chain.counter, root)];
    let err = chain.send(&submitter, &ixs, &[]).unwrap_err();
    assert!(matches!(err, TransactionError::InstructionError(0, _)), "{err:?}");
    assert_eq!(chain.next(), 0);
}

/// L1: a clock whose seconds overflow microseconds refuses the order rather than wrapping.
#[test]
fn a_clock_beyond_microseconds_refuses_the_order() {
    let mut chain = Chain::new();
    chain.set_clock(i64::MAX / SECOND + 1);
    assert_eq!(custom(chain.order([1u8; 32])), (1, CLOCK_OUT_OF_RANGE));
    assert_eq!(chain.next(), 0);
}
