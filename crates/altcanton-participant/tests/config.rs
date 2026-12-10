use altcanton_participant::config::ParticipantConfig;

/// A well-formed topology key: base58 for 32 zero bytes.
const KEY: &str = "11111111111111111111111111111111";

#[test]
fn parses_full_participant_args() {
    let cfg = ParticipantConfig::parse(
        ["--id", "p1", "--synchronizer", "http://127.0.0.1:50051"]
            .into_iter()
            .map(String::from),
    )
    .unwrap();
    assert_eq!(cfg.id, "p1");
    assert_eq!(cfg.domains[0].synchronizer.as_deref(), Some("http://127.0.0.1:50051"));
}

#[test]
fn missing_id_is_error() {
    let err = ParticipantConfig::parse(
        ["--synchronizer", "http://x"].into_iter().map(String::from),
    )
    .unwrap_err();
    assert!(err.contains("--id"));
}

#[test]
fn parses_submit_flag() {
    let cfg = ParticipantConfig::parse(
        ["--id", "p1", "--synchronizer", "http://x", "--submit", "hello"]
            .into_iter()
            .map(String::from),
    )
    .unwrap();
    assert_eq!(cfg.submit.as_deref(), Some("hello"));
}

#[test]
fn parses_store_flags() {
    let cfg = ParticipantConfig::parse(
        ["--id","p1","--synchronizer","http://x","--topology-key","11111111111111111111111111111111","--store-uri","ws://127.0.0.1:8000", "--signing-keypair", "k.json","--store-user","alice_user","--store-pass","pw","--store-ns","ns1","--store-db","db1","--component","c=/a.wasm"]
            .into_iter().map(String::from),
    ).unwrap();
    assert_eq!(cfg.store_uri.as_deref(), Some("ws://127.0.0.1:8000"));
    assert_eq!(cfg.store_user.as_deref(), Some("alice_user"));
    assert_eq!(cfg.store_pass.as_deref(), Some("pw"));
    assert_eq!(cfg.store_ns.as_deref(), Some("ns1"));
    assert_eq!(cfg.store_db.as_deref(), Some("db1"));
}

#[test]
fn submit_optional_defaults_none() {
    let cfg = ParticipantConfig::parse(
        ["--id", "p1", "--synchronizer", "http://x"].into_iter().map(String::from),
    )
    .unwrap();
    assert_eq!(cfg.submit, None);
}

use std::path::PathBuf;

#[test]
fn parses_listen_and_repeated_components() {
    let cfg = ParticipantConfig::parse(
        [
            "--id", "p1", "--synchronizer", "http://127.0.0.1:50051",
            "--store-uri", "ws://127.0.0.1:8000", "--signing-keypair", "k.json", "--listen", "127.0.0.1:50061",
            "--topology-key", "11111111111111111111111111111111",
            "--component", "counter=/tmp/counter.wasm",
            "--component", "iou=/tmp/iou.wasm",
        ]
        .into_iter()
        .map(String::from),
    )
    .unwrap();
    assert_eq!(cfg.listen.as_deref(), Some("127.0.0.1:50061"));
    assert_eq!(
        cfg.components,
        vec![
            ("counter".to_string(), PathBuf::from("/tmp/counter.wasm")),
            ("iou".to_string(), PathBuf::from("/tmp/iou.wasm")),
        ]
    );
}

fn parse_err(args: &[&str]) -> String {
    ParticipantConfig::parse(args.iter().map(|s| s.to_string())).unwrap_err()
}

#[test]
fn a_component_without_an_equals_sign_is_rejected() {
    let err = parse_err(&[
        "--id", "p1", "--synchronizer", "http://x", "--component", "counter.wasm",
    ]);
    assert!(err.contains("--component"), "{err}");
}

/// Code identity C4(b): a node loads every build it vets, so one module may name two
/// files. The same file twice is still a typo, refused at the flag.
#[test]
fn one_module_may_name_two_builds_but_not_one_file_twice() {
    let err = parse_err(&[
        "--id", "p1", "--synchronizer", "http://x",
        "--component", "counter=/a.wasm", "--component", "counter=/a.wasm",
    ]);
    assert!(err.contains("counter=/a.wasm"), "{err}");
    assert!(err.contains("--component"), "{err}");
    let ok = ParticipantConfig::parse([
        "--id", "p1", "--synchronizer", "http://x",
        "--component", "counter=/a.wasm", "--component", "counter=/b.wasm",
    ].iter().map(|s| s.to_string())).unwrap();
    assert_eq!(ok.components.len(), 2);
}

#[test]
fn listen_without_store_uri_is_rejected() {
    let err = parse_err(&[
        "--id", "p1", "--synchronizer", "http://x",
        "--listen", "127.0.0.1:1", "--component", "c=/a.wasm",
    ]);
    assert!(err.contains("--store-uri"), "{err}");
}

#[test]
fn listen_without_a_component_is_rejected() {
    let err = parse_err(&[
        "--id", "p1", "--synchronizer", "http://x",
        "--store-uri", "ws://x", "--signing-keypair", "k.json", "--listen", "127.0.0.1:1",
    ]);
    assert!(err.contains("--component"), "{err}");
}

