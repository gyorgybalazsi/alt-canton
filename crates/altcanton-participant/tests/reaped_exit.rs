//! Issue #61, at the process boundary: a participant the synchronizer reaps for lag
//! exits non-zero, so a supervisor watching it sees a failure, not an orderly stop.
//!
//! The binary runs its 3a path, with no store, against a real sequencer behind the
//! real gRPC service in this process. The store-backed path ends in the same error,
//! which `apply_loop.rs`'s `a_participant_reaped_for_lag_stops_with_an_error` drives
//! through a real reap; `main` returns that error as it returns every other.
//!
//! Unix only: the test freezes the child with SIGSTOP so it stops reading.

#![cfg(unix)]

use altcanton_proto::{Envelope, SequencerServer};
use altcanton_sync::{SequencerHandle, SequencerService};
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tonic::transport::Server;

fn signal(pid: u32, sig: &str) {
    let status = Command::new("kill").args([sig, &pid.to_string()]).status().expect("kill runs");
    assert!(status.success(), "kill {sig} {pid}");
}

/// **A reaped participant exits non-zero.** The child subscribes and reports one
/// probe message, which proves its subscription is live. Then it is frozen, so it
/// stops reading: HTTP/2 flow control stalls the server's send, its channel at the
/// sequencer (4 deep) fills, and the sequencer drops it on a later submit. Thawed,
/// it reads what was in flight, its stream ends cleanly, and before #61 it exited
/// 0 there.
const SUBMITS: usize = 256;

#[tokio::test(flavor = "multi_thread")]
async fn a_participant_reaped_for_lag_exits_non_zero() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = SequencerHandle::spawn_on(altcanton_model::DomainId::default_domain(), "mediator", 4);
    let svc = SequencerService::new(handle.clone());
    tokio::spawn(Server::builder().add_service(SequencerServer::new(svc))
        .serve_with_incoming(TcpListenerStream::new(listener)));

    let log_dir = std::env::temp_dir().join(format!("altcanton-reaped-exit-{}", std::process::id()));
    let log_file = log_dir.join("p1.log").to_str().unwrap().to_string();
    let mut child = Command::new(env!("CARGO_BIN_EXE_altcanton-participant"))
        .args(["--id", "p1", "--synchronizer", &format!("http://{addr}")])
        // The test reads `delivered` at INFO off stderr, whose default is WARN
        // (issue #363), and keeps the log file out of this crate's folder.
        .args(["--log-level-stderr", "info", "--log-file", &log_file])
        .stdout(Stdio::null()).stderr(Stdio::piped())
        .spawn().expect("the participant binary runs");
    let pid = child.id();
    // Every stderr line, as it arrives, so the test can wait for one and still
    // read the rest once the child has exited.
    let (lines_tx, lines) = mpsc::channel::<String>();
    let stderr = child.stderr.take().unwrap();
    let pump = std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            let _ = lines_tx.send(line);
        }
    });

    // The probe: resubmitted until the child reports one, because it may not have
    // subscribed yet, and delivery is live-only.
    let mut seen = Vec::new();
    'probe: for _ in 0..100 {
        handle.submit("p2".into(), vec![Envelope::broadcast(b"probe".to_vec())]).await.unwrap();
        let deadline = std::time::Instant::now() + Duration::from_millis(200);
        while let Some(left) = deadline.checked_duration_since(std::time::Instant::now()) {
            match lines.recv_timeout(left) {
                Ok(line) => {
                    let delivered = line.contains("\"delivered\"");
                    seen.push(line);
                    if delivered { break 'probe; }
                }
                Err(_) => break,
            }
        }
    }
    assert!(seen.iter().any(|l| l.contains("\"delivered\"")), "the child never reported the probe: {seen:#?}");

    signal(pid, "-STOP");
    // 256 broadcasts of 64 KiB, 16 MiB: eight times the 2 MiB receive window hyper
    // gives a client's stream by default, plus the channel's 4. Without a reap the
    // child never exits, and the test fails on its wait rather than passing.
    for _ in 0..SUBMITS {
        handle.submit("p2".into(), vec![Envelope::broadcast(vec![0xff; 64 * 1024])]).await.unwrap();
    }
    signal(pid, "-CONT");

    let status = tokio::task::spawn_blocking(move || {
        for _ in 0..600 {
            if let Some(status) = child.try_wait().unwrap() { return Some(status); }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = child.kill();
        None
    }).await.unwrap();
    pump.join().unwrap();
    seen.extend(lines.try_iter());
    let _ = std::fs::remove_dir_all(&log_dir);
    let status = status.unwrap_or_else(|| panic!("the reaped child never exited: {seen:#?}"));
    assert!(!status.success(), "a reaped participant must not exit 0 (issue #61): {status}; {seen:#?}");
    assert!(seen.iter().any(|l| l.contains("subscription ended") && l.contains("\"ERROR\"")),
        "it says why, at ERROR: {seen:#?}");
    assert!(seen.iter().any(|l| l.starts_with("Error: SubscriptionEnded") && l.contains("\"default\"")),
        "`main`'s error names the domain: {seen:#?}");
    // Only the junk, not the probes. The submit that triggers the reap is never
    // delivered, so a reap leaves at most `SUBMITS - 1`; fewer is the lost tail.
    let junk = seen.iter().filter(|l| l.contains("\"delivered\"") && l.contains("\"bytes\":65536")).count();
    assert!(junk < SUBMITS - 1, "it lost the tail, so its stream's end was a reap: {junk} of {SUBMITS} delivered");
}
