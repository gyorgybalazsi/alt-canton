//! The chain reader's parse and its refusals, with no validator and no relay.
//!
//! **One parse test per check.** A stranger's transaction that names the counter is in the
//! history like any other, and each check is what keeps one shape of it from forging a sequence.

use altcanton_chain::reader::{self, parse_order, start_from, Ordered, ReadError, ReaderConfig, Start};
use altcanton_chain::relay::{MemberKeys, MemberView};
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
use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const ROOT: Hash = Hash([7; 32]);
/// The record time every fixture's return data carries: not 0, so a parse that dropped it differs.
const RECORD_TIME: i64 = 1_796_291_891_000_000;

fn return_data(program_id: &str, sequence: u64) -> UiTransactionReturnData {
    use base64::Engine;
    let bytes = [sequence.to_le_bytes(), RECORD_TIME.to_le_bytes()].concat();
    UiTransactionReturnData { program_id: program_id.into(),
        data: (base64::engine::general_purpose::STANDARD.encode(bytes), UiReturnDataEncoding::Base64) }
}

fn ours(sequence: u64) -> UiTransactionReturnData { return_data(altcanton_chain::ORDERING_PROGRAM_ID, sequence) }

/// The submitter's own shape: the relay's receipt, then `order`, with the submitter paying.
fn transaction(submitter: &Address, relay: &Address, order: Instruction) -> VersionedTransaction {
    let receipt = solana::receipt_instruction(relay, &[3; 72], &Signature::from([5; 64]));
    VersionedTransaction::from(Transaction::new_unsigned(Message::new(&[receipt, order], Some(submitter))))
}

#[test]
fn an_order_parses_to_its_sequence_root_and_submitter() {
    let (submitter, relay) = (Address::new_unique(), Address::new_unique());
    let tx = transaction(&submitter, &relay, solana::order_instruction(&submitter, &relay, &ROOT, &[], None, None));
    assert_eq!(parse_order(&tx, false, Some(&ours(258)), &counter_address(&relay)),
        Some(Ordered { sequence: 258, root: ROOT, submitter, nullifiers: vec![], release: None,
            record_time: RECORD_TIME }));
}

#[test]
fn a_failed_order_is_not_an_order() {
    let (submitter, relay) = (Address::new_unique(), Address::new_unique());
    let tx = transaction(&submitter, &relay, solana::order_instruction(&submitter, &relay, &ROOT, &[], None, None));
    assert_eq!(parse_order(&tx, true, Some(&ours(258)), &counter_address(&relay)), None);
}

#[test]
fn the_same_bytes_sent_to_another_program_are_not_an_order() {
    let (submitter, relay) = (Address::new_unique(), Address::new_unique());
    let mut order = solana::order_instruction(&submitter, &relay, &ROOT, &[], None, None);
    order.program_id = Address::new_unique();
    let tx = transaction(&submitter, &relay, order);
    assert_eq!(parse_order(&tx, false, Some(&ours(258)), &counter_address(&relay)), None);
}

/// `order`'s arguments behind `initialize`'s discriminator, so only the discriminator check
/// refuses it.
#[test]
fn another_instruction_of_the_ordering_program_is_not_an_order() {
    let (submitter, relay) = (Address::new_unique(), Address::new_unique());
    let mut order = solana::order_instruction(&submitter, &relay, &ROOT, &[], None, None);
    order.data[..8].copy_from_slice(&solana::discriminator("initialize"));
    let tx = transaction(&submitter, &relay, order);
    assert_eq!(parse_order(&tx, false, Some(&ours(258)), &counter_address(&relay)), None);
}

