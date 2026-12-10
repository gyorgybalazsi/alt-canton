//! #315 P1's measurement (R7): what one delivery, one batch attribution and one allocation cost
//! the topology at 10⁵ and 10⁶ parties. `cargo run --release -p altcanton-model --example
//! topology_scale -- 100000 1000000`. Every number is a mean over its runs, in microseconds.
//!
//! The domain has 100 keyed members. Every party is a single-host local party under its host's
//! key, as `AllocateParty` makes one (R3), spread over `m0` to `m98`; `light` hosts ten. A
//! delivery reads `parties_of` and `confirming_parties_of` for one member, so the light member
//! shows the cost of the parties it does not host, and a heavy one the cost of its own.

use altcanton_model::schema::Version;
use altcanton_model::topology::{Mapping, Op, Topology, TopologyTransaction};
use altcanton_model::{PackageId, PartyId, PublicKey, SourceId};
use std::time::Instant;

const MEMBERS: usize = 99;

fn key(i: usize) -> PublicKey {
    let mut b = [0u8; 32];
    b[..8].copy_from_slice(&(i as u64 + 1).to_be_bytes());
    PublicKey::ed25519(b)
}

fn member_id(i: usize) -> String { if i == MEMBERS { "light".into() } else { format!("m{i}") } }

fn hosting(party: PartyId, host: &str) -> TopologyTransaction {
    TopologyTransaction { op: Op::Replace, serial: 1, mapping: Mapping::single_host(party, host) }
}

/// One allocation as a participant's fold runs it: the consent, then the fold.
fn allocate(t: &mut Topology, seq: u64, tx: TopologyTransaction) {
    t.consent(&tx).expect("consent");
    t.fold(seq, tx).expect("fold");
}

fn mean_us(runs: u32, mut f: impl FnMut()) -> f64 {
    let start = Instant::now();
    for _ in 0..runs { f(); }
    start.elapsed().as_secs_f64() * 1e6 / runs as f64
}

fn main() {
    let sizes: Vec<usize> = std::env::args().skip(1).map(|a| a.parse().expect("a party count")).collect();
    let sizes = if sizes.is_empty() { vec![100_000, 1_000_000] } else { sizes };
    for n in sizes {
        let mut t = Topology::genesis();
        let mut seq = 0u64;
        for i in 0..=MEMBERS {
            let tx = TopologyTransaction { op: Op::Replace, serial: 1,
                mapping: Mapping::Member { id: member_id(i), key: Some(key(i)) } };
            allocate(&mut t, seq, tx);
            seq += 1;
        }
        for j in 0..10 {
            allocate(&mut t, seq, hosting(PartyId::with_fingerprint(&format!("l{j}"), &key(MEMBERS)), "light"));
            seq += 1;
        }
        let build = Instant::now();
        let tail = 1000.min(n);
        let mut tail_us = 0.0;
        for j in 0..n {
            let host = j % MEMBERS;
            let tx = hosting(PartyId::with_fingerprint(&format!("p{j}"), &key(host)), &member_id(host));
            if j + tail >= n {
                let s = Instant::now();
                allocate(&mut t, seq, tx);
                tail_us += s.elapsed().as_secs_f64() * 1e6;
            } else {
                allocate(&mut t, seq, tx);
            }
            seq += 1;
        }
        let build_s = build.elapsed().as_secs_f64();
        let at = seq;
        let light = mean_us(20, || {
            std::hint::black_box(t.parties_of("light", at));
            std::hint::black_box(t.confirming_parties_of("light", at));
        });
        let heavy = mean_us(5, || {
            std::hint::black_box(t.parties_of("m0", at));
            std::hint::black_box(t.confirming_parties_of("m0", at));
        });
        let members = mean_us(20, || { std::hint::black_box(t.members(at)); });
        // A vetting and a member admission, each folded into its own copy so every run sees the
        // same state. Only the fold is timed; the copy is timed apart, as the admin call's dry
        // run paid it before P1.
        let copy = mean_us(3, || { std::hint::black_box(t.clone()); });
        let once = |tx: &TopologyTransaction| -> f64 {
            let mut total = 0.0;
            for _ in 0..3 {
                let mut c = t.clone();
                let s = Instant::now();
                allocate(&mut c, at, tx.clone());
                total += s.elapsed().as_secs_f64() * 1e6;
            }
            total / 3.0
        };
        let vet = once(&TopologyTransaction { op: Op::Replace, serial: 1, mapping: Mapping::VettedPackage {
            participant: "m1".into(), module: "counter".into(), package: PackageId([7; 32]),
            version: Version::parse("1.0.0").unwrap(), source: SourceId([9; 32]) } });
        let admit = once(&TopologyTransaction { op: Op::Replace, serial: 1,
            mapping: Mapping::Member { id: "late".into(), key: Some(key(MEMBERS + 1)) } });
        println!("parties {n}: built in {build_s:.1} s; one allocation (consent + fold, last {tail}) {:.1} µs; \
                  delivery on a member with 10 parties {light:.1} µs; delivery on a member with {} parties {heavy:.0} µs; \
                  members(seq) {members:.1} µs; a vetting {vet:.1} µs; a member admission {admit:.1} µs; \
                  one clone of the topology {copy:.0} µs",
            tail_us / tail as f64, n / MEMBERS);
    }
}
