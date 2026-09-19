//! The chain reader's parse and its refusals, with no validator and no relay.
//!
//! **One parse test per check.** A stranger's transaction that names the counter is in the
//! history like any other, and each check is what keeps one shape of it from forging a sequence.

use altcanton_chain::reader::{self, parse_order, Ordered, ReadError, ReaderConfig, Start};
use altcanton_chain::relay::MemberKeys;
use altcanton_chain::solana::{self, counter_address};
use altcanton_chain::Delivery;
use altcanton_validation::Hash;
use solana_address::Address;
use solana_instruction::{AccountMeta, Instruction};
use solana_keypair::Keypair;
use solana_message::Message;
use solana_signature::Signature;
use solana_signer::Signer;
use solana_transaction::versioned::VersionedTransaction;
use solana_transaction::Transaction;
use solana_transaction_status_client_types::{UiReturnDataEncoding, UiTransactionReturnData};
use std::time::{Duration, Instant};

const ROOT: Hash = Hash([7; 32]);

fn return_data(program_id: &str, sequence: u64) -> UiTransactionReturnData {
    use base64::Engine;
    UiTransactionReturnData { program_id: program_id.into(),
        data: (base64::engine::general_purpose::STANDARD.encode(sequence.to_le_bytes()), UiReturnDataEncoding::Base64) }
}

fn ours(sequence: u64) -> UiTransactionReturnData { return_data(altcanton_chain::ORDERING_PROGRAM_ID, sequence) }

/// The submitter's own shape: the relay's receipt, then `order`, with the submitter paying.
fn transaction(submitter: &Address, relay: &Address, order: Instruction) -> VersionedTransaction {
    let receipt = solana::receipt_instruction(relay, &[3; 64], &Signature::from([5; 64]));
    VersionedTransaction::from(Transaction::new_unsigned(Message::new(&[receipt, order], Some(submitter))))
}

#[test]
fn an_order_parses_to_its_sequence_root_and_submitter() {
    let (submitter, relay) = (Address::new_unique(), Address::new_unique());
    let tx = transaction(&submitter, &relay, solana::order_instruction(&submitter, &relay, &ROOT));
    assert_eq!(parse_order(&tx, false, Some(&ours(258)), &counter_address(&relay)),
        Some(Ordered { sequence: 258, root: ROOT, submitter }));
}

#[test]
fn a_failed_order_is_not_an_order() {
    let (submitter, relay) = (Address::new_unique(), Address::new_unique());
    let tx = transaction(&submitter, &relay, solana::order_instruction(&submitter, &relay, &ROOT));
    assert_eq!(parse_order(&tx, true, Some(&ours(258)), &counter_address(&relay)), None);
}

#[test]
fn the_same_bytes_sent_to_another_program_are_not_an_order() {
    let (submitter, relay) = (Address::new_unique(), Address::new_unique());
    let mut order = solana::order_instruction(&submitter, &relay, &ROOT);
    order.program_id = Address::new_unique();
    let tx = transaction(&submitter, &relay, order);
    assert_eq!(parse_order(&tx, false, Some(&ours(258)), &counter_address(&relay)), None);
}

/// `initialize`'s discriminator followed by 32 bytes has `order`'s length, so only the
/// discriminator check refuses it.
#[test]
fn another_instruction_of_the_ordering_program_is_not_an_order() {
    let (submitter, relay) = (Address::new_unique(), Address::new_unique());
    let mut order = solana::order_instruction(&submitter, &relay, &ROOT);
    order.data[..8].copy_from_slice(&solana::discriminator("initialize"));
    let tx = transaction(&submitter, &relay, order);
    assert_eq!(parse_order(&tx, false, Some(&ours(258)), &counter_address(&relay)), None);
}

#[test]
fn an_order_whose_data_is_not_forty_bytes_is_not_an_order() {
    let (submitter, relay) = (Address::new_unique(), Address::new_unique());
    let mut order = solana::order_instruction(&submitter, &relay, &ROOT);
    order.data.push(0);
    let tx = transaction(&submitter, &relay, order);
    assert_eq!(parse_order(&tx, false, Some(&ours(258)), &counter_address(&relay)), None);
}

/// Another relay's counter mentions this one as a spare account, which is how the transaction
/// reaches this counter's history at all.
#[test]
fn an_order_against_another_counter_is_not_an_order() {
    let (submitter, relay, other) = (Address::new_unique(), Address::new_unique(), Address::new_unique());
    let mut order = solana::order_instruction(&submitter, &other, &ROOT);
    order.accounts.push(AccountMeta::new_readonly(counter_address(&relay), false));
    let tx = transaction(&submitter, &relay, order);
    assert_eq!(parse_order(&tx, false, Some(&ours(258)), &counter_address(&relay)), None);
}

/// The payer signs, and the account in the submitter's place does not.
#[test]
fn an_order_whose_submitter_did_not_sign_is_not_an_order() {
    let (submitter, relay, payer) = (Address::new_unique(), Address::new_unique(), Address::new_unique());
    let mut order = solana::order_instruction(&submitter, &relay, &ROOT);
    order.accounts[0].is_signer = false;
    let tx = transaction(&payer, &relay, order);
    assert_eq!(parse_order(&tx, false, Some(&ours(258)), &counter_address(&relay)), None);
}

