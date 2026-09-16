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
    assert_eq!(cfg.party_map.hosts(&PartyId("bob".into()), 0), Some("p2"));
}

/// §13: one misspelling between the two processes sends every informee tree
/// nowhere. The default keeps a test fixture and the demo on one spelling.
#[test]
fn the_mediator_identifier_defaults_to_mediator() {
    let cfg = ParticipantConfig::parse(
        ["--id", "p1", "--synchronizer", "http://127.0.0.1:1"].map(String::from),
    )
    .unwrap();
    assert_eq!(cfg.mediator, "mediator");
}

#[test]
fn the_mediator_identifier_takes_the_value_its_flag_carries() {
    let cfg = ParticipantConfig::parse(
        ["--id", "p1", "--synchronizer", "http://127.0.0.1:1", "--mediator", "m0"]
            .map(String::from),
    )
    .unwrap();
    assert_eq!(cfg.mediator, "m0");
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
