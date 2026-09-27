use altcanton_model::PartyId;
use altcanton_sync::SyncConfig;

#[test]
fn parses_listen() {
    let c = SyncConfig::parse(["--listen", "127.0.0.1:50051", "--party-map", "alice=p1"]
        .into_iter().map(String::from)).unwrap();
    assert_eq!(c.listen, "127.0.0.1:50051");
}

#[test]
fn missing_listen_errors() {
    assert!(SyncConfig::parse(std::iter::empty::<String>()).is_err());
}

#[test]
fn unknown_arg_errors() {
    let err = SyncConfig::parse(["--nope", "x"].into_iter().map(String::from)).unwrap_err();
    assert!(err.contains("--nope"));
}

#[test]
fn the_four_settings_parse_with_their_defaults() {
    let cfg = SyncConfig::parse(["--listen", "127.0.0.1:9000", "--party-map", "alice=p1,bob=p2"]
        .map(String::from)).unwrap();
    assert_eq!(cfg.deadline_offset, 20);
    assert_eq!(cfg.deadline_backstop_ms, 30_000);
    assert_eq!(cfg.mediator, "mediator");
    assert_eq!(cfg.parties.hosts(&PartyId("alice".into()), 0), Some("p1"));
}

/// **Every setting carries a value that is not its default, and no two are
/// equal.** The test above asserts the defaults, and a default is exactly what a
/// broken parse arm produces. Measured: with `--deadline-offset` assigning to
/// `deadline_backstop_ms`, the other seven tests in this file stayed green, and
/// this one and its sibling below were the two that failed. Distinct non-default
/// values are what tell the two flags apart.
#[test]
fn each_setting_takes_the_value_its_own_flag_carries() {
    let cfg = SyncConfig::parse(["--listen", "127.0.0.1:9000", "--party-map", "alice=p1",
        "--deadline-offset", "7", "--deadline-backstop-ms", "1234", "--mediator", "m0"]
        .map(String::from)).unwrap();
    assert_eq!(cfg.deadline_offset, 7);
    assert_eq!(cfg.deadline_backstop_ms, 1234);
    assert_eq!(cfg.mediator, "m0");
    assert_eq!(cfg.listen, "127.0.0.1:9000");
}

/// The mediator's own view drops `listen` and carries the other four unchanged.
/// Without this, `mediator_config` could return the defaults and every test
/// above would still pass, because none of them reads it.
#[test]
fn the_mediator_config_carries_the_settings_and_not_the_listen_address() {
    let cfg = SyncConfig::parse(["--listen", "127.0.0.1:9000", "--party-map", "alice=p1",
        "--deadline-offset", "7", "--deadline-backstop-ms", "1234", "--mediator", "m0"]
        .map(String::from)).unwrap();
    let m = cfg.mediator_config();
    assert_eq!(m.deadline_offset, 7);
    assert_eq!(m.deadline_backstop_ms, 1234);
    assert_eq!(m.mediator, "m0");
    assert_eq!(m.parties.hosts(&PartyId("alice".into()), 0), Some("p1"));
}

#[test]
fn a_mediator_name_colliding_with_a_participant_is_refused() {
    let err = SyncConfig::parse(["--listen", "127.0.0.1:9000", "--party-map", "alice=p1",
        "--mediator", "p1"].map(String::from)).unwrap_err();
    assert!(err.contains("p1"), "{err}");
}

#[test]
fn the_party_map_is_required() {
    let err = SyncConfig::parse(["--listen", "127.0.0.1:9000"].map(String::from)).unwrap_err();
    assert!(err.contains("--party-map"), "{err}");
}

/// `sequencer.rs`'s `SYNCHRONIZER` constant is the `node` field every sequencer
/// event carries. A mediator configured under the same string would write its
/// own events under that name, so a reader of one stream could not tell the two
/// apart. Nothing subscribes under `synchronizer`, so this guard is about the
/// event stream and not about delivery.
#[test]
fn the_reserved_synchronizer_identifier_is_refused() {
    let err = SyncConfig::parse(["--listen", "127.0.0.1:9000", "--party-map", "alice=p1",
        "--mediator", "synchronizer"].map(String::from)).unwrap_err();
    assert!(err.contains("synchronizer"), "{err}");
}

/// The batch commitment keys its broadcast leaf by the empty string.
#[test]
fn an_empty_mediator_identifier_is_refused() {
    let err = SyncConfig::parse(["--listen", "127.0.0.1:9000", "--party-map", "alice=p1",
        "--mediator", ""].map(String::from)).unwrap_err();
    assert!(err.contains("--mediator") && err.contains("empty"), "{err}");
}

use altcanton_chain::config::Ordering;
use std::time::Duration;