/// Every other fixture has the submitter pay the fee, so the submitter sits at key 0 there. Here a
/// second signer pays, and the order still names the account in the submitter's place.
#[test]
fn an_order_paid_for_by_another_signer_is_attributed_to_its_submitter() {
    let (submitter, relay, payer) = (Address::new_unique(), Address::new_unique(), Address::new_unique());
    let tx = transaction(&payer, &relay, solana::order_instruction(&submitter, &relay, &ROOT));
    assert_eq!(tx.message.static_account_keys()[0], payer, "the payer is the first key");
    assert_eq!(parse_order(&tx, false, Some(&ours(7)), &counter_address(&relay)),
        Some(Ordered { sequence: 7, root: ROOT, submitter }));
}

#[test]
fn an_order_without_the_ordering_programs_return_data_is_not_an_order() {
    let (submitter, relay) = (Address::new_unique(), Address::new_unique());
    let tx = transaction(&submitter, &relay, solana::order_instruction(&submitter, &relay, &ROOT));
    let counter = counter_address(&relay);
    assert_eq!(parse_order(&tx, false, None, &counter), None);
    let theirs = return_data(&Address::new_unique().to_string(), 258);
    assert_eq!(parse_order(&tx, false, Some(&theirs), &counter), None);
}

/// The synchronizer's subscription carries no signature, so its messages reach the apply loop
/// with no cursor, and the store then holds none.
#[test]
fn a_sequenced_message_becomes_a_delivery_with_no_cursor() {
    let message = altcanton_proto::SequencedMessage { sequence: 3, sender: "p1".into(), envelopes: vec![] };
    assert_eq!(Delivery::from(message.clone()), Delivery { message, cursor: None });
}

/// Nothing listens at this address.
const NOWHERE: &str = "http://127.0.0.1:9";

fn config(id: &str, keypair: Keypair, keys: MemberKeys, relay_uri: &str) -> ReaderConfig {
    ReaderConfig { id: id.into(), keypair, relay_key: Address::new_unique(), members: keys,
        relay_uri: relay_uri.into(), rpc_url: NOWHERE.into(), poll_interval: Duration::from_millis(50),
        fetch_timeout: Duration::from_millis(300) }
}

#[tokio::test]
async fn a_reader_whose_id_the_map_does_not_name_is_refused() {
    let keys = MemberKeys::new([("p2", Keypair::new().pubkey())]).unwrap();
    let err = reader::read(config("p1", Keypair::new(), keys, NOWHERE), Start::Live).await.err().unwrap();
    assert!(matches!(&err, ReadError::Config(m) if m.contains("does not name p1")), "{err}");
}

#[tokio::test]
async fn a_reader_whose_keypair_is_not_its_ids_key_is_refused() {
    let keys = MemberKeys::new([("p1", Keypair::new().pubkey())]).unwrap();
    let err = reader::read(config("p1", Keypair::new(), keys, NOWHERE), Start::Live).await.err().unwrap();
    assert!(matches!(&err, ReadError::Config(m) if m.contains("not this keypair's")), "{err}");
}

#[tokio::test]
async fn a_relay_uri_that_does_not_parse_is_refused() {
    let key = Keypair::new();
    let keys = MemberKeys::new([("p1", key.pubkey())]).unwrap();
    let err = reader::read(config("p1", key, keys, "not a uri"), Start::Live).await.err().unwrap();
    assert!(matches!(&err, ReadError::Config(m) if m.contains("--relay not a uri")), "{err}");
}

/// A live start reads the counter before it returns, and an unreachable chain fails that read
/// once the fetch timeout has passed.
#[tokio::test]
async fn a_live_start_on_an_unreachable_chain_stops_at_the_fetch_timeout() {
    let key = Keypair::new();
    let keys = MemberKeys::new([("p1", key.pubkey())]).unwrap();
    let started = Instant::now();
    // The outer timeout turns a start that retries for ever into a failure instead of a hang.
    let err = tokio::time::timeout(Duration::from_secs(5), reader::read(config("p1", key, keys, NOWHERE), Start::Live))
        .await.expect("the fetch timeout must bound a live start on an unreachable chain").err().unwrap();
    assert!(matches!(err, ReadError::Unreadable { .. }), "{err}");
    assert!(started.elapsed() >= Duration::from_millis(250), "it retried for {:?}", started.elapsed());
}

/// A resumed start reads nothing before it returns, so the same fault arrives on the stream.
#[tokio::test]
async fn a_resumed_start_on_an_unreachable_chain_ends_its_stream_at_the_fetch_timeout() {
    use tokio_stream::StreamExt;
    let key = Keypair::new();
    let keys = MemberKeys::new([("p1", key.pubkey())]).unwrap();
    let start = Start::After { next: 4, signature: Signature::from([9; 64]) };
    let started = Instant::now();
    let mut stream = reader::read(config("p1", key, keys, NOWHERE), start).await.unwrap();
    let first = tokio::time::timeout(Duration::from_secs(5), stream.next()).await
        .expect("the fetch timeout must bound an unreachable chain").unwrap();
    assert!(matches!(first, Err(ReadError::Unreadable { .. })), "{first:?}");
    assert!(started.elapsed() >= Duration::from_millis(250), "it retried for {:?}", started.elapsed());
    assert!(stream.next().await.is_none(), "a stop ends the stream");
}
