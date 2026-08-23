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
        ["--id","p1","--parties","alice","--synchronizer","http://x","--store-uri","neo4j://127.0.0.1:7687","--store-user","neo4j","--store-pass","pw"]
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

/// The mirror of `listen_without_a_component_is_rejected`: a component registers
/// with the submission service, which is not bound without --listen.
#[test]
fn component_without_listen_is_rejected() {
    let err = parse_err(&[
        "--id", "p1", "--synchronizer", "http://x", "--component", "c=/a.wasm",
    ]);
    assert!(err.contains("--listen"), "{err}");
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
