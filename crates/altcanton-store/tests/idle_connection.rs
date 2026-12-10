//! SurrealDB 4.1 closes a WebSocket connection that answers no ping for three ping intervals
//! (close code 1008), where 4.0 kept it open. A participant can sit idle for as long as its
//! domains order nothing for it, and a store connection the server dropped would stop the
//! node at its next write. These tests pin that the client keeps an idle connection open.
//!
//! The server's ping interval defaults to 5 s, so a connection is closed after about 15 s of
//! silence. The fast tests run the server at a 1 s interval, under the client's own 5 s ping,
//! so only the client's pong answers keep the connection open.
//!
//! **A write after the idle time is not enough to tell.** The `surrealdb` 4.1 client
//! reconnects a closed WebSocket by itself and replays the session (sign-in, namespace,
//! database, even `session::id()`), so a dropped connection would pass that check. These
//! tests therefore also compare this process's TCP connections to the server, read with
//! `lsof`, before and after: a reconnect shows as a socket that was not there before.

use altcanton_store::testing::{count, query, TestServer};
use altcanton_store::SurrealStore;
use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::process::Command;
use std::time::{Duration, Instant};

const FAST_PINGS: &[(&str, &str)] = &[("SURREAL_WEBSOCKET_PING_FREQUENCY", "1s")];

/// Writes and reads one record, each bounded by the store's call timeout.
async fn write_then_read(store: &SurrealStore, id: &str) {
    query(store, &format!("CREATE probe:{id} SET n = 1")).await;
    assert_eq!(count(store, &format!("SELECT * FROM probe:{id}")).await, 1);
}

/// This process's established TCP connections to `port`, as `lsof` names them
/// (`127.0.0.1:<local port>->127.0.0.1:<port>`). The server is a child process, so every one
/// of them is a client's.
fn connections_to(port: u16) -> BTreeSet<String> {
    let out = Command::new("lsof")
        .args(["-a", "-p", &std::process::id().to_string(), "-nP",
            &format!("-iTCP@127.0.0.1:{port}"), "-sTCP:ESTABLISHED", "-Fn"])
        .output()
        .expect("these tests need `lsof` on PATH");
    String::from_utf8_lossy(&out.stdout).lines()
        .filter_map(|l| l.strip_prefix('n'))
        .map(str::to_string)
        .collect()
}

/// [`connections_to`] off the runtime's thread, so the client keeps answering pings while
/// `lsof` runs.
async fn connections(port: u16) -> BTreeSet<String> {
    tokio::task::spawn_blocking(move || connections_to(port)).await.expect("lsof task")
}

/// A reconnect that happened to reuse the old local port would pass, but the kernel hands
/// ports out in turn, so that needs the whole ephemeral range to wrap within the idle time.
async fn idle_then_use(server: &TestServer, idle: Duration) {
    let store = server.store("idle").await.with_timeout(Duration::from_secs(5));
    write_then_read(&store, "before").await;
    let before = connections(server.port()).await;
    assert!(!before.is_empty(), "lsof found no connection to port {}", server.port());
    tokio::time::sleep(idle).await;
    write_then_read(&store, "after").await;
    let after = connections(server.port()).await;
    assert!(!after.is_empty(), "lsof found no connection to port {} after the idle time", server.port());
    let new: Vec<_> = after.difference(&before).collect();
    assert!(new.is_empty(), "the store reconnected while idle: new {new:?}, before {before:?}");
}

/// The control: a client that never answers a ping is closed within three intervals, so the
/// server in [`an_idle_store_keeps_its_connection_past_the_ping_timeout`] does close idle
/// connections, and that test's survival is the client's doing.
#[tokio::test]
async fn the_server_closes_a_connection_that_answers_no_ping() {
    let server = TestServer::start_with_env(FAST_PINGS).await;
    let mut s = TcpStream::connect(("127.0.0.1", server.port())).expect("connect");
    s.set_read_timeout(Some(Duration::from_secs(15))).expect("timeout");
    write!(
        s,
        "GET /rpc HTTP/1.1\r\nHost: 127.0.0.1\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\
         Sec-WebSocket-Protocol: cbor\r\n\r\n"
    )
    .expect("handshake");
    let start = Instant::now();
    let mut seen = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let n = s.read(&mut buf).unwrap_or_else(|e| {
            panic!("the server kept a silent connection open for {:?}: {e}", start.elapsed())
        });
        if n == 0 {
            break;
        }
        seen.extend_from_slice(&buf[..n]);
    }
    let elapsed = start.elapsed();
    let text = String::from_utf8_lossy(&seen);
    assert!(text.starts_with("HTTP/1.1 101"), "no upgrade: {text}");
    // A close frame is opcode 8 with FIN set, 0x88; its payload starts with the code, 1008.
    let body = &seen[seen.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4..];
    let close = body.windows(4).position(|w| w[0] == 0x88 && w[2..4] == 1008u16.to_be_bytes());
    assert!(close.is_some(), "closed without a 1008 close frame after {elapsed:?}: {body:?}");
    assert!(elapsed < Duration::from_secs(10), "closed only after {elapsed:?}");
}

/// The issue's test: an idle store, then a write and a read on the same connection. The idle
/// time is six intervals, twice the server's close window.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_idle_store_keeps_its_connection_past_the_ping_timeout() {
    let server = TestServer::start_with_env(FAST_PINGS).await;
    idle_then_use(&server, Duration::from_secs(6)).await;
}

/// The same at the server's default settings, the ones a node runs against: 20 s idle, past
/// the default close window of 15 s. Here the client's own 5 s pings would keep the
/// connection open even without its pong answers; this is the case a node meets.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_idle_store_keeps_its_connection_at_the_default_ping_interval() {
    let server = TestServer::start().await;
    idle_then_use(&server, Duration::from_secs(20)).await;
}