/// Piece 4's arguments, non-empty, so a parse that dropped either list would differ: two
/// nullifiers in order and a release. A `max_record_time` follows them (the ledger time design's
/// L8), so the parse must read past it to find the end.
#[test]
fn an_order_parses_its_nullifiers_and_release() {
    let (submitter, relay) = (Address::new_unique(), Address::new_unique());
    let nullifiers = vec![Hash([1; 32]), Hash([2; 32])];
    let release = solana::ChainRelease { holder: 0x0102_0304_0506_0708,
        locks: vec![(Address::new_unique(), Address::new_unique())] };
    let tx = transaction(&submitter, &relay,
        solana::order_instruction(&submitter, &relay, &ROOT, &nullifiers, Some(&release), Some(RECORD_TIME)));
    assert_eq!(parse_order(&tx, false, Some(&ours(9)), &counter_address(&relay)),
        Some(Ordered { sequence: 9, root: ROOT, submitter, nullifiers, release: Some(0x0102_0304_0506_0708),
            record_time: RECORD_TIME }));
}

/// A vector whose count runs past the data, and an option tag Borsh does not define, are not
/// `order`'s arguments.
#[test]
fn an_order_whose_arguments_do_not_parse_is_not_an_order() {
    let (submitter, relay) = (Address::new_unique(), Address::new_unique());
    let counter = counter_address(&relay);
    let mut long = solana::order_instruction(&submitter, &relay, &ROOT, &[Hash([1; 32])], None, None);
    long.data[40..44].copy_from_slice(&2u32.to_le_bytes());
    assert_eq!(parse_order(&transaction(&submitter, &relay, long), false, Some(&ours(1)), &counter), None);
    let mut tag = solana::order_instruction(&submitter, &relay, &ROOT, &[], None, None);
    *tag.data.last_mut().unwrap() = 2;
    assert_eq!(parse_order(&transaction(&submitter, &relay, tag), false, Some(&ours(1)), &counter), None);
}

#[test]
fn an_order_with_a_byte_past_its_arguments_is_not_an_order() {
    let (submitter, relay) = (Address::new_unique(), Address::new_unique());
    let mut order = solana::order_instruction(&submitter, &relay, &ROOT, &[], None, None);
    order.data.push(0);
    let tx = transaction(&submitter, &relay, order);
    assert_eq!(parse_order(&tx, false, Some(&ours(258)), &counter_address(&relay)), None);
}

/// Another relay's counter mentions this one as a spare account, which is how the transaction
/// reaches this counter's history at all.
#[test]
fn an_order_against_another_counter_is_not_an_order() {
    let (submitter, relay, other) = (Address::new_unique(), Address::new_unique(), Address::new_unique());
    let mut order = solana::order_instruction(&submitter, &other, &ROOT, &[], None, None);
    order.accounts.push(AccountMeta::new_readonly(counter_address(&relay), false));
    let tx = transaction(&submitter, &relay, order);
    assert_eq!(parse_order(&tx, false, Some(&ours(258)), &counter_address(&relay)), None);
}

/// The payer signs, and the account in the submitter's place does not.
#[test]
fn an_order_whose_submitter_did_not_sign_is_not_an_order() {
    let (submitter, relay, payer) = (Address::new_unique(), Address::new_unique(), Address::new_unique());
    let mut order = solana::order_instruction(&submitter, &relay, &ROOT, &[], None, None);
    order.accounts[0].is_signer = false;
    let tx = transaction(&payer, &relay, order);
    assert_eq!(parse_order(&tx, false, Some(&ours(258)), &counter_address(&relay)), None);
}

/// Every other fixture has the submitter pay the fee, so the submitter sits at key 0 there. Here a
/// second signer pays, and the order still names the account in the submitter's place.
#[test]
fn an_order_paid_for_by_another_signer_is_attributed_to_its_submitter() {
    let (submitter, relay, payer) = (Address::new_unique(), Address::new_unique(), Address::new_unique());
    let tx = transaction(&payer, &relay, solana::order_instruction(&submitter, &relay, &ROOT, &[], None, None));
    assert_eq!(tx.message.static_account_keys()[0], payer, "the payer is the first key");
    assert_eq!(parse_order(&tx, false, Some(&ours(7)), &counter_address(&relay)),
        Some(Ordered { sequence: 7, root: ROOT, submitter, nullifiers: vec![], release: None,
            record_time: RECORD_TIME }));
}

