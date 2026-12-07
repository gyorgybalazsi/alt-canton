//! Issue #128, R4: the relay's prune point (§5.2 and §5.4 of the design), as a pure function.
//!
//! **Every fixture value differs from what a dropped term produces**: no member's `next` equals
//! another's, no admission is 0 unless a test says why, and the record times are not all equal.

use altcanton_sync::relay::{prune_point, PrunePoint, PruneView, Retention};
use std::collections::BTreeMap;
use std::time::Duration;

const SECOND: i64 = 1_000_000;

fn spans(v: &[(&str, u64, Option<u64>)]) -> BTreeMap<String, (u64, Option<u64>)> {
    v.iter().map(|(id, a, r)| (id.to_string(), (*a, *r))).collect()
}

fn acks(v: &[(&str, u64)]) -> BTreeMap<String, u64> { v.iter().map(|(id, n)| (id.to_string(), *n)).collect() }

/// One sequence a second, from 1000 s: sequence `i` stamped `1000 + i` seconds.
fn times(n: usize) -> Vec<i64> { (0..n as i64).map(|i| (1_000 + i) * SECOND).collect() }

/// A retention that never forces anything in these fixtures.
fn long() -> Retention { Retention { period: Duration::from_secs(1_000_000), min_sequences: 0 } }

/// `caught_up` sets the live head at start to what was read, or one past it.
fn point(spans: &BTreeMap<String, (u64, Option<u64>)>, acks: &BTreeMap<String, u64>, times: &[i64],
    caught_up: bool, retention: Retention) -> PrunePoint
{
    let read = times.len() as u64;
    let live_head = if caught_up { read } else { read + 1 };
    prune_point(&PruneView { spans, acks, mediator: "mediator", record_times: times, folded: u64::MAX, live_head },
        retention)
}

/// **The earliest acknowledgement holds the point**, and the mediator counts at the reader's
/// position, never at an acknowledgement it does not send.
#[test]
fn the_earliest_acknowledgement_holds_the_prune_point() {
    let s = spans(&[("mediator", 0, None), ("p1", 0, None), ("p2", 0, None)]);
    let t = times(40);
    assert_eq!(point(&s, &acks(&[("p1", 30), ("p2", 12)]), &t, true, long()).point, 12);
    assert_eq!(point(&s, &acks(&[("p1", 30), ("p2", 35), ("mediator", 2)]), &t, true, long()).point, 30,
        "the mediator's stored value is ignored");
    // A member with no acknowledgement since genesis holds everything.
    assert_eq!(point(&s, &acks(&[("p1", 30)]), &t, true, long()).point, 0);
}

/// **A member admitted late does not hold the point back below its admission**: it has no leaf
/// in an earlier batch. Admitted again, it counts from the later of its acknowledgement and its
/// readmission.
#[test]
fn a_member_admitted_late_holds_nothing_back_below_its_admission() {
    let t = times(40);
    let a = acks(&[("p1", 30)]);
    assert_eq!(point(&spans(&[("p1", 0, None), ("p3", 25, None)]), &a, &t, true, long()).point, 25);
    assert_eq!(point(&spans(&[("p1", 0, None), ("p3", 25, None)]), &acks(&[("p1", 30), ("p3", 27)]), &t, true,
        long()).point, 27);
    assert_eq!(point(&spans(&[("p1", 0, None), ("p3", 28, None)]), &acks(&[("p1", 30), ("p3", 9)]), &t, true,
        long()).point, 28, "readmitted at 28 after an acknowledgement of 9");
}

/// **A removed member holds the point until its `next` reaches its removal**, because a batch
/// built at an older topology may still carry its leaf; after that it stops counting.
#[test]
fn a_removed_member_holds_the_point_until_it_reads_past_its_removal() {
    let t = times(40);
    let s = spans(&[("p1", 0, None), ("p2", 0, Some(20))]);
    assert_eq!(point(&s, &acks(&[("p1", 30), ("p2", 7)]), &t, true, long()).point, 7);
    assert_eq!(point(&s, &acks(&[("p1", 30), ("p2", 19)]), &t, true, long()).point, 19);
    assert_eq!(point(&s, &acks(&[("p1", 30), ("p2", 20)]), &t, true, long()).point, 30);
}

/// **The point never passes what the reader has delivered**, whatever a member acknowledges.
#[test]
fn the_point_never_passes_the_readers_position() {
    let s = spans(&[("mediator", 0, None), ("p1", 0, None)]);
    assert_eq!(point(&s, &acks(&[("p1", 500)]), &times(40), true, long()).point, 40);
    assert_eq!(point(&spans(&[]), &acks(&[]), &times(40), true, long()).point, 40, "nobody to wait for");
}

