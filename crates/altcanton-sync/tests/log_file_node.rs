//! Issue #363, end to end: the synchronizer binary writes its full event stream
//! to its log file and only WARN and above to stderr, unless told otherwise.

use altcanton_proto::{Envelope, SequencerClient, SubmitRequest};
use solana_keypair::Keypair;
use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

const SUBMITS: u64 = 5;

/// Kills the node however the test ends.
struct KillOnDrop(Child);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn events(path: &Path) -> Vec<serde_json::Value> {
    std::fs::read_to_string(path).unwrap_or_default().lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("every line is one JSON object: {e}: {l}")))
        .collect()
}

/// Runs the synchronizer with `stderr_level` in `LOG_LEVEL_STDERR` (unset for
/// `None`), orders [`SUBMITS`] broadcasts, waits for them in the file, stops it,
/// and returns the file's events and stderr's text.
async fn run(name: &str, stderr_level: Option<&str>) -> (Vec<serde_json::Value>, String) {
    run_with(name, stderr_level, true).await
}

/// [`run`], and with `flag` false, no `--log-file`: the node runs in the test's
/// folder and writes its default, `log/synchronizer.log` there.
async fn run_with(name: &str, stderr_level: Option<&str>, flag: bool) -> (Vec<serde_json::Value>, String) {
    let dir = std::env::temp_dir().join(format!("altcanton-log-file-node-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let keypair = dir.join("topology.json");
    solana_keypair::write_keypair_file(&Keypair::new(), &keypair).unwrap();
    // A folder that does not exist yet: the node creates it. With the flag it is
    // named explicitly; without it, it is the default under the working folder.
    let log = dir.join("log/synchronizer.log");
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_altcanton-sync"));
    cmd.args(["--listen", &format!("127.0.0.1:{port}"), "--topology-keypair", keypair.to_str().unwrap(),
            // Issue #387: a bare client drives this sequencer, and no member key signs for it.
            "--member-auth", "off"])
        .current_dir(&dir)
        .env_remove("RUST_LOG")
        .env_remove("LOG_LEVEL_STDERR")
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    if flag {
        cmd.args(["--log-file", log.to_str().unwrap()]);
    }
    if let Some(level) = stderr_level {
        cmd.env("LOG_LEVEL_STDERR", level);
    }
    let mut sync = KillOnDrop(cmd.spawn().unwrap());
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
    for i in 0..SUBMITS {
        client.submit(SubmitRequest { sender: "S".into(), envelopes: vec![Envelope::broadcast(vec![i as u8])],
            nullifiers: vec![], release: None, max_record_time: None }).await.unwrap();
    }
    // The file is written by a background thread: wait for the last line.
    let sequenced = |events: &[serde_json::Value]| events.iter().filter(|e| e["fields"]["message"] == "sequenced").count();
    for _ in 0..100 {
        if sequenced(&events(&log)) as u64 >= SUBMITS { break; }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    drop(sync);
    let mut captured = String::new();
    stderr.read_to_string(&mut captured).unwrap();
    let events = events(&log);
    let _ = std::fs::remove_dir_all(&dir);
    (events, captured)
}

/// **By default the file holds the stream and stderr holds no INFO line.**
#[tokio::test(flavor = "multi_thread")]
async fn the_file_holds_the_stream_and_stderr_holds_no_info_by_default() {
    let (events, stderr) = run("default", None).await;
    let messages: Vec<_> = events.iter().map(|e| e["fields"]["message"].as_str().unwrap_or_default()).collect();
    assert!(messages.contains(&"sequencer listening"), "{messages:?}");
    assert!(messages.contains(&"mediator subscribed"), "{messages:?}");
    let sequenced: Vec<_> = events.iter().filter(|e| e["fields"]["message"] == "sequenced").collect();
    assert_eq!(sequenced.len() as u64, SUBMITS, "{messages:?}");
    for e in &sequenced {
        assert_eq!(e["level"], "INFO");
        assert_eq!(e["fields"]["node"], "synchronizer", "{e}");
        assert_eq!(e["span"]["name"], "sequencer", "the identity span reaches the file: {e}");
    }
    assert!(!stderr.contains(r#""level":"INFO""#), "stderr holds no INFO line: {stderr}");
    assert!(!stderr.contains("sequenced"), "{stderr}");
}

/// **`LOG_LEVEL_STDERR` lowers stderr's level**, as Canton's `LOG_LEVEL_STDOUT`
/// does, and the file is unchanged by it.
#[tokio::test(flavor = "multi_thread")]
async fn log_level_stderr_lowers_stderr_to_info() {
    let (events, stderr) = run("info", Some("info")).await;
    assert!(stderr.lines().any(|l| l.contains(r#""message":"sequencer listening""#)), "{stderr}");
    assert!(events.iter().any(|e| e["fields"]["message"] == "sequencer listening"));
}

/// **Without `--log-file` the node writes `log/synchronizer.log` under its
/// working folder**, creating the folder.
#[tokio::test(flavor = "multi_thread")]
async fn the_default_file_is_log_synchronizer_log() {
    let (events, _) = run_with("default-path", None, false).await;
    assert!(events.iter().any(|e| e["fields"]["message"] == "sequencer listening"), "{events:?}");
    assert_eq!(events.iter().filter(|e| e["fields"]["message"] == "sequenced").count() as u64, SUBMITS);
}
