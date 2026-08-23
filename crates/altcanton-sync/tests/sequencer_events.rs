//! The sequencer's events, read back as the JSON a real subscriber writes.
//!
//! The Layer 3 demo runs the sequencer and both participants in one process, so
//! an event is only useful if it says which node emitted it. That is what the
//! `sequencer` span carries, and this test asserts the span survives into the
//! JSON rather than asserting that some function was called.
//!
//! One test in this file on purpose: `set_global_default` takes effect once per
//! process, and an integration-test file compiles to its own binary. A second
//! test here would write into the same buffer and break these counts.

use altcanton_sync::SequencerHandle;
use std::io::Write;
use std::sync::{Arc, Mutex};

/// A writer the test can read back. `tracing_subscriber` accepts any
/// `Fn() -> impl Write` as its writer factory, so a clone per event is enough.
#[derive(Clone)]
struct Buffer(Arc<Mutex<Vec<u8>>>);

impl Write for Buffer {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().write(bytes)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn events(buffer: &Buffer) -> Vec<serde_json::Value> {
    let captured = String::from_utf8(buffer.0.lock().unwrap().clone()).unwrap();
    captured
        .lines()
        .map(|line| serde_json::from_str(line).expect("every line is one JSON object"))
        .collect()
}

fn with_message<'a>(events: &'a [serde_json::Value], message: &str) -> Vec<&'a serde_json::Value> {
    events.iter().filter(|e| e["fields"]["message"] == message).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_sequencer_reports_the_order_it_assigned_and_the_subscriber_it_dropped() {
    let buffer = Buffer(Arc::new(Mutex::new(Vec::new())));
    let writer = buffer.clone();
    let subscriber = tracing_subscriber::fmt()
        .json()
        .with_current_span(true)
        .with_span_list(true)
        .with_max_level(tracing::Level::DEBUG)
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::set_global_default(subscriber).unwrap();

    // Capacity 2, so `slow` fills and is reaped while `fast` keeps up. This is
    // `sequencer_core.rs`'s slow-subscriber shape, driven for its events instead
    // of for its delivery.
    let h = SequencerHandle::spawn(2);
    let mut slow = h.subscribe("slow".into()).await;
    let mut fast = h.subscribe("fast".into()).await;
    for i in 0..10u8 {
        h.submit("x".into(), vec![i]).await;
        fast.recv().await.unwrap();
    }
    while slow.try_recv().is_ok() {}

    let events = events(&buffer);

    assert_eq!(with_message(&events, "subscribed").len(), 2, "one per registration");

    let sequenced = with_message(&events, "sequenced");
    assert_eq!(sequenced.len(), 10, "one event per assigned sequence");
    assert_eq!(sequenced[0]["fields"]["seq"], 0);
    assert_eq!(sequenced[0]["fields"]["sender"], "x");
    assert_eq!(sequenced[0]["fields"]["bytes"], 1);
    assert_eq!(sequenced[9]["fields"]["seq"], 9);
    assert_eq!(
        sequenced[0]["span"]["name"], "sequencer",
        "an event with no node on it cannot be read in the demo, where three nodes share one process"
    );

    // The reap closes the channel rather than erroring it. That is why a reaped
    // participant sees `Ok(None)` from its gRPC stream and not `Err`: the service
    // wraps this very receiver in a `ReceiverStream`, which ends cleanly when the
    // sequencer drops its sender. `run.rs`'s end-of-stream arm is the one that
    // fires, and this is the measurement behind that claim.
    //
    // Bounded, because the failure mode is a hang: if the reap never happens the
    // sender is still alive and `recv` waits for ever. A hanging test blocks the
    // suite instead of reporting.
    let closed = tokio::time::timeout(std::time::Duration::from_secs(5), slow.recv())
        .await
        .expect("a reaped subscriber's channel closes promptly");
    assert!(closed.is_none(), "the channel closes, it does not error");

    let dropped = with_message(&events, "dropping subscriber");
    assert_eq!(dropped.len(), 1, "exactly the slow subscriber");
    assert_eq!(
        dropped[0]["level"], "WARN",
        "a reaped subscriber stops receiving the ledger, which is not an informational fact"
    );
    assert_eq!(
        dropped[0]["fields"]["subscriber"], "slow",
        "the id is a field and not only a span, because the span is INFO and this is WARN"
    );
    assert_eq!(
        dropped[0]["fields"]["reason"], "full",
        "this subscriber fell behind and is losing the ledger; a reader has to tell \
         that from an orderly hangup, which reports `closed`"
    );
}