/// Decision 4. A store-backed node is a recipient, and a recipient that cannot
/// re-interpret rejects every view it receives under `conformance`. Failing at
/// startup is what replaces that silence.
#[test]
fn store_uri_requires_a_component() {
    let err = parse_err(&[
        "--id", "p1", "--synchronizer", "http://x", "--topology-key", KEY,
        "--store-uri", "ws://127.0.0.1:8000", "--signing-keypair", "k.json",
    ]);
    assert!(err.contains("--component"), "{err}");
}

/// The rule this replaces refused exactly this shape. A recipient with no
/// submission service still needs its components.
#[test]
fn a_component_without_listen_is_now_accepted() {
    let cfg = ParticipantConfig::parse(
        ["--id", "p1", "--synchronizer", "http://127.0.0.1:1", "--store-uri", "ws://127.0.0.1:8000", "--signing-keypair", "k.json", "--component", "pkg=/tmp/x.wasm",
            "--topology-key", KEY]
            .map(String::from),
    )
    .unwrap();
    assert_eq!(cfg.components.len(), 1);
}

/// §13: one misspelling between the two processes sends every informee tree
/// nowhere. The default keeps a test fixture and the demo on one spelling.
#[test]
fn the_mediator_identifier_defaults_to_mediator() {
    let cfg = ParticipantConfig::parse(
        ["--id", "p1", "--synchronizer", "http://127.0.0.1:1"].map(String::from),
    )
    .unwrap();
    assert_eq!(cfg.domains[0].mediator, "mediator");
}

#[test]
fn the_mediator_identifier_takes_the_value_its_flag_carries() {
    let cfg = ParticipantConfig::parse(
        ["--id", "p1", "--synchronizer", "http://127.0.0.1:1", "--mediator", "m0"]
            .map(String::from),
    )
    .unwrap();
    assert_eq!(cfg.domains[0].mediator, "m0");
}

/// The same collision, seen from this node's own identifier. Nothing in the
/// map need name it for the two to clash.
#[test]
fn a_mediator_identifier_equal_to_this_nodes_own_id_is_refused() {
    let err = ParticipantConfig::parse(
        ["--id", "m0", "--synchronizer", "http://127.0.0.1:1", "--mediator", "m0"]
            .map(String::from),
    )
    .unwrap_err();
    assert!(err.contains("m0"), "{err}");
}

/// The batch commitment keys its broadcast leaf by the empty string, so a node named `""` would
/// receive every broadcast as its own envelopes.
#[test]
fn an_empty_node_id_is_refused() {
    let err = parse_err(&["--id", "", "--synchronizer", "http://127.0.0.1:1"]);
    assert!(err.contains("--id") && err.contains("empty"), "{err}");
}

#[test]
fn an_empty_mediator_identifier_is_refused() {
    let err = parse_err(&["--id", "p1", "--synchronizer", "http://127.0.0.1:1", "--mediator", ""]);
    assert!(err.contains("--mediator") && err.contains("empty"), "{err}");
}

use altcanton_chain::config::Ordering;

fn chain_args(extra: &[&str]) -> Vec<String> {
    let mut v: Vec<String> = ["--id", "p1"].iter().map(|s| s.to_string()).collect();
    v.extend(extra.iter().map(|s| s.to_string()));
    v
}

#[test]
fn the_default_ordering_is_grpc_and_no_chain_config_is_built() {
    let cfg =
        ParticipantConfig::parse(chain_args(&["--synchronizer", "http://127.0.0.1:50051"]))
            .unwrap();
    assert_eq!(cfg.domains[0].ordering, Ordering::Grpc);
    assert!(cfg.domains[0].chain.is_none());
}

/// **The conflict is reported before any missing flag.** An error about a flag the operator
/// typed beats one about a flag they left out, and `resolve` only knows the second kind.
#[test]
fn ordering_solana_refuses_a_synchronizer() {
    let e =
        ParticipantConfig::parse(chain_args(&["--ordering", "solana", "--synchronizer", "http://x"]))
            .unwrap_err();
    assert!(e.contains("--synchronizer is not supported with --ordering solana"), "{e}");
}

/// Piece 3: the reader attributes each order by the topology the apply loop folds, and a node
/// with no store has no apply loop.
#[test]
fn ordering_solana_requires_a_store() {
    let e = ParticipantConfig::parse(chain_args(&["--ordering", "solana"])).unwrap_err();
    assert!(e.starts_with("--ordering solana requires --store-uri"), "{e}");
}

#[test]
fn ordering_solana_requires_a_keypair() {
    let e = ParticipantConfig::parse(chain_args(&["--ordering", "solana", "--store-uri", "ws://x", "--signing-keypair", "k.json",
        "--component", "c=/a.wasm", "--topology-key", KEY])).unwrap_err();
    assert_eq!(e, "--ordering solana requires --keypair");
}

#[test]
fn ordering_is_neither_grpc_nor_solana() {
    let e = ParticipantConfig::parse(chain_args(&["--ordering", "raft"])).unwrap_err();
    assert_eq!(e, "--ordering: not grpc or solana: raft");
}

#[test]
fn a_timeout_that_is_not_a_number_names_its_flag() {
    let e = ParticipantConfig::parse(chain_args(&["--fetch-timeout-ms", "soon"])).unwrap_err();
    assert_eq!(e, "--fetch-timeout-ms: not a number: soon");
}

