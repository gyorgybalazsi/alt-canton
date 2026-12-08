//! The chain pump: what feeds the mediator under `--ordering solana`.
//!
//! **Neither test needs a chain.** The stream is `tokio_stream::iter`, so what these pin is the
//! pump's own rule and nothing else.

use altcanton_chain::reader::ReadError;
use altcanton_chain::Delivery;
use altcanton_proto::SequencedMessage;
use altcanton_sync::pump;
use std::time::Duration;
use tokio::sync::mpsc;

/// **A full inbox holds the pump; it never drops a sequence.** This is the Solana ordering
/// design's back-pressure rule, and row D2 is what proves the rule is load-bearing.
#[tokio::test]
async fn a_full_inbox_holds_the_pump_rather_than_losing_a_sequence() {
    let (tx, mut inbox) = mpsc::channel::<SequencedMessage>(2);
    let deliveries: Vec<Result<Delivery, ReadError>> =
        (0..5).map(|sequence| Ok(delivery(sequence))).collect();
    let mut pumping = tokio::spawn(pump(tokio_stream::iter(deliveries), tx));

    // The inbox holds two. The pump must still be running, because three have nowhere to go.
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!pumping.is_finished(), "the pump ran past a full inbox");

    // Drain, and every sequence arrives in order, none lost.
    let mut seen = Vec::new();
    while seen.len() < 5 {
        seen.push(inbox.recv().await.expect("the pump is still sending").sequence);
    }
    assert_eq!(seen, vec![0, 1, 2, 3, 4]);
    (&mut pumping).await.unwrap().unwrap();
}

/// A read error ends the pump and reaches its caller, which is what stops the synchronizer.
#[tokio::test]
async fn a_read_error_ends_the_pump_and_is_returned() {
    let (tx, _inbox) = mpsc::channel::<SequencedMessage>(8);
    let deliveries: Vec<Result<Delivery, ReadError>> =
        vec![Ok(delivery(0)), Err(ReadError::Unreadable { last: "no rpc".into() })];
    let e = pump(tokio_stream::iter(deliveries), tx).await.unwrap_err();
    assert!(matches!(e, ReadError::Unreadable { .. }), "{e}");
}

fn delivery(sequence: u64) -> Delivery {
    Delivery {
        message: SequencedMessage { sequence, sender: "alice".into(), envelopes: vec![],
            domain: "default".into(), nullifiers: vec![], release: None,
            record_time: 0 },
        cursor: Some(format!("sig{sequence}")), root: None,
    }
}
