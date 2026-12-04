use altcanton_proto::{Envelope, SequencedMessage};
use altcanton_sync::SequencerHandle;

// Criterion 2: monotonic, gap-free; Submit's returned seq == the delivered seq.
#[tokio::test]
async fn monotonic_gap_free_and_delivered_equals_assigned() {
    let h = SequencerHandle::spawn(64);
    let mut rx = h.subscribe("a".into()).await;

    let mut assigned = Vec::new();
    for i in 0..5u8 {
        assigned.push(h.submit("a".into(), vec![Envelope::broadcast(vec![i])]).await.unwrap());
    }
    assert_eq!(assigned, vec![0, 1, 2, 3, 4]);

    let mut delivered = Vec::new();
    for _ in 0..5 {
        delivered.push(rx.recv().await.unwrap());
    }
    assert_eq!(
        delivered.iter().map(|m| m.sequence).collect::<Vec<_>>(),
        assigned
    );
    assert_eq!(delivered[3].envelopes[0].payload, vec![3]);
}

// Criteria 1 + 3: two subscribers observe the identical total order (agreement),
// and both receive every message (broadcast), under concurrent submits.
#[tokio::test]
async fn two_subscribers_agree_on_total_order() {
    let h = SequencerHandle::spawn(64);
    let mut a = h.subscribe("a".into()).await;
    let mut b = h.subscribe("b".into()).await;

    // Concurrent submits: which lands lower is nondeterministic, but the order
    // chosen must be identical for both subscribers (agreement, not a fixed order).
    let mut tasks = Vec::new();
    for i in 0..10u8 {
        let h = h.clone();
        tasks.push(tokio::spawn(async move {
            h.submit(format!("s{i}"), vec![Envelope::broadcast(vec![i])]).await.unwrap()
        }));
    }
    for t in tasks {
        t.await.unwrap();
    }

    let mut va = Vec::new();
    let mut vb = Vec::new();
    for _ in 0..10 {
        va.push(a.recv().await.unwrap());
    }
    for _ in 0..10 {
        vb.push(b.recv().await.unwrap());
    }

    let key = |m: &SequencedMessage| {
        (m.sequence, m.sender.clone(), m.envelopes.iter().map(|e| e.payload.clone()).collect::<Vec<_>>())
    };
    assert_eq!(
        va.iter().map(key).collect::<Vec<_>>(),
        vb.iter().map(key).collect::<Vec<_>>(),
        "both subscribers must observe the identical total order"
    );
    // Gap-free global order: delivered in sequence order, seqs are exactly 0..10.
    assert_eq!(
        va.iter().map(|m| m.sequence).collect::<Vec<_>>(),
        (0..10).collect::<Vec<u64>>()
    );
}

// Criterion 4: a subscriber that stops reading is dropped once its bounded
// channel fills; it does not stall sequencing or delivery to others.
#[tokio::test]
async fn slow_subscriber_dropped_others_proceed() {
    let h = SequencerHandle::spawn(2); // tiny per-subscriber capacity
    let mut slow = h.subscribe("slow".into()).await; // never drained in the loop
    let mut fast = h.subscribe("fast".into()).await;

    // Interleave submit + drain-fast on one task: fast never accumulates (stays
    // subscribed); slow fills its 2 slots then is dropped. Fully deterministic
    // because submit().await returns only after the actor has fanned out.
    for i in 0..10u8 {
        let seq = h.submit("x".into(), vec![Envelope::broadcast(vec![i])]).await.unwrap(); // must not hang
        assert_eq!(seq, i as u64);
        let m = fast.recv().await.unwrap();
        assert_eq!(m.sequence, i as u64);
    }

    // slow filled at 2 (seq 0,1) then was dropped -> at most 2 buffered.
    let mut n = 0;
    while slow.try_recv().is_ok() {
        n += 1;
    }
    assert_eq!(n, 2, "slow subscriber should hold its 2 buffered msgs then have been dropped");
}

// Spec 7.1: the sequencer assigns one sequence to the whole batch. A
// confirmation request must be one atomic sequenced event, or two recipients
// could see its parts in different orders.
#[tokio::test]
async fn one_sequence_covers_a_whole_batch() {
    let h = SequencerHandle::spawn(64);
    let mut a = h.subscribe("a".into()).await;

    let seq = h
        .submit("s".into(), vec![
            Envelope::to(vec!["a".into()], vec![1]),
            Envelope::to(vec!["a".into()], vec![2]),
        ])
        .await.unwrap();

    let m = a.recv().await.unwrap();
    assert_eq!(m.sequence, seq);
    assert_eq!(
        m.envelopes.iter().map(|e| e.payload.clone()).collect::<Vec<_>>(),
        vec![vec![1], vec![2]],
        "one batch is one sequenced event, carrying both envelopes"
    );
}

// Spec 7.1: a subscriber receives only its own envelopes. This is the addressing
// that issue #56's privacy test will stand on, once PR B sends a real view.
#[tokio::test]
async fn a_subscriber_receives_only_the_envelopes_addressed_to_it() {
    let h = SequencerHandle::spawn(64);
    let mut a = h.subscribe("a".into()).await;
    let mut b = h.subscribe("b".into()).await;

    h.submit("s".into(), vec![
        Envelope::to(vec!["a".into()], vec![0xaa]),
        Envelope::to(vec!["b".into()], vec![0xbb]),
    ])
    .await.unwrap();

    let ma = a.recv().await.unwrap();
    let mb = b.recv().await.unwrap();
    assert_eq!(ma.envelopes.len(), 1);
    assert_eq!(ma.envelopes[0].payload, vec![0xaa]);
    assert_eq!(mb.envelopes.len(), 1);
    assert_eq!(mb.envelopes[0].payload, vec![0xbb]);
}