/// **The retention period forces the point to the first sequence stamped at or after the latest
/// time less the period.** Sequence 9 is stamped exactly at the bound, so it stays.
#[test]
fn the_retention_period_forces_the_point_to_the_first_young_sequence() {
    let s = spans(&[("p1", 0, None)]);
    let t = times(40); // the latest is sequence 39, at 1039 s
    let r = Retention { period: Duration::from_secs(30), min_sequences: 0 };
    let p = point(&s, &acks(&[]), &t, true, r);
    assert_eq!((p.point, p.acknowledged, p.forced), (9, 0, 9));
    // An acknowledgement past it still wins.
    assert_eq!(point(&s, &acks(&[("p1", 33)]), &t, true, r).point, 33);
}

/// **Record time that stands still forces nothing more**: an idle domain's latest stamp is old,
/// and so is everything else, by the same amount.
#[test]
fn record_time_that_does_not_move_does_not_move_the_forced_point() {
    let s = spans(&[("p1", 0, None)]);
    let r = Retention { period: Duration::from_secs(30), min_sequences: 0 };
    let t = times(40);
    let before = point(&s, &acks(&[]), &t, true, r);
    let mut idle = t.clone();
    idle.extend([1_039 * SECOND; 5]);
    let after = point(&s, &acks(&[]), &idle, true, r);
    assert_eq!((before.forced, after.forced), (9, 9));
}

/// **After a jump in record time, the last `min_sequences` stay**: a domain-wide outage would
/// otherwise force past every member still catching up.
#[test]
fn after_a_jump_in_record_time_the_last_min_sequences_stay() {
    let s = spans(&[("p1", 0, None)]);
    let mut t = times(40);
    t.push(100_000 * SECOND); // sequence 40, long after the outage
    let period = Duration::from_secs(30);
    assert_eq!(point(&s, &acks(&[]), &t, true, Retention { period, min_sequences: 0 }).forced, 40);
    assert_eq!(point(&s, &acks(&[]), &t, true, Retention { period, min_sequences: 15 }).forced, 26);
    assert_eq!(point(&s, &acks(&[]), &t, true, Retention { period, min_sequences: 1_000 }).forced, 0);
}

/// **Nothing is forced until the reader has caught up with the head it read at start**, so a
/// restart alone, reading from genesis, forces nothing.
#[test]
fn nothing_is_forced_before_the_reader_catches_up() {
    let s = spans(&[("p1", 0, None)]);
    let r = Retention { period: Duration::from_secs(30), min_sequences: 0 };
    assert_eq!(point(&s, &acks(&[]), &times(40), false, r), PrunePoint { point: 0, acknowledged: 0, forced: 0 });
    assert_eq!(point(&s, &acks(&[]), &[], true, r).point, 0);
}

/// **The point never passes what the topology has folded.** The reader runs ahead of the
/// mediator by up to its inbox, and a member admitted in that gap is not in the spans yet, so the
/// acknowledgements of the members it does know must not carry the point past it.
#[test]
fn the_point_never_passes_what_the_topology_has_folded() {
    let s = spans(&[("mediator", 0, None), ("p1", 0, None)]);
    let t = times(40);
    let none = BTreeMap::new();
    let view = |folded| PruneView { spans: &s, acks: &none, mediator: "mediator", record_times: &t,
        folded, live_head: 0 };
    let a = acks(&[("p1", 35)]);
    let with = |folded| prune_point(&PruneView { acks: &a, ..view(folded) }, long()).point;
    assert_eq!(with(u64::MAX), 35);
    assert_eq!(with(20), 20);
    let forced = Retention { period: Duration::from_secs(1), min_sequences: 0 };
    assert_eq!(prune_point(&view(20), forced).point, 20, "nor does the retention period force past it");
}

/// **Nothing is forced until the reader has delivered as many sequences as the counter held at
/// start**, and the first sequence it may is exactly that many.
#[test]
fn forcing_starts_exactly_at_the_live_head_read_at_start() {
    let s = spans(&[("p1", 0, None)]);
    let t = times(40);
    let r = Retention { period: Duration::from_secs(30), min_sequences: 0 };
    let at = |live_head| prune_point(&PruneView { spans: &s, acks: &BTreeMap::new(), mediator: "mediator",
        record_times: &t, folded: u64::MAX, live_head }, r).forced;
    assert_eq!((at(39), at(40), at(41)), (9, 9, 0));
}
