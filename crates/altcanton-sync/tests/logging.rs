//! Issue #62: the event stream's subscriber never makes the emitting task wait on
//! the reader, and a gap it leaves is reported.
//!
//! The writer here stands in for a stderr pipe whose reader stopped draining: it
//! blocks every write until the test opens its gate. The subscriber is the one
//! `logging::init` installs, built over that writer instead of stderr, and
//! installed per thread with `with_default`, so the tests here can share a binary.

use altcanton_sync::logging::{self, BUFFERED_LINES, DROP_REPORT_EVERY};
use std::io::Write;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use tracing::Dispatch;

/// A writer that blocks until its gate opens, then keeps what it is given.
#[derive(Clone)]
struct Gated {
    open: Arc<(Mutex<bool>, Condvar)>,
    out: Arc<Mutex<Vec<u8>>>,
}

impl Gated {
    fn closed() -> Self {
        Gated { open: Arc::new((Mutex::new(false), Condvar::new())), out: Arc::new(Mutex::new(Vec::new())) }
    }
    fn open(&self) {
        *self.open.0.lock().unwrap() = true;
        self.open.1.notify_all();
    }
    fn lines(&self) -> usize {
        self.out.lock().unwrap().iter().filter(|b| **b == b'\n').count()
    }
    fn events(&self) -> Vec<serde_json::Value> {
        String::from_utf8(self.out.lock().unwrap().clone()).unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).expect("every line is one JSON object"))
            .collect()
    }
}