// Spec 7.1 and 19 point 1: delivering the sequence anyway is what keeps
// `check_watermark` meaning what it means. A subscriber addressed nothing must
// still see the sequence, or its next real delivery reads as an unrecoverable
// gap.
//
// Bounded, because the failure mode is a hang. An actor that skips a subscriber
// with nothing addressed to it sends `b` no message at all, and a bare
// `b.recv().await` would then wait for ever and block the suite instead of
// reporting. `sequencer_events.rs:98-100` records the same rule for the same
// reason.
#[tokio::test]
async fn a_subscriber_addressed_nothing_still_receives_the_sequence() {
    let h = SequencerHandle::spawn(64);
    let mut b = h.subscribe("b".into()).await;

    let seq = h
        .submit("s".into(), vec![Envelope::to(vec!["a".into()], vec![0xaa])])
        .await.unwrap();

    let m = tokio::time::timeout(std::time::Duration::from_secs(5), b.recv())
        .await
        .expect("a subscriber addressed nothing must still be delivered the sequence")
        .unwrap();
    assert_eq!(m.sequence, seq);
    assert!(m.envelopes.is_empty(), "delivered, carrying nothing");
}

// Spec 7.1's one documented special case. 3a's messages are broadcasts.
#[tokio::test]
async fn an_empty_recipient_list_reaches_every_subscriber() {
    let h = SequencerHandle::spawn(64);
    let mut a = h.subscribe("a".into()).await;
    let mut b = h.subscribe("b".into()).await;

    h.submit("s".into(), vec![Envelope::broadcast(vec![7])]).await.unwrap();

    for rx in [&mut a, &mut b] {
        let m = rx.recv().await.unwrap();
        assert_eq!(m.envelopes.len(), 1);
        assert_eq!(m.envelopes[0].payload, vec![7]);
    }
}

/// **An error, not a panic, once the actor is gone.** The mediator orders its
/// verdicts through this call and stops on a failure, which it can do only if the
/// failure is a value.
///
/// The actor is spawned on a runtime that is then dropped, which drops the task
/// and the receiver the handle sends to. A runtime cannot be dropped from inside
/// async code, so this is a plain `#[test]` that builds its own two.
#[test]
fn a_submit_to_a_stopped_sequencer_is_an_error() {
    let doomed = tokio::runtime::Runtime::new().unwrap();
    let h = doomed.block_on(async { SequencerHandle::spawn(8) });
    drop(doomed);
    let rt = tokio::runtime::Runtime::new().unwrap();

    let result = rt.block_on(h.submit("s".into(), vec![Envelope::broadcast(vec![1])]));

    assert!(
        matches!(result, Err(altcanton_chain::OrderError::SequencerStopped)),
        "{result:?}"
    );
}

/// The trait forwards to the handle. Two calls, so an implementation answering a
/// constant cannot pass, and a generic function, so the call cannot reach the
/// inherent method instead.
#[tokio::test]
async fn the_handle_orders_through_the_orderer_trait() {
    async fn order_twice<O: altcanton_chain::Orderer>(o: &O) -> (u64, u64) {
        let a = o.submit("s".into(), vec![Envelope::broadcast(vec![1])]).await.unwrap();
        let b = o.submit("s".into(), vec![Envelope::broadcast(vec![2])]).await.unwrap();
        (a, b)
    }
    let h = SequencerHandle::spawn(8);
    let mut rx = h.subscribe("a".into()).await;

    assert_eq!(order_twice(&h).await, (0, 1));
    assert_eq!(rx.recv().await.unwrap().envelopes[0].payload, vec![1]);
    assert_eq!(rx.recv().await.unwrap().envelopes[0].payload, vec![2]);
}

/// The ledger time design's L1: every message carries a record time, every subscriber sees the
/// same one for a sequence, each is strictly later than the last, and it is this machine's clock.
#[tokio::test]
async fn every_subscriber_sees_one_strictly_increasing_record_time_per_sequence() {
    let now = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_micros() as i64;
    let h = SequencerHandle::spawn(256);
    let mut a = h.subscribe("a".into()).await;
    let mut b = h.subscribe("b".into()).await;
    let before = now();
    for i in 0..100u8 {
        h.submit("a".into(), vec![Envelope::broadcast(vec![i])]).await.unwrap();
    }
    let after = now();
    let mut times = Vec::new();
    for _ in 0..100 {
        let (ma, mb) = (a.recv().await.unwrap(), b.recv().await.unwrap());
        assert_eq!((ma.sequence, ma.record_time), (mb.sequence, mb.record_time));
        times.push(ma.record_time);
    }
    assert!(times.windows(2).all(|w| w[0] < w[1]), "{times:?}");
    // Stamped while the submits ran, allowing the clamp's microsecond per message.
    assert!(times[0] >= before && times[99] <= after + 100, "{before} {times:?} {after}");
}
