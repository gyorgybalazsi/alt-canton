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
    assert_eq!(cfg.synchronizer, "http://127.0.0.1:50051");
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
        ["--id","p1","--synchronizer","http://x","--store-uri","neo4j://127.0.0.1:7687","--store-user","neo4j","--store-pass","pw"]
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