impl Write for Gated {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let (lock, cvar) = &*self.open;
        let _open = cvar.wait_while(lock.lock().unwrap(), |open| !*open).unwrap();
        self.out.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Emits `count` events from a thread of its own, so a writer that blocks the
/// emitter fails the test at a timeout rather than hanging it.
fn emit(dispatch: &Dispatch, count: usize) {
    let (done, finished) = std::sync::mpsc::channel();
    let emitter = dispatch.clone();
    std::thread::spawn(move || {
        tracing::dispatcher::with_default(&emitter, || {
            for i in 0..count {
                tracing::info!(node = "sync", sequence = i, "sequenced");
            }
        });
        done.send(()).unwrap();
    });
    finished.recv_timeout(Duration::from_secs(30)).expect("every emit returns while the writer is blocked");
}

fn filter() -> tracing_subscriber::EnvFilter {
    tracing_subscriber::EnvFilter::new("altcanton_sync=info,logging=info")
}

fn reports(events: &[serde_json::Value]) -> Vec<&serde_json::Value> {
    events.iter().filter(|e| e["fields"]["message"] == "events dropped: the stderr reader fell behind").collect()
}

/// **A reader that never drains costs events, not progress.** Twice the queue's
/// worth of events are emitted while the writer is blocked. Every emit returns,
/// the overflow is counted, and once the writer drains, one WARN reports the
/// total, under the node it was given.
#[tokio::test(start_paused = true)]
async fn a_stalled_reader_drops_events_and_the_drop_is_reported() {
    let gate = Gated::closed();
    let (subscriber, logging) = logging::subscriber(gate.clone(), filter());
    let dispatch = Dispatch::new(subscriber);

    let emitted = BUFFERED_LINES * 2;
    emit(&dispatch, emitted);
    let dropped = logging.dropped();
    // The worker holds at most one line in the blocked write, beside the queue.
    assert!(dropped >= emitted - BUFFERED_LINES - 1, "dropped {dropped} of {emitted}");
    assert!(dropped < emitted, "the queue kept {BUFFERED_LINES} lines, so not every event dropped");

    // The reporter runs on this current-thread runtime, so it sees the dispatch
    // installed here. The writer drains first, so the report finds room.
    // It waits for the drain, so its own WARN is not dropped too and counted
    // again: that path is the next test's.
    let _installed = tracing::dispatcher::set_default(&dispatch);
    gate.open();
    let kept = emitted - dropped;
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while gate.lines() < kept {
        assert!(std::time::Instant::now() < deadline, "the writer drained {} of {kept}", gate.lines());
        std::thread::sleep(Duration::from_millis(10));
    }
    let reporter = logging.report_drops("sync");
    tokio::time::sleep(DROP_REPORT_EVERY * 3).await;
    reporter.abort();
    drop(_installed);
    drop(dispatch);
    drop(logging); // flushes the queue

    let events = gate.events();
    let reports = reports(&events);
    assert_eq!(reports.len(), 1, "one report, since nothing dropped after it: {reports:?}");
    assert_eq!(reports[0]["level"], "WARN");
    assert_eq!(reports[0]["fields"]["node"], "sync");
    assert_eq!(reports[0]["fields"]["dropped_total"], dropped as u64);
    assert_eq!(reports[0]["fields"]["dropped_since_last"], dropped as u64);
    let kept = events.iter().filter(|e| e["fields"]["message"] == "sequenced").count();
    assert_eq!(kept + dropped, emitted, "every event either reached the writer or was counted");
}

/// **No drop, no report.** A reader that keeps up sees its events and nothing
/// else, however many checks the reporter makes.
#[tokio::test(start_paused = true)]
async fn a_reader_that_keeps_up_sees_no_report() {
    let gate = Gated::closed();
    gate.open();
    let (subscriber, logging) = logging::subscriber(gate.clone(), filter());
    let dispatch = Dispatch::new(subscriber);
    let _installed = tracing::dispatcher::set_default(&dispatch);
    let reporter = logging.report_drops("sync");
    for i in 0..10 {
        tracing::info!(node = "sync", sequence = i, "sequenced");
        tokio::time::sleep(DROP_REPORT_EVERY).await;
    }
    reporter.abort();
    drop(_installed);
    drop(dispatch);
    assert_eq!(logging.dropped(), 0);
    drop(logging);

    let events = gate.events();
    assert_eq!(events.len(), 10, "{events:?}");
    assert!(reports(&events).is_empty());
}

/// **A report that is dropped itself is made again.** While the reader stays
/// stalled, each check finds the count grown by its own lost WARN and tries
/// again, so the total reaches the stream at the first check after the drain,
/// counting the lost reports too.
#[tokio::test(start_paused = true)]
async fn a_dropped_report_is_made_again_once_the_reader_drains() {
    let gate = Gated::closed();
    let (subscriber, logging) = logging::subscriber(gate.clone(), filter());
    let dispatch = Dispatch::new(subscriber);
    // One line blocks in the worker's write, and the queue fills behind it.
    let emitted = BUFFERED_LINES + 1 + 100;
    emit(&dispatch, emitted);
    let _installed = tracing::dispatcher::set_default(&dispatch);
    let dropped = logging.dropped();
    assert!(dropped >= 100, "dropped {dropped}");

    let reporter = logging.report_drops("sync");
    tokio::time::sleep(DROP_REPORT_EVERY * 3).await;
    let lost = logging.dropped() - dropped;
    assert!(lost >= 3, "every report made while the reader is stalled is lost: {lost}");

    gate.open();
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while gate.lines() < emitted - dropped {
        assert!(std::time::Instant::now() < deadline, "the writer drained {}", gate.lines());
        std::thread::sleep(Duration::from_millis(10));
    }
    tokio::time::sleep(DROP_REPORT_EVERY * 3).await;
    reporter.abort();
    drop(_installed);
    drop(dispatch);
    let total = logging.dropped();
    drop(logging);

    let events = gate.events();
    let reports = reports(&events);
    assert_eq!(reports.len(), 1, "{reports:?}");
    assert_eq!(reports[0]["fields"]["dropped_total"], total as u64);
    assert_eq!(total, dropped + lost, "nothing dropped after the drain");
}

/// **The participant's copy is this one.** Neither crate may depend on the other,
/// so each holds `logging.rs`, and only the line naming the other copy differs.
#[test]
fn the_two_copies_of_the_logging_module_agree() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let sync = std::fs::read_to_string(dir.join("src/logging.rs")).unwrap();
    let participant = std::fs::read_to_string(dir.join("../altcanton-participant/src/logging.rs")).unwrap();
    let mine = "//! `altcanton-participant` holds an identical copy of this module in its own";
    let theirs = "//! `altcanton-sync` holds an identical copy of this module in its own";
    assert!(sync.contains(mine) && participant.contains(theirs));
    assert_eq!(sync.replace(mine, theirs), participant);
}
