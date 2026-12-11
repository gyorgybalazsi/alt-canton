//! Issue #62, end to end: the synchronizer binary keeps ordering while nothing
//! reads its stderr.
//!
//! The pipe is created and never drained, at the default filter with stderr
//! lowered to INFO, where `sequenced` is written on every submit. A pipe holds 64 KiB on Linux and on
//! macOS, so a synchronous writer stalls the ordering actor within a few hundred
//! submits, and the next submit never answers.

use altcanton_proto::{Envelope, SequencerClient, SubmitRequest};
use solana_keypair::Keypair;
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

/// Comfortably past a 64 KiB pipe: a `sequenced` line is a few hundred bytes.
const SUBMITS: u64 = 2_000;

/// Kills the node however the test ends, so a failed assertion leaves no
/// synchronizer running.
struct KillOnDrop(Child);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_synchronizer_orders_while_nobody_reads_its_stderr() {
    let dir = std::env::temp_dir().join(format!("altcanton-logging-stall-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let keypair = dir.join("topology.json");
    solana_keypair::write_keypair_file(&Keypair::new(), &keypair).unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let sync = Command::new(env!("CARGO_BIN_EXE_altcanton-sync"))
        .args(["--listen", &format!("127.0.0.1:{port}"), "--topology-keypair", keypair.to_str().unwrap(),
            // Issue #387: a bare client drives this sequencer, and no member key signs for it.
            "--member-auth", "off"])
        // stderr at INFO, so `sequenced` reaches the pipe: at its WARN default
        // (issue #363) the pipe would never fill.
        .args(["--log-level-stderr", "info", "--log-file", dir.join("sync.log").to_str().unwrap()])
        .env_remove("RUST_LOG")
        .env_remove("LOG_LEVEL_STDERR")
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut sync = KillOnDrop(sync);
    let mut stderr = sync.0.stderr.take().unwrap();
    let url = format!("http://127.0.0.1:{port}");

    let mut client = None;
    for _ in 0..100 {
        if let Ok(c) = SequencerClient::connect(url.clone()).await {
            client = Some(c);
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let mut client = client.expect("the synchronizer answers");

    let ordered = tokio::time::timeout(Duration::from_secs(60), async {
        for i in 0..SUBMITS {
            let resp = client
                .submit(SubmitRequest { sender: "S".into(), envelopes: vec![Envelope::broadcast(i.to_le_bytes().to_vec())],
                    nullifiers: vec![], release: None, max_record_time: None })
                .await
                .unwrap()
                .into_inner();
            assert_eq!(resp.sequence, i);
        }
    })
    .await;

    // Read what the pipe holds, then stop the node. The pipe's contents prove the
    // stream was on, at INFO, and filled the pipe: otherwise this test proves
    // nothing about a stalled reader.
    drop(sync);
    let mut captured = Vec::new();
    stderr.read_to_end(&mut captured).unwrap();
    let _ = std::fs::remove_dir_all(&dir);

    assert!(ordered.is_ok(), "a submit hung while nobody read stderr");
    // The pipe keeps whole lines only up to its capacity, so a full one reads a
    // little under 64 KiB. macOS starts a pipe at 16 KiB and grows it.
    assert!(captured.len() >= 16 * 1024, "the stream filled the pipe: {} bytes", captured.len());
    let text = String::from_utf8_lossy(&captured);
    assert!(text.lines().any(|l| l.contains(r#""message":"sequenced""#)), "{}", &text[..text.len().min(2000)]);
}
