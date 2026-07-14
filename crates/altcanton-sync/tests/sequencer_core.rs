use altcanton_proto::SequencedMessage;
use altcanton_sync::SequencerHandle;

// Criterion 2: monotonic, gap-free; Submit's returned seq == the delivered seq.
#[tokio::test]
async fn monotonic_gap_free_and_delivered_equals_assigned() {
    let h = SequencerHandle::spawn(64);
    let mut rx = h.subscribe("a".into()).await;

    let mut assigned = Vec::new();
    for i in 0..5u8 {
        assigned.push(h.submit("a".into(), vec![i]).await);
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
    assert_eq!(delivered[3].payload, vec![3]);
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
        tasks.push(tokio::spawn(async move { h.submit(format!("s{i}"), vec![i]).await }));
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

    let key = |m: &SequencedMessage| (m.sequence, m.sender.clone(), m.payload.clone());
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
        let seq = h.submit("x".into(), vec![i]).await; // must not hang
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
