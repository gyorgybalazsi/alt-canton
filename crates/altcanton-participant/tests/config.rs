use altcanton_model::PartyId;
use altcanton_participant::config::ParticipantConfig;

#[test]
fn parses_full_participant_args() {
    let cfg = ParticipantConfig::parse(
        ["--id", "p1", "--parties", "alice,bob", "--synchronizer", "http://127.0.0.1:50051"]
            .into_iter()
            .map(String::from),
    )
    .unwrap();
    assert_eq!(cfg.id, "p1");
    assert_eq!(cfg.parties, vec!["alice".to_string(), "bob".to_string()]);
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
fn parties_optional_and_empty_ok() {
    let cfg = ParticipantConfig::parse(
        ["--id", "p1", "--synchronizer", "http://x"].into_iter().map(String::from),
    )
    .unwrap();
    assert!(cfg.parties.is_empty());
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
        ["--id","p1","--parties","alice","--synchronizer","http://x","--store-uri","neo4j://127.0.0.1:7687","--store-user","neo4j","--store-pass","pw","--component","c=/a.wasm"]
            .into_iter().map(String::from),
    ).unwrap();
    assert_eq!(cfg.store_uri.as_deref(), Some("neo4j://127.0.0.1:7687"));
    assert_eq!(cfg.store_user.as_deref(), Some("neo4j"));
    assert_eq!(cfg.store_pass.as_deref(), Some("pw"));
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
            "--id", "p1", "--parties", "alice", "--synchronizer", "http://127.0.0.1:50051",
            "--store-uri", "bolt://127.0.0.1:7687", "--listen", "127.0.0.1:50061",
            "--party-map", "alice=p1",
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

/// ComponentRegistry::new rejects a duplicate module id too, but only once the
/// participant is already connecting. Rejecting here names the flag, not the module.
#[test]
fn one_package_named_twice_is_rejected() {
    let err = parse_err(&[
        "--id", "p1", "--synchronizer", "http://x",
        "--component", "counter=/a.wasm", "--component", "counter=/b.wasm",
    ]);
    assert!(err.contains("counter"), "{err}");
    assert!(err.contains("--component"), "{err}");
}

#[test]
fn listen_without_store_uri_is_rejected() {
    let err = parse_err(&[
        "--id", "p1", "--parties", "alice", "--synchronizer", "http://x",
        "--listen", "127.0.0.1:1", "--component", "c=/a.wasm",
    ]);
    assert!(err.contains("--store-uri"), "{err}");
}

#[test]
fn listen_without_a_component_is_rejected() {
    let err = parse_err(&[
        "--id", "p1", "--parties", "alice", "--synchronizer", "http://x",
        "--store-uri", "bolt://x", "--listen", "127.0.0.1:1",
    ]);
    assert!(err.contains("--component"), "{err}");
}

/// Decision 4. A store-backed node is a recipient, and a recipient that cannot
/// re-interpret rejects every view it receives under `conformance`. Failing at
/// startup is what replaces that silence.
#[test]
fn store_uri_requires_a_component() {
    let err = parse_err(&[
        "--id", "p1", "--synchronizer", "http://x", "--parties", "alice",
        "--store-uri", "neo4j://127.0.0.1:7687",
    ]);
    assert!(err.contains("--component"), "{err}");
}

/// The rule this replaces refused exactly this shape. A recipient with no
/// submission service still needs its components.
#[test]
fn a_component_without_listen_is_now_accepted() {
    let cfg = ParticipantConfig::parse(
        ["--id", "p1", "--synchronizer", "http://127.0.0.1:1", "--parties", "alice",
         "--store-uri", "neo4j://127.0.0.1:7687", "--component", "pkg=/tmp/x.wasm"]
            .map(String::from),
    )
    .unwrap();
    assert_eq!(cfg.components.len(), 1);
}

/// A view that projects to no party witnesses nothing, stores nothing, and still
/// looks healthy. --listen inherits the requirement through --store-uri.
#[test]
fn store_uri_without_parties_is_rejected() {
    let err = parse_err(&[
        "--id", "p1", "--synchronizer", "http://x", "--store-uri", "bolt://x",
    ]);
    assert!(err.contains("--parties"), "{err}");
}

/// §13: the participant takes the same map the synchronizer takes.
#[test]
fn the_party_map_parses() {
    let cfg = ParticipantConfig::parse(
        ["--id", "p1", "--synchronizer", "http://127.0.0.1:1", "--party-map", "alice=p1,bob=p2"]
            .map(String::from),
    )
    .unwrap();
    assert_eq!(cfg.domains[0].party_map.hosts(&PartyId("bob".into()), 0), Some("p2"));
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

/// §19 point 14: the mediator's identifier must appear in no map value. A
/// participant whose identifier collides with it receives every informee tree.
#[test]
fn a_mediator_identifier_that_is_also_a_map_value_is_refused() {
    let err = ParticipantConfig::parse(
        ["--id", "p1", "--synchronizer", "http://127.0.0.1:1", "--party-map", "alice=m0",
         "--mediator", "m0"]
            .map(String::from),
    )
    .unwrap_err();
    assert!(err.contains("m0"), "{err}");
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

/// A submitter addresses one envelope per recipient participant, and it
/// resolves a recipient through this map. Without one it can address nothing,
/// so the node fails at startup rather than at its first submission.
#[test]
fn listen_requires_the_party_map() {
    let err = ParticipantConfig::parse(
        ["--id", "p1", "--synchronizer", "http://127.0.0.1:1", "--parties", "alice",
         "--store-uri", "neo4j://127.0.0.1:7687", "--listen", "127.0.0.1:9000",
         "--component", "pkg=/tmp/x.wasm"]
            .map(String::from),
    )
    .unwrap_err();
    assert!(err.contains("--party-map"), "{err}");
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

const KEYS: &str =
    "p1=11111111111111111111111111111112,mediator=11111111111111111111111111111113";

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

#[test]
fn ordering_solana_requires_a_keypair() {
    let e = ParticipantConfig::parse(chain_args(&["--ordering", "solana"])).unwrap_err();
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
///
/// A malformed map still reports its own error, because `parse_arg` parses it as it reads it and
/// fails there, before this guard runs. `a_member_key_that_is_not_an_address_names_the_member`
/// pins that, and it passes no `--ordering`.
#[test]
fn a_chain_flag_without_ordering_solana_is_refused() {
    let e = ParticipantConfig::parse(chain_args(&["--synchronizer", "http://x", "--member-keys", KEYS]))
        .unwrap_err();
    assert_eq!(e, "--member-keys needs --ordering solana; under grpc it is ignored");
}

#[test]
fn a_member_key_that_is_not_an_address_names_the_member() {
    let e = ParticipantConfig::parse(chain_args(&["--member-keys", "p1=nonsense"])).unwrap_err();
    assert!(e.starts_with("--member-keys: p1's key is not an address"), "{e}");
}

#[test]
fn a_member_entry_without_an_equals_sign_is_refused() {
    let e = ParticipantConfig::parse(chain_args(&["--member-keys", "p1"])).unwrap_err();
    assert_eq!(e, "--member-keys: not <id>=<pubkey>: p1");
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

/// The minimum `--ordering solana` command line, plus whatever `extra` adds.
///
/// **`--member-keys` names this node's own id with this keypair's own key.** Without that,
/// `resolve` still succeeds and `SolanaOrderer::new` fails later instead, so a test of `resolve`
/// would be reading a command line no node could run.
fn solana_args(key: &std::path::Path, extra: &[&str]) -> Vec<String> {
    use solana_keypair::Signer;
    let mine = solana_keypair::read_keypair_file(key).unwrap().pubkey().to_string();
    let mut v: Vec<String> = [
        "--id", "p1",
        "--ordering", "solana",
        "--rpc-url", "http://127.0.0.1:8899",
        "--relay", "http://127.0.0.1:50051",
        "--relay-key", "11111111111111111111111111111114",
        "--keypair", key.to_str().unwrap(),
        "--member-keys", &format!("p1={mine}"),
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
        "--parties", "alice",
        "--store-uri", "neo4j://127.0.0.1:7687",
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

/// Two blocks, each with its own synchronizer, mediator and map. The names differ from
/// `default`, so a block that fell back to it could not pass.
#[test]
fn two_domain_blocks_parse_in_order() {
    let cfg = ParticipantConfig::parse(args(&[
        "--id", "p1", "--parties", "alice,bob",
        "--store-uri", "bolt://x", "--component", "c=/a.wasm",
        "--domain", "domain-a", "--synchronizer", "http://a", "--mediator", "med-a",
        "--party-map", "alice=p1",
        "--domain", "domain-b", "--synchronizer", "http://b", "--mediator", "med-b",
        "--party-map", "bob=p1,carol=p2",
    ])).unwrap();
    let got: Vec<(&str, Option<&str>, &str)> = cfg.domains.iter()
        .map(|d| (d.id.as_str(), d.synchronizer.as_deref(), d.mediator.as_str())).collect();
    assert_eq!(got, vec![("domain-a", Some("http://a"), "med-a"), ("domain-b", Some("http://b"), "med-b")]);
    assert_eq!(cfg.domains[1].party_map.hosts(&PartyId("carol".into()), 0), Some("p2"));
    assert_eq!(cfg.domains[0].party_map.hosts(&PartyId("carol".into()), 0), None);
}

/// **Each block declares the parties its own map places on this node**, not the node's
/// whole `--parties`: a synchronizer refuses a declared set that differs from its map.
#[test]
fn each_domain_declares_the_parties_its_map_places_here() {
    let cfg = ParticipantConfig::parse(args(&[
        "--id", "p1", "--parties", "alice,bob",
        "--store-uri", "bolt://x", "--component", "c=/a.wasm",
        "--domain", "domain-a", "--synchronizer", "http://a", "--mediator", "med-a",
        "--party-map", "alice=p1,bob=p2",
        "--domain", "domain-b", "--synchronizer", "http://b", "--mediator", "med-b",
        "--party-map", "alice=p1,bob=p1",
    ])).unwrap();
    assert_eq!(cfg.domains[0].parties, vec!["alice".to_string()]);
    assert_eq!(cfg.domains[1].parties, vec!["alice".to_string(), "bob".to_string()]);
}

/// With no `--domain`, the one domain declares `--parties`, as before 2a.
#[test]
fn the_default_domain_declares_the_nodes_parties() {
    let cfg = ParticipantConfig::parse(args(&[
        "--id", "p1", "--parties", "alice,bob", "--synchronizer", "http://x"])).unwrap();
    assert_eq!(cfg.domains[0].parties, vec!["alice".to_string(), "bob".to_string()]);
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
        "--id", "p1", "--store-uri", "bolt://x", "--parties", "alice", "--component", "c=/a.wasm",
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
        "--id", "p1", "--store-uri", "bolt://x", "--parties", "alice", "--component", "c=/a.wasm",
        "--domain", "domain-a", "--synchronizer", "http://a",
        "--domain", "domain-b", "--synchronizer", "http://b",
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
        "--id", "p1", "--store-uri", "bolt://x", "--parties", "alice", "--component", "c=/a.wasm",
        "--domain", "domain-a", "--synchronizer", "http://a", "--mediator", "m1",
        "--domain", "domain-b", "--mediator", "m2",
    ]);
    assert_eq!(e, "--domain domain-b: --synchronizer is required");
}

#[test]
fn a_domain_name_with_a_comma_is_refused() {
    let e = parse_err(&["--id", "p1", "--domain", "a,b"]);
    assert!(e.starts_with("--domain: "), "{e}");
}

/// Silence 2 made expressible: a map may host a party elsewhere on another domain, but a
/// map that hosts a party on this node must agree with `--parties`, or the view would
/// project to a set the map contradicts.
#[test]
fn a_party_map_hosting_a_party_parties_omits_is_refused() {
    let e = parse_err(&[
        "--id", "p1", "--parties", "alice",
        "--store-uri", "bolt://x", "--component", "c=/a.wasm",
        "--domain", "domain-a", "--synchronizer", "http://a", "--mediator", "m1",
        "--party-map", "alice=p1,bob=p1",
    ]);
    assert_eq!(e, "--domain domain-a: --party-map hosts bob on this node, and --parties omits it");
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
    use solana_keypair::Signer;
    let dir = tempdir("participant-config-two");
    let key = write_keypair(&dir, "p1.json");
    let mine = solana_keypair::read_keypair_file(&key).unwrap().pubkey().to_string();
    let block = |d: &'static str, m: &'static str| -> Vec<String> {
        [
            "--domain", d, "--mediator", m, "--ordering", "solana",
            "--rpc-url", "http://127.0.0.1:8899", "--relay", "http://127.0.0.1:50051",
            "--relay-key", "11111111111111111111111111111114",
            "--keypair", key.to_str().unwrap(), "--member-keys", &format!("p1={mine}"),
        ].iter().map(|s| s.to_string()).collect()
    };
    let mut v = args(&["--id", "p1", "--parties", "alice", "--store-uri", "bolt://x",
        "--component", "c=/a.wasm"]);
    v.extend(block("domain-a", "m1"));
    v.extend(block("domain-b", "m2"));
    let e = ParticipantConfig::parse(v).unwrap_err();
    assert!(e.contains("--relay-key") && e.contains("one counter"), "{e}");
}
