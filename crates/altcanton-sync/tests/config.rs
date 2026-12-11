use altcanton_sync::{SharedTopology, SyncConfig};

#[test]
fn parses_listen() {
    let c = SyncConfig::parse(["--listen", "127.0.0.1:50051", "--topology-keypair", "t.json"]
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
    let cfg = SyncConfig::parse(["--listen", "127.0.0.1:9000", "--topology-keypair", "t.json"]
        .map(String::from)).unwrap();
    assert_eq!(cfg.confirmation_timeout_ms, 30_000);
    assert_eq!(cfg.deadline_backstop_ms, 30_000);
    assert_eq!(cfg.lock_ttl_ms, 60_000);
    assert_eq!(cfg.mediator, "mediator");
    assert_eq!(cfg.topology_keypair, Some(std::path::PathBuf::from("t.json")));
}

/// **Every setting carries a value that is not its default, and no two are
/// equal.** The test above asserts the defaults, and a default is exactly what a
/// broken parse arm produces. Measured: with `--deadline-offset` (now `--confirmation-timeout-ms`) assigning to
/// `deadline_backstop_ms`, the other seven tests in this file stayed green, and
/// this one and its sibling below were the two that failed. Distinct non-default
/// values are what tell the two flags apart.
#[test]
fn each_setting_takes_the_value_its_own_flag_carries() {
    let cfg = SyncConfig::parse(["--listen", "127.0.0.1:9000", "--topology-keypair", "t.json",
        "--confirmation-timeout-ms", "7", "--deadline-backstop-ms", "1234", "--mediator", "m0",
        "--lock-ttl-ms", "4321"]
        .map(String::from)).unwrap();
    assert_eq!(cfg.confirmation_timeout_ms, 7);
    assert_eq!(cfg.deadline_backstop_ms, 1234);
    assert_eq!(cfg.lock_ttl_ms, 4321);
    assert_eq!(cfg.mediator, "m0");
    assert_eq!(cfg.listen, "127.0.0.1:9000");
}

/// The mediator's own view drops `listen` and carries the other four unchanged.
/// Without this, `mediator_config` could return the defaults and every test
/// above would still pass, because none of them reads it.
#[test]
fn the_mediator_config_carries_the_settings_and_not_the_listen_address() {
    let cfg = SyncConfig::parse(["--listen", "127.0.0.1:9000", "--topology-keypair", "t.json",
        "--confirmation-timeout-ms", "7", "--deadline-backstop-ms", "1234", "--mediator", "m0"]
        .map(String::from)).unwrap();
    let signer = altcanton_validation::topology::SigningKey::from_bytes(&[7; 32]);
    let public = altcanton_validation::signature::public_key(&signer);
    let m = cfg.mediator_config(SharedTopology::default(), signer);
    assert_eq!(m.confirmation_timeout_ms, 7);
    assert_eq!(m.deadline_backstop_ms, 1234);
    assert_eq!(m.mediator, "m0");
    let key = m.topology_key.expect("the mediator checks topology against the key");
    assert_eq!((key.domain.as_str(), key.key), ("default", public.clone()));
    // K11: the key that signs the domain's topology signs its verdicts too.
    assert_eq!((m.domain.as_str(), m.signers.genesis()), ("default", public));
}

/// Issue #86: a zero timeout would time out every request at the next later record time,
/// before any response could count, so it is refused at parse.
#[test]
fn a_zero_confirmation_timeout_is_refused() {
    let err = SyncConfig::parse(["--listen", "127.0.0.1:9000", "--topology-keypair", "t.json",
        "--confirmation-timeout-ms", "0"].map(String::from)).unwrap_err();
    assert!(err.contains("--confirmation-timeout-ms"), "{err}");
    SyncConfig::parse(["--listen", "127.0.0.1:9000", "--topology-keypair", "t.json",
        "--confirmation-timeout-ms", "1"].map(String::from)).expect("1 ms is the floor");
}

/// Issue #86: the sequence-count deadline is gone, and its flag with it.
#[test]
fn the_old_deadline_offset_flag_is_refused() {
    let err = SyncConfig::parse(["--listen", "127.0.0.1:9000", "--topology-keypair", "t.json",
        "--deadline-offset", "20"].map(String::from)).unwrap_err();
    assert!(err.contains("--deadline-offset"), "{err}");
}

/// Issue #310: a lock must outlive its request's record-time deadline, with room for the
/// verdict to be ordered, or another request could take it over while the first may still be
/// approved. Equal is refused: a response stamped at the deadline still counts, and its approve
/// is ordered after it.
#[test]
fn a_lock_ttl_below_the_confirmation_timeout_is_refused() {
    let base = ["--listen", "127.0.0.1:9000", "--topology-keypair", "t.json"];
    let parse = |ttl: &str, timeout: &str| SyncConfig::parse(base.iter().copied()
        .chain(["--lock-ttl-ms", ttl, "--confirmation-timeout-ms", timeout]).map(String::from));
    let err = parse("29999", "30000").unwrap_err();
    assert!(err.contains("--lock-ttl-ms"), "{err}");
    assert!(parse("0", "1").is_err(), "zero is below every timeout");
    assert!(parse("30000", "30000").is_err(), "a lock TTL equal to the timeout leaves the verdict no time");
    parse("30001", "30000").expect("one millisecond above the timeout is the floor");
    // The default TTL sits above a default timeout, and is refused under an equal one.
    assert!(SyncConfig::parse(base.iter().copied().chain(["--confirmation-timeout-ms", "60000"])
        .map(String::from)).is_err());
}

/// Issue #310: the sequence-counted `--lock-ttl` is gone, and its flag with it.
#[test]
fn the_old_lock_ttl_flag_is_refused() {
    let err = SyncConfig::parse(["--listen", "127.0.0.1:9000", "--topology-keypair", "t.json",
        "--lock-ttl", "40"].map(String::from)).unwrap_err();
    assert!(err.contains("--lock-ttl"), "{err}");
}

/// T6: the gRPC path's topology key signs every topology transaction, and nothing else can.
#[test]
fn the_topology_keypair_is_required_under_grpc() {
    let err = SyncConfig::parse(["--listen", "127.0.0.1:9000"].map(String::from)).unwrap_err();
    assert!(err.contains("--topology-keypair"), "{err}");
}

/// T6: on the chain the synchronizer's `--keypair` is the topology key, so a second one is
/// refused rather than ignored.
#[test]
fn the_topology_keypair_is_refused_under_solana() {
    let err = SyncConfig::parse(["--listen", "127.0.0.1:9000", "--topology-keypair", "t.json",
        "--ordering", "solana"].map(String::from)).unwrap_err();
    assert!(err.contains("--topology-keypair") && err.contains("--keypair"), "{err}");
}

/// T7: members and hostings reach the synchronizer as topology transactions.
#[test]
fn the_party_map_flag_is_gone() {
    let err = SyncConfig::parse(["--listen", "127.0.0.1:9000", "--topology-keypair", "t.json",
        "--party-map", "alice=p1"].map(String::from)).unwrap_err();
    assert!(err.contains("--party-map"), "{err}");
}

/// `sequencer.rs`'s `SYNCHRONIZER` constant is the `node` field every sequencer
/// event carries. A mediator configured under the same string would write its
/// own events under that name, so a reader of one stream could not tell the two
/// apart. Nothing subscribes under `synchronizer`, so this guard is about the
/// event stream and not about delivery.
#[test]
fn the_reserved_synchronizer_identifier_is_refused() {
    let err = SyncConfig::parse(["--listen", "127.0.0.1:9000", "--topology-keypair", "t.json",
        "--mediator", "synchronizer"].map(String::from)).unwrap_err();
    assert!(err.contains("synchronizer"), "{err}");
}

/// The batch commitment keys its broadcast leaf by the empty string.
#[test]
fn an_empty_mediator_identifier_is_refused() {
    let err = SyncConfig::parse(["--listen", "127.0.0.1:9000", "--topology-keypair", "t.json",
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

/// `--topology-keypair` rides along only under grpc, where it is required; under solana the
/// chain `--keypair` is the topology key and the flag is refused.
fn sync_args(extra: &[&str]) -> Vec<String> {
    let mut v: Vec<String> = if extra.contains(&"solana") {
        vec!["--listen".into(), "127.0.0.1:50051".into()]
    } else {
        ["--listen", "127.0.0.1:50051", "--topology-keypair", "t.json"].iter().map(|s| s.to_string()).collect()
    };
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

/// Issue #128: `--receipt-ttl-ms` is read, defaults to two minutes, refuses zero, and belongs to
/// `--ordering solana`.
#[test]
fn the_receipt_ttl_is_read_defaults_to_two_minutes_and_refuses_zero() {
    let dir = tempdir("sync-receipt-ttl");
    let key = write_keypair(&dir, "mediator.json");
    let solana = |extra: &[&str]| {
        let mut args = vec!["--ordering", "solana", "--relay-keypair", key.to_str().unwrap(),
            "--batch-dir", dir.to_str().unwrap(), "--rpc-url", "http://127.0.0.1:8899",
            "--relay", "http://127.0.0.1:50051", "--relay-key", "11111111111111111111111111111114",
            "--keypair", key.to_str().unwrap()];
        args.extend_from_slice(extra);
        SyncConfig::parse(sync_args(&args))
    };
    assert_eq!(solana(&[]).unwrap().receipt_ttl_ms, 120_000);
    assert_eq!(solana(&["--receipt-ttl-ms", "4321"]).unwrap().receipt_ttl_ms, 4321);
    assert_eq!(solana(&["--receipt-ttl-ms", "0"]).unwrap_err(), "--receipt-ttl-ms must be at least 1");
    let e = SyncConfig::parse(sync_args(&["--receipt-ttl-ms", "4321"])).unwrap_err();
    assert_eq!(e, "--receipt-ttl-ms needs --ordering solana; under grpc no relay runs");
    // R2's sweep interval, the same way: an hour by default.
    assert_eq!(solana(&[]).unwrap().pruning_interval_ms, 3_600_000);
    assert_eq!(solana(&["--pruning-interval-ms", "250"]).unwrap().pruning_interval_ms, 250);
    assert_eq!(solana(&["--pruning-interval-ms", "0"]).unwrap_err(), "--pruning-interval-ms must be at least 1");
    let e = SyncConfig::parse(sync_args(&["--pruning-interval-ms", "250"])).unwrap_err();
    assert_eq!(e, "--pruning-interval-ms needs --ordering solana; under grpc no relay runs");
    // R4's retention: Canton's 30 days, and Q8's 100 000 sequences kept.
    assert_eq!(solana(&[]).unwrap().retention_ms, 2_592_000_000);
    assert_eq!(solana(&[]).unwrap().retention_min_sequences, 100_000);
    assert_eq!(solana(&["--retention-ms", "750"]).unwrap().retention_ms, 750);
    assert_eq!(solana(&["--retention-ms", "0"]).unwrap_err(), "--retention-ms must be at least 1");
    assert_eq!(solana(&["--retention-min-sequences", "0"]).unwrap().retention_min_sequences, 0);
    assert_eq!(solana(&["--retention-min-sequences", "x"]).unwrap_err(), "--retention-min-sequences: not a number: x");
    for flag in ["--retention-ms", "--retention-min-sequences"] {
        let e = SyncConfig::parse(sync_args(&[flag, "5"])).unwrap_err();
        assert_eq!(e, format!("{flag} needs --ordering solana; under grpc no relay runs"));
    }
}

#[test]
fn a_batch_dir_without_ordering_solana_is_refused() {
    let e = SyncConfig::parse(sync_args(&["--batch-dir", "/tmp/batches"])).unwrap_err();
    assert_eq!(e, "--batch-dir needs --ordering solana; under grpc no relay runs");
}

/// Piece 2a, D1: one domain per synchronizer, `default` unless named.
#[test]
fn the_domain_defaults_to_default() {
    let cfg = SyncConfig::parse(["--listen", "127.0.0.1:1", "--topology-keypair", "t.json"].map(String::from))
        .unwrap();
    assert_eq!(cfg.domain.as_str(), "default");
}

#[test]
fn the_domain_takes_the_value_its_flag_carries() {
    let cfg = SyncConfig::parse(
        ["--listen", "127.0.0.1:1", "--topology-keypair", "t.json", "--domain", "domain-a"].map(String::from))
        .unwrap();
    assert_eq!(cfg.domain.as_str(), "domain-a");
}

#[test]
fn a_domain_name_with_whitespace_is_refused() {
    let e = SyncConfig::parse(
        ["--listen", "127.0.0.1:1", "--topology-keypair", "t.json", "--domain", "a b"].map(String::from))
        .unwrap_err();
    assert!(e.starts_with("--domain: "), "{e}");
}

/// #306 A4a: each `--next-topology-keypair` adds a key the topology key may rotate to, and
/// none is the default.
#[test]
fn next_topology_keypairs_accumulate() {
    let parse = |extra: &[&str]| SyncConfig::parse(["--listen", "127.0.0.1:9000", "--topology-keypair", "t.json"]
        .iter().chain(extra).map(|s| s.to_string())).unwrap();
    assert!(parse(&[]).next_topology_keypairs.is_empty());
    assert_eq!(parse(&["--next-topology-keypair", "a.json", "--next-topology-keypair", "b.json"]).next_topology_keypairs,
        vec![std::path::PathBuf::from("a.json"), std::path::PathBuf::from("b.json")]);
}

/// A4a: a chain domain's topology key is its Solana keypair until stage B2, so it does not rotate.
#[test]
fn a_next_topology_keypair_is_refused_under_solana() {
    let err = SyncConfig::parse(["--listen", "127.0.0.1:9000", "--next-topology-keypair", "n.json",
        "--ordering", "solana"].map(String::from)).unwrap_err();
    assert!(err.contains("--next-topology-keypair"), "{err}");
}

/// Issues #95 and #165: the five limits default as `MediatorLimits::default` says, each flag
/// sets its own field with a distinct non-default value, and the mediator's config
/// carries them.
#[test]
fn the_mediator_limits_parse_and_reach_the_mediator() {
    let base = ["--listen", "127.0.0.1:9000", "--topology-keypair", "t.json"];
    let cfg = SyncConfig::parse(base.map(String::from)).unwrap();
    assert_eq!(cfg.limits, altcanton_sync::MediatorLimits { max_live: 10_000,
        max_live_bytes: 256 * 1024 * 1024, max_tree_views: 1_000, max_settled_roots: 100_000,
        max_settled_bytes: 256 * 1024 * 1024 });
    let cfg = SyncConfig::parse(base.into_iter().chain(["--max-live-requests", "3",
        "--max-live-bytes", "4", "--max-tree-views", "5", "--max-settled-roots", "6", "--max-settled-bytes", "7"]).map(String::from)).unwrap();
    let want = altcanton_sync::MediatorLimits { max_live: 3, max_live_bytes: 4, max_tree_views: 5,
        max_settled_roots: 6, max_settled_bytes: 7 };
    assert_eq!(cfg.limits, want);
    let signer = altcanton_validation::topology::SigningKey::from_bytes(&[7; 32]);
    assert_eq!(cfg.mediator_config(SharedTopology::default(), signer).limits, want);
}

/// A zero limit refuses every tree, so each is refused at parse, as is a value that
/// is not a number.
#[test]
fn a_zero_or_unparseable_mediator_limit_is_refused() {
    for flag in ["--max-live-requests", "--max-live-bytes", "--max-tree-views", "--max-settled-roots",
        "--max-settled-bytes"] {
        for value in ["0", "x"] {
            let err = SyncConfig::parse(["--listen", "127.0.0.1:9000", "--topology-keypair", "t.json",
                flag, value].map(String::from)).unwrap_err();
            assert!(err.contains(flag), "{flag} {value}: {err}");
        }
    }
}

/// Issue #310: a chain domain refuses an existing counter whose `lock_ttl`, in microseconds, is
/// not strictly above its confirmation timeout. A counter created before #310 holds a count of
/// sequences, 40 by default, which fails; one created at the defaults passes.
#[test]
fn a_counter_whose_lock_ttl_does_not_cover_the_timeout_is_refused() {
    use altcanton_sync::on_chain::check_counter_lock_ttl;
    let err = check_counter_lock_ttl(40, 30_000).unwrap_err();
    assert!(err.contains("new relay key"), "{err}");
    assert!(check_counter_lock_ttl(30_000_000, 30_000).is_err(), "equal is refused");
    check_counter_lock_ttl(30_000_001, 30_000).expect("one microsecond above passes");
    check_counter_lock_ttl(60_000_000, 30_000).expect("the defaults pass");
}

/// Issue #317, A1: `--listen` takes TLS on either ordering path; no flag is plaintext, and a
/// half-given pair or a client CA without TLS is refused.
#[test]
fn the_listeners_tls_flags_pair_up() {
    assert!(SyncConfig::parse(sync_args(&[])).unwrap().tls.is_none());
    let e = SyncConfig::parse(sync_args(&["--tls-key", "k.pem"])).unwrap_err();
    assert_eq!(e, "--tls-key needs --tls-cert");
    let e = SyncConfig::parse(sync_args(&["--tls-client-ca", "ca.pem"])).unwrap_err();
    assert!(e.starts_with("--tls-client-ca needs --tls-cert"), "{e}");
    let e = SyncConfig::parse(sync_args(&["--tls-cert", "missing.pem", "--tls-key", "k.pem"])).unwrap_err();
    assert!(e.starts_with("--tls-cert: ") && e.contains("missing.pem"), "{e}");
}

/// Issue #317, D10: `--auth` and `--admin-user` go together, and the audience defaults to the
/// synchronizer's under its `--domain`.
#[tokio::test]
async fn the_admin_token_flags_parse_and_refuse_half_a_configuration() {
    let base = ["--listen", "127.0.0.1:9000", "--topology-keypair", "t.json"];
    let parse = |extra: &[&str]| SyncConfig::parse(base.iter().chain(extra).map(|s| s.to_string()));
    let open = parse(&[]).unwrap();
    assert!(open.admin_users.is_empty());
    assert!(!open.admin_auth().await.unwrap().is_on(), "--auth none by default");

    let dir = std::env::temp_dir().join(format!("altcanton-sync-auth-flags-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let secret = dir.join("secret");
    std::fs::write(&secret, b"a test secret of thirty-two bytes!").unwrap();
    let auth = format!("unsafe-hmac256={}", secret.display());
    let on = parse(&["--auth", &auth, "--admin-user", "ops", "--admin-user", "ci", "--admin-user", "ops",
        "--domain", "east"]).unwrap();
    assert_eq!(on.admin_users, ["ops", "ci"], "in order, once each");
    assert!(on.admin_auth().await.unwrap().is_on());

    for (extra, says) in [
        (vec!["--auth", auth.as_str()], "needs at least one --admin-user"),
        (vec!["--admin-user", "ops"], "--admin-user needs --auth"),
        (vec!["--auth-leeway", "5"], "need --auth"),
        (vec!["--auth", auth.as_str(), "--admin-user", "not a user id!"], "--admin-user"),
        (vec!["--auth", "bogus=x", "--admin-user", "ops"], "unknown verifier"),
    ] {
        let e = parse(&extra).unwrap_err();
        assert!(e.contains(says), "{extra:?}: {e}");
    }
    // D1: tokens in clear only with --auth on, no TLS, and a listener that is not loopback.
    assert!(!on.tokens_in_clear(), "127.0.0.1 is loopback");
    assert!(!open.tokens_in_clear(), "no tokens at all");
    let wide = SyncConfig::parse(["--listen", "0.0.0.0:9000", "--topology-keypair", "t.json", "--auth", &auth,
        "--admin-user", "ops"].map(String::from)).unwrap();
    assert!(wide.tokens_in_clear());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Issue #387: member authentication is on unless `--member-auth off` says otherwise. Both
/// values are asserted, so a parse arm that ignored the flag fails one of them.
#[test]
fn member_auth_is_on_by_default_and_off_on_request() {
    use altcanton_sync::MemberAuthMode;
    assert_eq!(SyncConfig::parse(sync_args(&[])).unwrap().member_auth, MemberAuthMode::On);
    assert_eq!(SyncConfig::parse(sync_args(&["--member-auth", "off"])).unwrap().member_auth, MemberAuthMode::Off);
    assert_eq!(SyncConfig::parse(sync_args(&["--member-auth", "on"])).unwrap().member_auth, MemberAuthMode::On);
    let e = SyncConfig::parse(sync_args(&["--member-auth", "maybe"])).unwrap_err();
    assert!(e.contains("--member-auth maybe"), "{e}");
}

/// Under `--ordering solana` no sequencer runs, so the flag would be dropped in silence.
#[test]
fn member_auth_needs_ordering_grpc() {
    let dir = tempdir("sync-member-auth");
    let key = write_keypair(&dir, "relay.json");
    let e = SyncConfig::parse(sync_args(&["--ordering", "solana", "--relay-keypair", key.to_str().unwrap(),
        "--batch-dir", dir.to_str().unwrap(), "--member-auth", "off"])).unwrap_err();
    assert!(e.starts_with("--member-auth needs --ordering grpc"), "{e}");
}