/// **A chain flag under `--ordering grpc` is refused, not ignored.** A code review on 2026-09-20
/// found that `resolve` drops every one of them under grpc, so a command line carrying the whole
/// chain configuration and no `--ordering solana` would start a gRPC node in silence.
#[test]
fn a_chain_flag_without_ordering_solana_is_refused() {
    let e = ParticipantConfig::parse(chain_args(&["--synchronizer", "http://x",
        "--relay-key", "11111111111111111111111111111114"])).unwrap_err();
    assert_eq!(e, "--relay-key needs --ordering solana; under grpc it is ignored");
}

/// Piece 3: the chain's members come from the topology ledger, so the flag that named them is
/// gone rather than ignored.
#[test]
fn the_member_keys_flag_is_gone() {
    let e = ParticipantConfig::parse(chain_args(&["--member-keys", "p1=11111111111111111111111111111112"]))
        .unwrap_err();
    assert_eq!(e, "unexpected arg: --member-keys");
}

/// The participant does not run the relay, so the synchronizer's two flags stay unknown here.
#[test]
fn the_synchronizers_own_flags_are_unknown_to_the_participant() {
    let e = ParticipantConfig::parse(chain_args(&["--relay-keypair", "k.json"])).unwrap_err();
    assert_eq!(e, "unexpected arg: --relay-keypair");
}

#[test]
fn a_relay_key_that_is_not_an_address_is_refused() {
    let e = ParticipantConfig::parse(chain_args(&["--relay-key", "nonsense"])).unwrap_err();
    assert!(e.starts_with("--relay-key: not an address"), "{e}");
}

/// `millis` is one function serving three flags, so one bad value per flag is over-testing. The
/// arm worth its own test is the one that proves `millis` reads the right flag name into its
/// message: `--fetch-timeout-ms` and `--finality-timeout-ms` share a default, so a swapped pair
/// would pass every other test here.
#[test]
fn the_finality_timeout_names_its_own_flag_when_it_is_not_a_number() {
    let e = ParticipantConfig::parse(chain_args(&["--finality-timeout-ms", "soon"])).unwrap_err();
    assert_eq!(e, "--finality-timeout-ms: not a number: soon");
}

// **Two helpers, written here, because the workspace has no `tempfile` crate.** The
// synchronizer's own `tests/config.rs` carries the same two. Two small copies beat a new
// workspace dependency for two tests. The process id keeps two test binaries run back to back
// apart, the way `altcanton-chain`'s validator harness names its ledger.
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