#[test]
fn an_order_without_the_ordering_programs_return_data_is_not_an_order() {
    let (submitter, relay) = (Address::new_unique(), Address::new_unique());
    let tx = transaction(&submitter, &relay, solana::order_instruction(&submitter, &relay, &ROOT, &[], None, None));
    let counter = counter_address(&relay);
    assert_eq!(parse_order(&tx, false, None, &counter), None);
    let theirs = return_data(&Address::new_unique().to_string(), 258);
    assert_eq!(parse_order(&tx, false, Some(&theirs), &counter), None);
}

/// The synchronizer's subscription carries no signature, so its messages reach the apply loop
/// with no cursor, and the store then holds none.
#[test]
fn a_sequenced_message_becomes_a_delivery_with_no_cursor() {
    let message = altcanton_proto::SequencedMessage { sequence: 3, sender: "p1".into(), envelopes: vec![],
        domain: "domain-a".into(), nullifiers: vec![], release: None, record_time: 0 };
    assert_eq!(Delivery::from(message.clone()), Delivery { message, cursor: None, root: None });
}

/// Nothing listens at this address.
const NOWHERE: &str = "http://127.0.0.1:9";

fn config(id: &str, keypair: Keypair, keys: MemberKeys, relay_uri: &str) -> ReaderConfig {
    ReaderConfig { id: id.into(), keypair, relay_key: Address::new_unique(), members: MemberView::fixed(keys),
        relay_uri: relay_uri.into(), relay_tls: None, rpc_url: NOWHERE.into(), poll_interval: Duration::from_millis(50),
        fetch_timeout: Duration::from_millis(300), domain: "default".into(), own_leaves_from: 0 }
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

/// A writer the test can read back. `tracing_subscriber` accepts any
/// `Fn() -> impl Write` as its writer factory, so a clone per event is enough.
#[derive(Clone)]
struct Buffer(Arc<Mutex<Vec<u8>>>);

impl Write for Buffer {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        // Qualified, unlike `mediator_events.rs`'s copy: `serve_absent_account` below needs
        // `AsyncWriteExt`, and that trait also gives `Vec<u8>` a `write`.
        std::io::Write::write(&mut *self.0.lock().unwrap(), bytes)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn events(buffer: &Buffer) -> Vec<serde_json::Value> {
    let captured = String::from_utf8(buffer.0.lock().unwrap().clone()).unwrap();
    captured
        .lines()
        .map(|line| serde_json::from_str(line).expect("every line is one JSON object"))
        .collect()
}

fn with_message<'a>(events: &'a [serde_json::Value], message: &str) -> Vec<&'a serde_json::Value> {
    events.iter().filter(|e| e["fields"]["message"] == message).collect()
}

/// An RPC endpoint that answers every call with "no such account", which is what a
/// `getAccountInfo` on a counter nobody has created reads as.
///
/// **It accepts in a loop, and it writes the HTTP framing.** `RpcClient` opens more than one
/// connection, so a task that serves one and exits leaves the next call hanging; and without a
/// `Content-Length` the client waits for a body that never ends. Either omission makes the test
/// below fail on its fetch timeout rather than on its assertion.
async fn serve_absent_account() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            tokio::spawn(async move {
                let body = r#"{"jsonrpc":"2.0","result":{"context":{"apiVersion":"4.2.2","slot":1},"value":null},"id":1}"#;
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
                let mut buf = Vec::new();
                // Read each request whole and discard it: a client that cannot write its body may
                // never read the response.
                while let Some(end) = read_request(&mut socket, &mut buf).await {
                    buf.drain(..end);
                    if socket.write_all(response.as_bytes()).await.is_err() { return; }
                }
            });
        }
    });
    format!("http://{addr}")
}

/// The length of the first whole request in `buf`, reading more as needed. `None` at end of stream.
async fn read_request(socket: &mut tokio::net::TcpStream, buf: &mut Vec<u8>) -> Option<usize> {
    loop {
        if let Some(split) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&buf[..split]).to_ascii_lowercase();
            let len: usize = head.lines().find_map(|l| l.strip_prefix("content-length:"))
                .map(|v| v.trim().parse().unwrap()).unwrap_or(0);
            if buf.len() >= split + 4 + len { return Some(split + 4 + len); }
        }
        let mut chunk = [0u8; 8192];
        match socket.read(&mut chunk).await {
            Ok(0) | Err(_) => return None,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
}

