//! Issue #401's measurement: what reading a contract's place off its reassignment halves,
//! rather than off fields on `created`, costs the two reads that ask where contracts sit:
//! the snapshot the validator reads (`snapshot_for`) and the ACS commitment's contracts on
//! a domain (`commitment::active_contracts`).
//!
//! Ignored, because it measures rather than checks. Run it with
//! `cargo test --release -p altcanton-view --test reassign_cost -- --ignored --nocapture`.
//! The store holds both shapes, the halves and piece 2c's fields on `created`, so the same
//! test runs before and after the change.

use altcanton_model::{ContractId, DomainId};
use altcanton_store::testing::TestServer;
use altcanton_view::ParticipantStore;
use std::time::Instant;

const CONTRACTS: usize = 10_000;
/// Every tenth contract moved to `b`; every hundredth is in transit back to `a`.
const MOVED_EVERY: usize = 10;
const IN_TRANSIT_EVERY: usize = 100;
const RUNS: usize = 5;

#[tokio::test]
#[ignore]
async fn the_cost_of_reading_moves_off_their_halves() {
    let server = TestServer::start().await;
    let store = ParticipantStore::connect("p1", &server.database("store").await).await.unwrap();
    store.bootstrap().await.unwrap();
    let seed = format!(
        "CREATE party:alice SET party_id = 'alice'; \
         LET $rid = <bytes> 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa'; \
         FOR $i IN 0..{CONTRACTS} {{ \
           LET $id = 'c' + <string> (100000 + $i); \
           LET $c = type::record('created', $id); \
           CREATE $c SET contract_id = $id, template_name = 'T', domain = 'a'; \
           RELATE $c->signatory->party:alice; \
           IF $i % {MOVED_EVERY} = 0 {{ \
             LET $u = type::record('reassignment', ['a', $i]); \
             LET $s = type::record('reassignment', ['b', $i]); \
             CREATE $u SET request_seq = $i, reassignment_id = $rid, kind = 'unassign', counter = 1, source = 'a', target = 'b', contract_id = $id, ledger_offset = 2 * $i; \
             CREATE $s SET kind = 'assign', counter = 1, source = 'a', target = 'b', contract_id = $id, ledger_offset = 2 * $i + 1; \
             RELATE $u->unassigns->$c; RELATE $s->assigns->$c; \
             UPDATE $c SET domain = 'b', reassignment_counter = 1; \
           }}; \
           IF $i % {IN_TRANSIT_EVERY} = 0 {{ \
             LET $v = type::record('reassignment', ['b', $i + 1]); \
             CREATE $v SET request_seq = $i, reassignment_id = $rid, kind = 'unassign', counter = 2, source = 'b', target = 'a', contract_id = $id, ledger_offset = 2 * $i + 100000; \
             RELATE $v->unassigns->$c; \
             UPDATE $c SET reassigned_to = 'a', reassignment_counter = 2; \
           }}; \
         }};");
    let mut r = store.inner.db.query(seed).await.unwrap();
    assert!(r.take_errors().is_empty());

    let ids: Vec<ContractId> = (0..100).map(|i| ContractId(format!("c{}", 100000 + i * 37))).collect();
    let mut snap = Vec::new();
    for _ in 0..RUNS {
        let t = Instant::now();
        store.inner.snapshot_for(&ids).await.unwrap();
        snap.push(t.elapsed().as_secs_f64() * 1e3);
    }
    let mut acs = Vec::new();
    let (mut on_a, mut on_b) = (0, 0);
    for _ in 0..RUNS {
        let t = Instant::now();
        on_a = altcanton_view::commitment::active_contracts(&store, &DomainId::new("a").unwrap(), None)
            .await.unwrap().len();
        on_b = altcanton_view::commitment::active_contracts(&store, &DomainId::new("b").unwrap(), None)
            .await.unwrap().len();
        acs.push(t.elapsed().as_secs_f64() * 1e3 / 2.0);
    }
    // The state both shapes describe: 9,000 never moved, 900 on `b`, 100 in transit.
    assert_eq!((on_a, on_b), (9_000, 900));
    // The start-up pass's listing, paged 10 at a time as `auto_assign` pages it.
    let mut transit = Vec::new();
    let mut listed = 0;
    for _ in 0..RUNS {
        let t = Instant::now();
        let (mut after, mut n) = (None, 0);
        loop {
            let page = altcanton_view::in_transit(&store, after.as_ref(), 10).await.unwrap();
            n += page.found.len();
            match page.next { Some(c) => after = Some(c), None => break }
        }
        listed = n;
        transit.push(t.elapsed().as_secs_f64() * 1e3);
    }
    assert_eq!(listed, CONTRACTS / IN_TRANSIT_EVERY);
    let median = |v: &mut Vec<f64>| { v.sort_by(|a, b| a.total_cmp(b)); v[v.len() / 2] };
    println!("snapshot_for, 100 ids: median {:.2} ms over {RUNS}", median(&mut snap));
    println!("commitment active_contracts, one domain of {CONTRACTS}: median {:.1} ms over {RUNS}",
        median(&mut acs));
    println!("in_transit, every page of 10: median {:.1} ms over {RUNS}", median(&mut transit));
}