// **Two helpers, written here, because the workspace has no `tempfile` crate.**
// `rg tempfile */Cargo.toml` returns nothing, and this branch adds no dependency for two
// tests. The process id keeps two test binaries run back to back apart, the way
// `altcanton-chain/src/testing.rs` names its ledger.
fn tempdir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("altcanton-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A throwaway keypair on disk, which is all `ChainOptions::resolve` reads.
fn write_keypair(dir: &std::path::Path, name: &str) -> std::path::PathBuf {
    let path = dir.join(name);
    solana_keypair::write_keypair_file(&solana_keypair::Keypair::new(), &path).unwrap();
    path
}

fn sync_args(extra: &[&str]) -> Vec<String> {
    let mut v: Vec<String> =
        ["--listen", "127.0.0.1:50051", "--party-map", "alice=p1"].iter().map(|s| s.to_string()).collect();
    v.extend(extra.iter().map(|s| s.to_string()));
    v
}

#[test]
fn the_synchronizers_default_ordering_is_grpc() {
    let cfg = SyncConfig::parse(sync_args(&[])).unwrap();
    assert_eq!(cfg.ordering, Ordering::Grpc);
    assert!(cfg.chain.is_none());
    assert!(cfg.relay_keypair.is_none());
    assert!(cfg.batch_dir.is_none());
}

/// **This binary's own two flags come first.** It runs the relay, and the relay cannot sign a
/// receipt without its key.
#[test]
fn ordering_solana_requires_a_relay_keypair_before_the_shared_flags() {
    let e = SyncConfig::parse(sync_args(&["--ordering", "solana"])).unwrap_err();
    assert!(e.starts_with("--ordering solana requires --relay-keypair"), "{e}");
}

#[test]
fn ordering_solana_requires_a_batch_dir() {
    let e = SyncConfig::parse(sync_args(&["--ordering", "solana", "--relay-keypair", "r.json"]))
        .unwrap_err();
    assert!(e.starts_with("--ordering solana requires --batch-dir"), "{e}");
}

/// The shared parser is the same one the participant calls, so one flag's spelling cannot drift.
///
/// **It asserts the parsed value, not a default.** An earlier draft asserted only
/// `cfg.ordering == Grpc`, which is true whether or not `--poll-interval-ms` was read at all.
/// A test whose assertion holds for the unparsed case proves nothing, which is the fixture
/// lesson `CLAUDE.md` records.
#[test]
fn the_synchronizer_takes_the_shared_flags_too() {
    let dir = tempdir("sync-config");
    let key = write_keypair(&dir, "mediator.json");
    let cfg = SyncConfig::parse(sync_args(&[
        "--ordering", "solana",
        "--relay-keypair", key.to_str().unwrap(),
        "--batch-dir", dir.to_str().unwrap(),
        "--rpc-url", "http://127.0.0.1:8899",
        "--relay", "http://127.0.0.1:50051",
        "--relay-key", "11111111111111111111111111111114",
        "--keypair", key.to_str().unwrap(),
        "--member-keys", "mediator=11111111111111111111111111111113",
        // The three this test is about. Each differs from its default, so a flag that went
        // unread would fail the assertion below.
        "--poll-interval-ms", "50",
        "--fetch-timeout-ms", "1234",
        "--finality-timeout-ms", "5678",
    ]))
    .unwrap();
    let chain = cfg.chain.expect("--ordering solana resolves a chain config");
    assert_eq!(chain.poll_interval, Duration::from_millis(50));
    assert_eq!(chain.fetch_timeout, Duration::from_millis(1234));
    assert_eq!(chain.finality_timeout, Duration::from_millis(5678));
}

/// **A chain flag under `--ordering grpc` is refused, not ignored.** This binary needs `--listen`
/// in both modes, so nothing else catches a command line that carries the whole chain
/// configuration and forgets `--ordering solana`. It would start the in-memory sequencer, run no
/// relay and create no counter, and every participant on the chain would idle for ever.
#[test]
fn a_shared_chain_flag_without_ordering_solana_is_refused() {
    let e = SyncConfig::parse(sync_args(&["--rpc-url", "http://127.0.0.1:8899"])).unwrap_err();
    assert_eq!(e, "--rpc-url needs --ordering solana; under grpc it is ignored");
}

#[test]
fn a_relay_keypair_without_ordering_solana_is_refused() {
    let e = SyncConfig::parse(sync_args(&["--relay-keypair", "r.json"])).unwrap_err();
    assert_eq!(e, "--relay-keypair needs --ordering solana; under grpc no relay runs");
}

#[test]
fn a_batch_dir_without_ordering_solana_is_refused() {
    let e = SyncConfig::parse(sync_args(&["--batch-dir", "/tmp/batches"])).unwrap_err();
    assert_eq!(e, "--batch-dir needs --ordering solana; under grpc no relay runs");
}

/// Piece 2a, D1: one domain per synchronizer, `default` unless named.
#[test]
fn the_domain_defaults_to_default() {
    let cfg = SyncConfig::parse(["--listen", "127.0.0.1:1", "--party-map", "alice=p1"].map(String::from))
        .unwrap();
    assert_eq!(cfg.domain.as_str(), "default");
}

#[test]
fn the_domain_takes_the_value_its_flag_carries() {
    let cfg = SyncConfig::parse(
        ["--listen", "127.0.0.1:1", "--party-map", "alice=p1", "--domain", "domain-a"].map(String::from))
        .unwrap();
    assert_eq!(cfg.domain.as_str(), "domain-a");
}

#[test]
fn a_domain_name_with_whitespace_is_refused() {
    let e = SyncConfig::parse(
        ["--listen", "127.0.0.1:1", "--party-map", "alice=p1", "--domain", "a b"].map(String::from))
        .unwrap_err();
    assert!(e.starts_with("--domain: "), "{e}");
}
