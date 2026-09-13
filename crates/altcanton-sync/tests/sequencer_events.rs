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

use altcanton_proto::Envelope;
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
    // Scoped to this project's targets rather than a bare max level. These
    // assertions match on `fields.message` alone, so an unscoped capture would be
    // correct only for as long as no dependency emits an event called `sequenced`
    // or `dropping subscriber`. It also keeps the buffer small.
    let subscriber = tracing_subscriber::fmt()
        .json()
        .with_current_span(true)
        .with_span_list(true)
        .with_env_filter(tracing_subscriber::EnvFilter::new(
            "altcanton_sync=debug,altcanton_participant=debug,altcanton_view=debug",
        ))
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::set_global_default(subscriber).unwrap();

    // Capacity 2, so `slow` fills and is dropped while `fast` keeps up. This is
    // `sequencer_core.rs`'s slow-subscriber shape, driven for its events instead
    // of for its delivery.
    let h = SequencerHandle::spawn(2);
    let mut slow = h.subscribe("slow".into()).await;
    let mut fast = h.subscribe("fast".into()).await;
    for i in 0..10u8 {
        h.submit("x".into(), vec![Envelope::broadcast(vec![i])]).await.unwrap();
        fast.recv().await.unwrap();
    }
    while slow.try_recv().is_ok() {}

    let first_pass = events(&buffer);

    assert_eq!(with_message(&first_pass, "subscribed").len(), 2, "one per registration");

    let sequenced = with_message(&first_pass, "sequenced");
    assert_eq!(sequenced.len(), 10, "one event per assigned sequence");
    assert_eq!(sequenced[0]["fields"]["seq"], 0);
    assert_eq!(sequenced[0]["fields"]["sender"], "x");
    assert_eq!(sequenced[0]["fields"]["bytes"], 1);
    // A reader of a 3d trace has to see how wide a batch was, not only how many
    // bytes it carried. One confirmation request is one sequence and many
    // envelopes, so the count is what says the request was addressed at all.
    assert_eq!(sequenced[0]["fields"]["envelopes"], 1);
    assert_eq!(
        sequenced[0]["fields"]["node"], "synchronizer",
        "every event in this project names its emitter as a field, not only through a span"
    );
    assert_eq!(sequenced[9]["fields"]["seq"], 9);
    assert_eq!(
        sequenced[0]["span"]["name"], "sequencer",
        "an event with no node on it cannot be read in the demo, where three nodes share one process"
    );

    // The drop closes the channel rather than erroring it. That is why a dropped
    // participant sees `Ok(None)` from its gRPC stream and not `Err`: the service
    // wraps this very receiver in a `ReceiverStream`, which ends cleanly when the
    // sequencer drops its sender. `run.rs`'s end-of-stream arm is the one that
    // fires, and this is the measurement behind that claim.
    //
    // Bounded, because the failure mode is a hang: if the drop never happens the
    // sender is still alive and `recv` waits for ever. A hanging test blocks the
    // suite instead of reporting.
    let closed = tokio::time::timeout(std::time::Duration::from_secs(5), slow.recv())
        .await
        .expect("a dropped subscriber's channel closes promptly");
    assert!(closed.is_none(), "the channel closes, it does not error");

    let dropped = with_message(&first_pass, "dropping subscriber");
    assert_eq!(dropped.len(), 1, "exactly the slow subscriber");
    assert_eq!(
        dropped[0]["level"], "WARN",
        "a dropped subscriber stops receiving the ledger, which is not an informational fact"
    );
    assert_eq!(
        dropped[0]["fields"]["subscriber"], "slow",
        "the sequencer span carries no fields, so who was dropped is this event's own"
    );
    assert_eq!(
        dropped[0]["fields"]["reason"], "full",
        "this subscriber fell behind and is losing the ledger; a reader has to tell \
         that from an orderly hangup, which reports `closed`"
    );

    // The other cause, driven by dropping a receiver. It drops on the next
    // submit like any other. It reports at WARN too: this actor sees the same
    // `Closed` whether the subscriber shut down or was killed, and `reason` carries
    // the only thing it does know.
    let gone = h.subscribe("gone".into()).await;
    drop(gone);
    h.submit("x".into(), vec![Envelope::broadcast(vec![99])]).await.unwrap();
    fast.recv().await.unwrap();

    let after = events(&buffer);
    let hangups: Vec<&serde_json::Value> = with_message(&after, "dropping subscriber")
        .into_iter()
        .filter(|e| e["fields"]["reason"] == "closed")
        .collect();
    assert_eq!(hangups.len(), 1, "one hangup, dropped on the next submit");
    assert_eq!(
        hangups[0]["level"], "WARN",
        "a hangup reads the same to this actor whether the subscriber shut down or was \
         killed, so it reports both and lets `reason` carry what it does know"
    );
    assert_eq!(hangups[0]["fields"]["subscriber"], "gone");
    assert_eq!(hangups[0]["fields"]["node"], "synchronizer");
}
