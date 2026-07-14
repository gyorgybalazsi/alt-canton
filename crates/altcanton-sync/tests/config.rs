use altcanton_sync::SyncConfig;

#[test]
fn parses_listen() {
    let c = SyncConfig::parse(["--listen", "127.0.0.1:50051"].into_iter().map(String::from)).unwrap();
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
