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