/// **A counter that does not exist reads as 0, and says so once.** A participant may start
/// before the synchronizer calls `initialize`, and a `--relay-key` naming the wrong relay looks
/// exactly the same. The WARN names the address this node derived, which is the only thing that
/// tells an operator the two apart.
#[tokio::test]
async fn a_missing_counter_warns_once_and_names_the_address_it_derived() {
    // **`with_writer` takes a `MakeWriter`, not a writer.** Every event test here passes a
    // closure that clones the buffer, and `Buffer` itself implements only `std::io::Write`.
    // `with_writer(buffer.clone())` does not compile.
    let buffer = Buffer(std::sync::Arc::new(std::sync::Mutex::new(Vec::new())));
    let writer = buffer.clone();
    let subscriber = tracing_subscriber::fmt()
        .json()
        .with_max_level(tracing::Level::WARN)
        .with_writer(move || writer.clone())
        .finish();
    // `set_default`, not `set_global_default`, so this test can share its file with the
    // others. CLAUDE.md records why a `set_global_default` test needs a file to itself.
    let _guard = tracing::subscriber::set_default(subscriber);

    // An RPC endpoint that answers "no such account" for every getAccountInfo.
    let url = serve_absent_account().await;
    let relay = Address::new_unique();
    // **`config` already exists** above. It hard-codes `relay_key` and `rpc_url`, so this test
    // overrides both rather than adding a second helper.
    let keypair = Keypair::new();
    let keys = MemberKeys::new([("p1", keypair.pubkey())]).unwrap();
    let mut config = config("p1", keypair.insecure_clone(), keys, NOWHERE);
    config.relay_key = relay;
    config.rpc_url = url;
    let counter = altcanton_chain::solana::counter_address(&relay);

    // `read` at `Live` reads the counter, so it is what reaches the WARN.
    let _stream = altcanton_chain::reader::read(config, Start::Live).await.unwrap();

    // `events` and `with_message` are free functions in this idiom, not methods.
    let events = events(&buffer);
    let warns = with_message(&events, "no ordering counter at this address yet");
    assert_eq!(warns.len(), 1, "{events:#?}");
    assert_eq!(warns[0]["fields"]["counter"], counter.to_string());
    assert_eq!(warns[0]["fields"]["node"], "p1");
}

/// **Where a store's watermark says the reader begins.** `on_chain` in the participant binary
/// reads it, and no test runs a binary, so the decision lives here where one can.
#[test]
fn a_fresh_store_starts_at_genesis() {
    assert_eq!(start_from(-1, None).unwrap(), Start::Genesis);
}

#[test]
fn a_store_with_a_signature_resumes_after_it() {
    let signature = Signature::from([9; 64]).to_string();
    let start = start_from(41, Some(&signature)).unwrap();
    assert_eq!(start, Start::After { next: 42, signature: signature.parse().unwrap() });
}

/// A store applied under `--ordering grpc` has a watermark and no signature.
#[test]
fn a_watermark_with_no_signature_is_refused_and_says_why() {
    let e = start_from(41, None).unwrap_err();
    assert!(e.contains("written under --ordering grpc"), "{e}");
    assert!(e.contains("41"), "{e}");
}

/// The synchronizer's `--relay-key` names the key its own `--relay-keypair` holds, and
/// `altcanton-sync/src/main.rs::on_chain` refuses the start-up when it does not. The comparison
/// lives here because this crate already names `Address`, and no test runs a binary.
#[test]
fn a_relay_key_that_matches_the_keypair_passes() {
    let key = Address::new_unique();
    assert!(altcanton_chain::config::check_relay_key(&key, &key).is_ok());
}

#[test]
fn a_relay_key_that_disagrees_with_the_keypair_names_both() {
    let (configured, held) = (Address::new_unique(), Address::new_unique());
    let e = altcanton_chain::config::check_relay_key(&configured, &held).unwrap_err();
    assert_eq!(e, format!("--relay-key names {configured}, and --relay-keypair holds {held}"));
}
