use altcanton_model::PartyId;
use altcanton_sync::SyncConfig;

#[test]
fn parses_listen() {
    let c = SyncConfig::parse(["--listen", "127.0.0.1:50051", "--parties", "alice=p1"]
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
    let cfg = SyncConfig::parse(["--listen", "127.0.0.1:9000", "--parties", "alice=p1,bob=p2"]
        .map(String::from)).unwrap();
    assert_eq!(cfg.deadline_offset, 20);
    assert_eq!(cfg.deadline_backstop_ms, 30_000);
    assert_eq!(cfg.mediator, "mediator");
    assert_eq!(cfg.parties.hosts(&PartyId("alice".into()), 0), Some("p1"));
}

#[test]
fn a_mediator_name_colliding_with_a_participant_is_refused() {
    let err = SyncConfig::parse(["--listen", "127.0.0.1:9000", "--parties", "alice=p1",
        "--mediator", "p1"].map(String::from)).unwrap_err();
    assert!(err.contains("p1"), "{err}");
}

#[test]
fn parties_are_required() {
    let err = SyncConfig::parse(["--listen", "127.0.0.1:9000"].map(String::from)).unwrap_err();
    assert!(err.contains("--parties"), "{err}");
}

/// §7.1 reserves `synchronizer` for the sequencer's own events. A mediator
/// subscribing under it would receive the sequencer's traffic and the sequencer
/// would answer to a name two actors hold.
#[test]
fn the_reserved_synchronizer_identifier_is_refused() {
    let err = SyncConfig::parse(["--listen", "127.0.0.1:9000", "--parties", "alice=p1",
        "--mediator", "synchronizer"].map(String::from)).unwrap_err();
    assert!(err.contains("synchronizer"), "{err}");
}