/// The minimum `--ordering solana` command line, plus whatever `extra` adds. It carries a store,
/// which a chain domain needs since piece 3.
fn solana_args(key: &std::path::Path, extra: &[&str]) -> Vec<String> {
    let mut v: Vec<String> = [
        "--id", "p1",
        "--store-uri", "ws://x", "--signing-keypair", "k.json", "--component", "c=/a.wasm", "--topology-key", KEY,
        "--ordering", "solana",
        "--rpc-url", "http://127.0.0.1:8899",
        "--relay", "http://127.0.0.1:50051",
        "--relay-key", "11111111111111111111111111111114",
        "--keypair", key.to_str().unwrap(),
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    v.extend(extra.iter().map(|s| s.to_string()));
    v
}

/// **Every default, read back.** `--ordering solana` with no timing flag must give the three
/// values the design's "Configuration" section names. A default that drifted from the design
/// would otherwise reach a node with nothing to catch it.
///
/// It is also the participant's one test of `resolve`'s success arm.
#[test]
fn the_timing_flags_default_to_the_values_the_design_names() {
    let dir = tempdir("participant-config");
    let key = write_keypair(&dir, "p1.json");
    let cfg = ParticipantConfig::parse(solana_args(&key, &[])).unwrap();
    let chain = cfg.domains.into_iter().next().unwrap().chain.expect("--ordering solana resolves a chain config");
    assert_eq!(chain.fetch_timeout, std::time::Duration::from_millis(30_000));
    assert_eq!(chain.finality_timeout, std::time::Duration::from_millis(30_000));
    assert_eq!(chain.poll_interval, std::time::Duration::from_millis(400));
}

/// **`--submit` with `--store-uri` is refused at parse time, before anything is written.** It
/// lived in `main.rs` until a code review on 2026-09-20 found it running after `bootstrap()` — a
/// store write — and after the node had registered a subscription.
#[test]
fn submit_with_a_store_is_refused_before_the_store_is_touched() {
    let e = ParticipantConfig::parse(chain_args(&[
        "--synchronizer", "http://x",
        "--store-uri", "ws://127.0.0.1:8000", "--signing-keypair", "k.json",
        "--component", "pkg=/tmp/pkg.wasm",
        "--submit", "hello",
    ]))
    .unwrap_err();
    assert!(e.starts_with("--submit is not supported with --store-uri"), "{e}");
}

// ---- Piece 2a: `--domain` blocks ----

fn args(v: &[&str]) -> Vec<String> { v.iter().map(|s| s.to_string()).collect() }

/// **Every command line written before 2a is one domain named `default`.**
#[test]
fn a_command_line_with_no_domain_is_one_default_domain() {
    let cfg = ParticipantConfig::parse(args(&["--id", "p1", "--synchronizer", "http://x"])).unwrap();
    assert_eq!(cfg.domains.len(), 1);
    assert_eq!(cfg.domains[0].id.as_str(), "default");
}

/// Two blocks, each with its own synchronizer, mediator and topology key. The names differ from
/// `default`, so a block that fell back to it could not pass.
#[test]
fn two_domain_blocks_parse_in_order() {
    let cfg = ParticipantConfig::parse(args(&[
        "--id", "p1", "--store-uri", "ws://x", "--signing-keypair", "k.json", "--component", "c=/a.wasm",
        "--domain", "domain-a", "--synchronizer", "http://a", "--mediator", "med-a",
        "--topology-key", KEY,
        "--domain", "domain-b", "--synchronizer", "http://b", "--mediator", "med-b",
        "--topology-key", "11111111111111111111111111111114",
    ])).unwrap();
    let got: Vec<(&str, Option<&str>, &str)> = cfg.domains.iter()
        .map(|d| (d.id.as_str(), d.synchronizer.as_deref(), d.mediator.as_str())).collect();
    assert_eq!(got, vec![("domain-a", Some("http://a"), "med-a"), ("domain-b", Some("http://b"), "med-b")]);
    assert_eq!(cfg.domains[0].topology_key, Some(altcanton_model::PublicKey::ed25519([0; 32])));
    assert_ne!(cfg.domains[1].topology_key, Some(altcanton_model::PublicKey::ed25519([0; 32])),
        "each block reads its own key");
    assert!(cfg.domains[1].topology_key.is_some());
}

/// **The router's priority is per domain (G2)**, 0 where a block gives none,
/// and a value that is not an integer is refused naming the flag.
#[test]
fn each_domain_block_carries_its_own_priority() {
    let cfg = ParticipantConfig::parse(args(&[
        "--id", "p1", "--store-uri", "ws://x", "--signing-keypair", "k.json", "--component", "c=/a.wasm",
        "--domain", "domain-a", "--synchronizer", "http://a", "--mediator", "med-a", "--topology-key", KEY,
        "--priority", "-2",
        "--domain", "domain-b", "--synchronizer", "http://b", "--mediator", "med-b", "--topology-key", KEY,
    ])).unwrap();
    let got: Vec<i32> = cfg.domains.iter().map(|d| d.priority).collect();
    assert_eq!(got, vec![-2, 0]);
    let e = ParticipantConfig::parse(args(&["--id", "p1", "--synchronizer", "http://x", "--priority", "high"]))
        .unwrap_err();
    assert!(e.contains("--priority"), "{e}");
}

/// A node flag may follow a block: it is still the node's own.
#[test]
fn a_node_flag_after_a_block_stays_the_nodes() {
    let cfg = ParticipantConfig::parse(args(&[
        "--domain", "domain-a", "--synchronizer", "http://a", "--id", "p1",
    ])).unwrap();
    assert_eq!(cfg.id, "p1");
    assert_eq!(cfg.domains[0].id.as_str(), "domain-a");
}

#[test]
fn a_domain_given_twice_is_refused() {
    let e = parse_err(&[
        "--id", "p1", "--store-uri", "ws://x", "--signing-keypair", "k.json", "--component", "c=/a.wasm",
        "--domain", "domain-a", "--synchronizer", "http://a", "--mediator", "m1",
        "--domain", "domain-a", "--synchronizer", "http://b", "--mediator", "m2",
    ]);
    assert_eq!(e, "--domain domain-a is given twice");
}

/// **The review's silence 7.** Both binaries default the mediator's name to `mediator`, so
/// two blocks that set none share it, and a verdict from either would settle the other's.
#[test]
fn two_domains_sharing_a_mediator_name_are_refused() {
    let e = parse_err(&[
        "--id", "p1", "--store-uri", "ws://x", "--signing-keypair", "k.json", "--component", "c=/a.wasm",
        "--domain", "domain-a", "--synchronizer", "http://a", "--topology-key", KEY,
        "--domain", "domain-b", "--synchronizer", "http://b", "--topology-key", KEY,
    ]);
    assert!(e.contains("--mediator") && e.contains("domain-a") && e.contains("domain-b"), "{e}");
}

/// A flag before the first `--domain` names no block. Read as the first block's, it would
/// change meaning with the order of the flags.
#[test]
fn a_domain_flag_before_the_first_domain_is_refused() {
    let e = parse_err(&["--id", "p1", "--synchronizer", "http://a", "--domain", "domain-a"]);
    assert_eq!(e, "--synchronizer comes before the first --domain, so it names no domain");
}

/// A block's own error names its domain, so an operator can tell which block is wrong.
#[test]
fn a_blocks_own_error_names_its_domain() {
    let e = parse_err(&[
        "--id", "p1", "--store-uri", "ws://x", "--signing-keypair", "k.json", "--component", "c=/a.wasm",
        "--domain", "domain-a", "--synchronizer", "http://a", "--mediator", "m1", "--topology-key", KEY,
        "--domain", "domain-b", "--mediator", "m2", "--topology-key", KEY,
    ]);
    assert_eq!(e, "--domain domain-b: --synchronizer is required");
}

#[test]
fn a_domain_name_with_a_comma_is_refused() {
    let e = parse_err(&["--id", "p1", "--domain", "a,b"]);
    assert!(e.starts_with("--domain: "), "{e}");
}

/// The transport-only path reports one stream and has no apply loop to merge several.
#[test]
fn two_domains_without_a_store_are_refused() {
    let e = parse_err(&[
        "--id", "p1",
        "--domain", "domain-a", "--synchronizer", "http://a", "--mediator", "m1",
        "--domain", "domain-b", "--synchronizer", "http://b", "--mediator", "m2",
    ]);
    assert!(e.contains("--store-uri"), "{e}");
}

/// D2 and D4: a counter's address derives from its relay key, so two chain domains with one
/// key would read one counter twice.
#[test]
fn two_chain_domains_sharing_a_relay_key_are_refused() {
    let dir = tempdir("participant-config-two");
    let key = write_keypair(&dir, "p1.json");
    let block = |d: &'static str, m: &'static str| -> Vec<String> {
        [
            "--domain", d, "--mediator", m, "--ordering", "solana",
            "--rpc-url", "http://127.0.0.1:8899", "--relay", "http://127.0.0.1:50051",
            "--relay-key", "11111111111111111111111111111114",
            "--keypair", key.to_str().unwrap(), "--topology-key", KEY,
        ].iter().map(|s| s.to_string()).collect()
    };
    let mut v = args(&["--id", "p1", "--store-uri", "ws://x", "--signing-keypair", "k.json",
        "--component", "c=/a.wasm"]);
    v.extend(block("domain-a", "m1"));
    v.extend(block("domain-b", "m2"));
    let e = ParticipantConfig::parse(v).unwrap_err();
    assert!(e.contains("--relay-key") && e.contains("one counter"), "{e}");
}

// ---- Piece 3: the topology key ----

/// T6: a node with a store learns every member and hosting from signed topology transactions,
/// so without the key it would host nothing and still look healthy.
#[test]
fn store_uri_requires_a_topology_key() {
    let e = parse_err(&[
        "--id", "p1", "--synchronizer", "http://x", "--store-uri", "ws://x", "--signing-keypair", "k.json", "--component", "c=/a.wasm",
    ]);
    assert!(e.contains("--topology-key"), "{e}");
}

#[test]
fn a_topology_key_that_is_not_a_public_key_is_refused() {
    let e = parse_err(&["--id", "p1", "--synchronizer", "http://x", "--topology-key", "not-a-key"]);
    assert!(e.starts_with("--topology-key: "), "{e}");
}

/// T7: the hosted set comes from the topology ledger, so the flag that declared it is gone.
#[test]
fn the_parties_flag_is_gone() {
    let e = parse_err(&["--id", "p1", "--synchronizer", "http://x", "--parties", "alice"]);
    assert!(e.contains("--parties"), "{e}");
    let e = parse_err(&["--id", "p1", "--synchronizer", "http://x", "--party-map", "alice=p1"]);
    assert!(e.contains("--party-map"), "{e}");
}

/// Piece 5-2 (K2): a store-backed node on a gRPC domain signs every request and response with
/// its member key, and that domain has nowhere else to find one.
#[test]
fn a_store_on_a_grpc_domain_requires_a_signing_keypair() {
    let e = parse_err(&["--id", "p1", "--synchronizer", "http://x", "--topology-key", KEY,
        "--store-uri", "ws://x", "--component", "c=/a.wasm"]);
    assert!(e.starts_with("--store-uri requires --signing-keypair"), "{e}");
}

#[test]
fn the_signing_keypair_takes_the_value_its_flag_carries() {
    let cfg = ParticipantConfig::parse(["--id", "p1", "--synchronizer", "http://x", "--topology-key", KEY,
        "--store-uri", "ws://x", "--component", "c=/a.wasm", "--signing-keypair", "/keys/p1.json"]
        .map(String::from)).unwrap();
    assert_eq!(cfg.signing_keypair, Some(PathBuf::from("/keys/p1.json")));
}

/// Code identity, part 2. A component configured under another module's name stops the node
/// at startup, before it connects to anything, rather than on the first delivered envelope.
/// The synchronizer address is unreachable, so a node that skipped the check would fail
/// there instead, with another message.
#[test]
fn a_component_under_another_modules_name_stops_the_node_at_startup() {
    let counter = concat!(env!("CARGO_MANIFEST_DIR"), "/../altcanton-execution/tests/fixtures/counter.wasm");
    // No `--log-file`: the node writes its default, `log/<id>.log`, under its
    // working folder, which is a temporary one.
    let dir = std::env::temp_dir().join(format!("altcanton-config-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let log = dir.join("log/p1.log");
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_altcanton-participant"))
        .current_dir(&dir)
        .args(["--id", "p1", "--synchronizer", "http://127.0.0.1:1", "--component", &format!("token={counter}")])
        .env_remove("RUST_LOG")
        .env_remove("LOG_LEVEL_STDERR")
        .output()
        .expect("the participant binary runs");
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("configured as module token, but the component serves module counter"), "{stderr}");
    // Issue #363: the INFO events went to the file, and none to stderr.
    let file = std::fs::read_to_string(&log).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(file.lines().any(|l| l.contains(r#""message":"participant starting""#) && l.contains(r#""node":"p1""#)),
        "{file}");
    assert!(!stderr.contains(r#""level":"INFO""#), "{stderr}");
}

/// Issue #245: automatic assignment is on at Canton's 60 s by default, `--auto-assign-delay`
/// takes seconds with a fraction, and `--no-auto-assign` turns it off whatever the delay says.
#[test]
fn parses_the_automatic_assignment_flags() {
    let parse = |extra: &[&str]| ParticipantConfig::parse(
        ["--id", "p1", "--synchronizer", "http://x"].iter().chain(extra).map(|s| s.to_string()));
    assert_eq!(parse(&[]).unwrap().auto_assign_delay, Some(std::time::Duration::from_secs(60)));
    assert_eq!(parse(&["--auto-assign-delay", "1.5"]).unwrap().auto_assign_delay,
        Some(std::time::Duration::from_millis(1_500)));
    assert_eq!(parse(&["--auto-assign-delay", "0"]).unwrap().auto_assign_delay, Some(std::time::Duration::ZERO));
    assert_eq!(parse(&["--auto-assign-delay", "5", "--no-auto-assign"]).unwrap().auto_assign_delay, None);
    for bad in ["-1", "soon"] {
        let err = parse(&["--auto-assign-delay", bad]).unwrap_err();
        assert!(err.contains("--auto-assign-delay"), "{bad}: {err}");
    }
}

/// Issue #128, R3: a node acknowledges to each chain domain's relay once a minute by default,
/// as Canton's members do, and `--ack-interval-ms` sets it; 0 would spin, so it is refused.
#[test]
fn parses_the_acknowledgement_interval() {
    let parse = |extra: &[&str]| ParticipantConfig::parse(
        ["--id", "p1", "--synchronizer", "http://x"].iter().chain(extra).map(|s| s.to_string()));
    assert_eq!(parse(&[]).unwrap().ack_interval, std::time::Duration::from_secs(60));
    assert_eq!(parse(&["--ack-interval-ms", "250"]).unwrap().ack_interval, std::time::Duration::from_millis(250));
    for bad in ["0", "-1", "soon"] {
        let err = parse(&["--ack-interval-ms", bad]).unwrap_err();
        assert!(err.contains("--ack-interval-ms"), "{bad}: {err}");
    }
}

/// #254: a prune deletes 1,000 offsets a batch by default (design Q8), and
/// `--pruning-batch-size` sets it; 0 would never advance, so it is refused.
#[test]
fn parses_the_pruning_batch_size() {
    let parse = |extra: &[&str]| ParticipantConfig::parse(
        ["--id", "p1", "--synchronizer", "http://x"].iter().chain(extra).map(|s| s.to_string()));
    assert_eq!(parse(&[]).unwrap().pruning_batch_size, 1_000);
    assert_eq!(parse(&["--pruning-batch-size", "7"]).unwrap().pruning_batch_size, 7);
    for bad in ["0", "-1", "many"] {
        let err = parse(&["--pruning-batch-size", bad]).unwrap_err();
        assert!(err.contains("--pruning-batch-size"), "{bad}: {err}");
    }
}

/// #285 A1: `--topology-key` also reads a scheme-tagged key, `<scheme>:<hex>`, and
/// refuses one whose scheme is unknown.
#[test]
fn a_topology_key_names_its_scheme() {
    let key = altcanton_model::PublicKey::ed25519([7; 32]);
    let cfg = ParticipantConfig::parse(args(&["--id", "p1", "--synchronizer", "http://x",
        "--topology-key", &key.to_string()])).unwrap();
    assert_eq!(cfg.domains[0].topology_key, Some(key));
    let err = ParticipantConfig::parse(args(&["--id", "p1", "--synchronizer", "http://x",
        "--topology-key", &format!("ml-dsa-65:{}", "07".repeat(32))])).unwrap_err();
    assert!(err.contains("--topology-key"), "{err}");
}

/// #285 stage B: `--topology-key` is the domain's genesis key, which no fold checks, so a key
/// of a scheme a domain does not accept at genesis is refused here. A domain reaches an
/// ML-DSA-65 topology key by rotating to it once it accepts that scheme.
#[test]
fn an_ml_dsa_65_topology_key_is_refused_at_genesis() {
    let key = altcanton_model::PublicKey::new(altcanton_model::SigningScheme::MlDsa65, vec![7; 1952]).unwrap();
    let err = ParticipantConfig::parse(args(&["--id", "p1", "--synchronizer", "http://x",
        "--topology-key", &key.to_string()])).unwrap_err();
    assert!(err.contains("--topology-key") && err.contains("at genesis") && err.contains("ml-dsa-65"), "{err}");
}

/// Issue #317, A1: a directory holding a CA and a server certificate it signed, as PEM files.
fn tls_files(tag: &str) -> std::path::PathBuf {
    use rcgen::{BasicConstraints, CertificateParams, CertifiedIssuer, IsCa, KeyPair};
    let dir = std::env::temp_dir().join(format!("altcanton-config-tls-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut ca = CertificateParams::new(Vec::<String>::new()).unwrap();
    ca.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let ca = CertifiedIssuer::self_signed(ca, KeyPair::generate().unwrap()).unwrap();
    std::fs::write(dir.join("ca.pem"), ca.pem()).unwrap();
    let key = KeyPair::generate().unwrap();
    let cert = CertificateParams::new(vec!["localhost".to_string()]).unwrap().signed_by(&key, &ca).unwrap();
    std::fs::write(dir.join("cert.pem"), cert.pem()).unwrap();
    std::fs::write(dir.join("key.pem"), key.serialize_pem()).unwrap();
    dir
}

/// Issue #317, A1: no TLS flag leaves every connection plaintext, as before.
#[test]
fn without_tls_flags_every_connection_is_plaintext() {
    let cfg = ParticipantConfig::parse(args(&["--id", "p1", "--synchronizer", "http://x"])).unwrap();
    assert!(cfg.tls.is_none());
    assert!(cfg.domains[0].synchronizer_tls.is_none());
}

/// Issue #317, A1: the listener's TLS needs `--listen`, and loads its files at parse time.
#[test]
fn the_listeners_tls_needs_listen_and_loads_its_files() {
    let dir = tls_files("listen");
    let f = |n: &str| dir.join(n).to_str().unwrap().to_string();
    let e = ParticipantConfig::parse(args(&["--id", "p1", "--synchronizer", "http://x",
        "--tls-cert", &f("cert.pem"), "--tls-key", &f("key.pem")])).unwrap_err();
    assert!(e.contains("need --listen"), "{e}");
    let serving = |extra: &[&str]| {
        let mut v = args(&["--id", "p1", "--synchronizer", "http://x", "--store-uri", "ws://s",
            "--store-pass", "pw", "--component", "counter=c.wasm", "--topology-key", KEY,
            "--signing-keypair", "k.json", "--listen", "127.0.0.1:0"]);
        v.extend(args(extra));
        ParticipantConfig::parse(v)
    };
    let cfg = serving(&["--tls-cert", &f("cert.pem"), "--tls-key", &f("key.pem"),
        "--tls-client-ca", &f("ca.pem")]).unwrap();
    assert!(cfg.tls.is_some());
    // A node flag after a `--domain` is still the node's.
    let cfg = ParticipantConfig::parse(args(&["--id", "p1", "--store-uri", "ws://s", "--store-pass", "pw",
        "--component", "counter=c.wasm", "--signing-keypair", "k.json", "--listen", "127.0.0.1:0",
        "--domain", "d1", "--synchronizer", "http://y", "--topology-key", KEY,
        "--tls-cert", &f("cert.pem"), "--tls-key", &f("key.pem")]));
    assert!(cfg.unwrap().tls.is_some());
    let e = serving(&["--tls-cert", &f("cert.pem")]).unwrap_err();
    assert_eq!(e, "--tls-cert needs --tls-key");
    let e = serving(&["--tls-cert", &f("missing.pem"), "--tls-key", &f("key.pem")]).unwrap_err();
    assert!(e.starts_with("--tls-cert: ") && e.contains("missing.pem"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Issue #317, A1: the synchronizer client's TLS follows its URL's scheme, per domain.
#[test]
fn the_synchronizers_tls_follows_its_scheme() {
    let dir = tls_files("client");
    let ca = dir.join("ca.pem").to_str().unwrap().to_string();
    let cfg = ParticipantConfig::parse(args(&["--id", "p1", "--synchronizer", "https://x:1",
        "--synchronizer-ca", &ca])).unwrap();
    assert!(cfg.domains[0].synchronizer_tls.is_some());
    let e = ParticipantConfig::parse(args(&["--id", "p1", "--synchronizer", "https://x:1"])).unwrap_err();
    assert!(e.starts_with("--synchronizer: ") && e.contains("needs a CA certificate"), "{e}");
    let e = ParticipantConfig::parse(args(&["--id", "p1", "--synchronizer", "http://x:1",
        "--synchronizer-ca", &ca])).unwrap_err();
    assert!(e.contains("not https://"), "{e}");
    let e = ParticipantConfig::parse(args(&["--id", "p1", "--synchronizer", "https://x:1",
        "--synchronizer-ca", &ca, "--synchronizer-client-key", &ca])).unwrap_err();
    assert_eq!(e, "--synchronizer-client-key needs --synchronizer-client-cert");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Issue #317, A1: each ordering path refuses the other's TLS flag rather than ignoring it.
#[test]
fn a_tls_flag_for_the_other_ordering_path_is_refused() {
    let e = ParticipantConfig::parse(args(&["--id", "p1", "--synchronizer", "http://x", "--relay-ca", "ca.pem"]))
        .unwrap_err();
    assert_eq!(e, "--relay-ca needs --ordering solana; under grpc it is ignored");
    let e = ParticipantConfig::parse(args(&["--id", "p1", "--ordering", "solana", "--synchronizer-ca", "ca.pem"]))
        .unwrap_err();
    assert!(e.starts_with("--synchronizer-ca is not supported with --ordering solana"), "{e}");
}

/// Issue #317, A2: `--auth` and its tuning flags parse, and each refuses what it cannot guard.
#[test]
fn the_auth_flags_parse_and_refuse_what_they_cannot_guard() {
    use altcanton_auth::jwt::AuthKind;
    let base = ["--id", "p1", "--synchronizer", "http://x", "--store-uri", "ws://x", "--component", "counter=c.wasm",
        "--signing-keypair", "k.json", "--topology-key", KEY, "--store-pass", "pw"];
    let with = |extra: &[&str]| ParticipantConfig::parse(args(&[&base[..], extra].concat()));
    let cfg = with(&["--listen", "127.0.0.1:0", "--auth", "unsafe-hmac256=s.txt", "--auth-leeway", "5",
        "--auth-max-token-lifetime", "600", "--auth-target-audience", "aud", "--admin-user", "ops",
        "--admin-user", "ops"]).unwrap();
    assert_eq!(cfg.auth.kind, AuthKind::UnsafeHmac256("s.txt".into()));
    assert_eq!((cfg.auth.leeway, cfg.auth.max_token_lifetime, cfg.auth.target_audience.as_deref()),
        (5, altcanton_auth::jwt::TokenLifetime::Max(600), Some("aud")));
    assert_eq!(cfg.admin_users, vec!["ops".to_string()], "a repeated admin is one admin");
    assert_eq!(with(&[]).unwrap().auth.kind, AuthKind::None, "auth is off by default");

    let e = with(&["--auth", "jwks=https://idp/certs"]).unwrap_err();
    assert!(e.starts_with("--auth needs --listen"), "{e}");
    let e = with(&["--listen", "127.0.0.1:0", "--auth-leeway", "5"]).unwrap_err();
    assert!(e.contains("need --auth"), "{e}");
    let e = with(&["--listen", "127.0.0.1:0", "--auth", "hs256=s.txt"]).unwrap_err();
    assert!(e.contains("hs256"), "{e}");
    let e = with(&["--listen", "127.0.0.1:0", "--auth", "none", "--auth-max-token-lifetime", "0"]).unwrap_err();
    assert!(e.contains("above 0"), "{e}");
    let e = with(&["--admin-user", "not a user"]).unwrap_err();
    assert!(e.starts_with("--admin-user: "), "{e}");
    let e = with(&["--listen", "127.0.0.1:0", "--admin-user", "ops"]).unwrap_err();
    assert!(e.starts_with("--admin-user needs --auth"), "{e}");
}

// ---- Issue #315: `--admin-listen` and one member key on every domain ----

fn store_args(extra: &[&str]) -> Vec<String> {
    let mut v = args(&["--id", "p1", "--synchronizer", "http://127.0.0.1:1", "--topology-key", KEY,
        "--store-uri", "ws://x", "--signing-keypair", "k.json", "--component", "c=/a.wasm"]);
    v.extend(extra.iter().map(|s| s.to_string()));
    v
}

#[test]
fn admin_listen_is_read_and_is_off_by_default() {
    assert_eq!(ParticipantConfig::parse(store_args(&[])).unwrap().admin_listen, None);
    let cfg = ParticipantConfig::parse(store_args(&["--admin-listen", "127.0.0.1:50070"])).unwrap();
    assert_eq!(cfg.admin_listen.as_deref(), Some("127.0.0.1:50070"));
}

#[test]
fn admin_listen_needs_a_store_and_an_address_of_its_own() {
    let e = parse_err(&["--id", "p1", "--synchronizer", "http://127.0.0.1:1", "--admin-listen", "127.0.0.1:1"]);
    assert!(e.starts_with("--admin-listen requires --store-uri"), "{e}");
    let e = ParticipantConfig::parse(store_args(&["--listen", "127.0.0.1:2", "--admin-listen", "127.0.0.1:2"]))
        .unwrap_err();
    assert!(e.starts_with("--admin-listen must differ from --listen"), "{e}");
}

/// R2 and Q7: a gRPC domain signs with `--signing-keypair` and a chain domain with its own
/// `--keypair`; a node whose two keys differ would give one party hint two ids.
#[test]
fn a_node_signing_with_two_keys_across_its_domains_is_refused() {
    let dir = tempdir("participant-config-one-key");
    let (grpc, chain) = (write_keypair(&dir, "grpc.json"), write_keypair(&dir, "chain.json"));
    let with = |chain_key: &std::path::Path| -> ParticipantConfig {
        let v = args(&["--id", "p1", "--store-uri", "ws://x", "--signing-keypair", grpc.to_str().unwrap(),
            "--component", "c=/a.wasm",
            "--domain", "domain-a", "--synchronizer", "http://a", "--mediator", "m1", "--topology-key", KEY,
            "--domain", "domain-b", "--mediator", "m2", "--ordering", "solana",
            "--rpc-url", "http://127.0.0.1:8899", "--relay", "http://127.0.0.1:50051",
            "--relay-key", "11111111111111111111111111111114",
            "--keypair", chain_key.to_str().unwrap(), "--topology-key", KEY]);
        ParticipantConfig::parse(v).unwrap()
    };
    let e = with(&chain).check_one_member_key().unwrap_err();
    assert!(e.contains("--signing-keypair") && e.contains("--domain domain-b's --keypair")
        && e.contains("different keys"), "{e}");
    with(&grpc).check_one_member_key().expect("one key on both domains");
    // A gRPC-only node never reads the file twice over: one key, nothing to compare.
    let v = args(&["--id", "p1", "--synchronizer", "http://127.0.0.1:1", "--topology-key", KEY,
        "--store-uri", "ws://x", "--signing-keypair", grpc.to_str().unwrap(), "--component", "c=/a.wasm"]);
    ParticipantConfig::parse(v).unwrap().check_one_member_key().unwrap();
    // #306 B: an ML-DSA-65 member key reads, and alone it is one key; beside a chain domain,
    // whose relay key is Ed25519, it is two.
    let ml_dsa = dir.join("ml-dsa.key");
    std::fs::write(&ml_dsa, format!("ml-dsa-65:{}\n", "07".repeat(32))).unwrap();
    let v = args(&["--id", "p1", "--synchronizer", "http://127.0.0.1:1", "--topology-key", KEY,
        "--store-uri", "ws://x", "--signing-keypair", ml_dsa.to_str().unwrap(), "--component", "c=/a.wasm"]);
    ParticipantConfig::parse(v).unwrap().check_one_member_key().expect("an ML-DSA-65 key alone is one key");
    let mut mixed = with(&grpc);
    mixed.signing_keypair = Some(ml_dsa);
    assert!(mixed.check_one_member_key().unwrap_err().contains("different keys"));
}
