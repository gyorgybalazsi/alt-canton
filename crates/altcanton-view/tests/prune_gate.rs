//! #254 P1, the pruning gate (design section 4), over a store written by hand. Needs the
//! `surreal` program.
//!
//! Every fixture stamps its updates 100 µs apart from 50, so offset `u` on one domain is
//! stamped `(u - 1) * 100 + 50`, and a threshold between two stamps picks exactly one
//! offset. A bound that is not under test is kept out of the way: the ledger time
//! tolerance is 1 µs, so that bound reaches only the last update.

use altcanton_model::transaction::{Action, Create};
use altcanton_model::{fm, CodeRef, ContractId, DomainId, NonEmpty, PartyId};
use altcanton_store::script::{int, string, Script};
use altcanton_store::testing::TestServer;
use altcanton_validation::commitment::{Period, PeriodState, SafeToPrune};
use altcanton_validation::Hash;
use altcanton_view::commitment::{save_commitments, CommitmentWrite};
use altcanton_view::prune::{self, Bound, DomainGate, GateParams, Refusal};
use altcanton_view::{apply_views_with, ApplyMeta, ApplyOutcome, ParticipantStore};
use std::collections::BTreeMap;

fn p(s: &str) -> PartyId { PartyId(s.into()) }
fn dom(s: &str) -> DomainId { DomainId::new(s).unwrap() }

fn create(cid: &str) -> Action {
    Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0,
        package: altcanton_model::PackageId([7; 32]), contract_id: ContractId(cid.into()),
        code_ref: CodeRef::new("m", "T"), signatories: NonEmpty::one(p("alice")), observers: vec![],
        arguments: fm! {"v" => 1i64} })
}

/// Applies one create as sequence `seq` on `domain`, stamped `record_time`, and returns its
/// participant offset.
async fn apply(store: &ParticipantStore, domain: &DomainId, seq: u64, record_time: i64) -> i64 {
    let top = create(&format!("{domain}-{seq}"));
    let mut meta = ApplyMeta { ledger_time: Some(0), hosted: Some([p("alice")].into()), ..Default::default() };
    meta.push_top(&top, vec![None], vec![]);
    let (outcome, offset) = apply_views_with(store, domain, seq, Hash([seq as u8; 32]),
        altcanton_view::Evidence::request(altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([7; 32]), [7; 64])),
        &[p("alice")], vec![top], 0, None, Some(record_time), meta).await.unwrap();
    assert!(matches!(outcome, ApplyOutcome::Applied), "{outcome:?}");
    offset.unwrap()
}

async fn store(server: &TestServer, name: &str) -> ParticipantStore {
    let store = ParticipantStore::connect("alice-node", &server.database(name).await).await.unwrap();
    store.bootstrap().await.unwrap();
    store
}

/// `n` updates on `domain`, sequences 0.., stamped 50, 150, ...
async fn history(store: &ParticipantStore, domain: &DomainId, n: u64) {
    for seq in 0..n {
        apply(store, domain, seq, seq as i64 * 100 + 50).await;
    }
}

fn period(from: i64, to: i64, state: PeriodState) -> Period {
    Period { from_exclusive: from, to_inclusive: to, digest: Hash([1; 32]), state }
}

/// Saves `domain`'s last checkpoint and the periods of each peer named, as the apply
/// worker's save does: in one script.
async fn commitments(store: &ParticipantStore, domain: &DomainId, e_prev: i64, periods: &[(&str, Vec<Period>)]) {
    let w = CommitmentWrite { through_seq: 0, e_prev: Some(e_prev),
        periods: periods.iter().map(|(peer, ps)| (peer.to_string(), ps.as_slice())).collect(),
        ..Default::default() };
    save_commitments(&store.inner, domain, &w).await.unwrap();
}

fn params(tolerances: &[(&DomainId, i64)]) -> GateParams {
    GateParams { accepted: SafeToPrune::Match, dedup_cutoff: 0,
        tolerances: tolerances.iter().map(|(d, t)| ((*d).clone(), *t)).collect() }
}

fn first_unsafe(g: &prune::Gate, d: &DomainId) -> Option<(i64, Bound)> {
    g.domains.iter().find(|x| &x.domain == d).expect("the domain is gated").first_unsafe
}

/// Design section 4.2 (1): with no period outstanding, the clean time is the last
/// checkpoint `e_prev`, and the first unsafe update is the first stamped at or after it,
/// **including one stamped exactly on it**. An outstanding period lowers it to the period's
/// start; the no-wait list and the safe states lift it again.
#[tokio::test]
async fn the_commitment_bound_stops_at_the_first_update_at_or_after_the_clean_time() {
    let server = TestServer::start().await;
    let s = store(&server, "acs").await;
    let d = DomainId::default_domain();
    history(&s, &d, 6).await; // offsets 1..=6 stamped 50..=550
    // Offset 4 is stamped 350: e_prev = 350 makes it the first unsafe one.
    commitments(&s, &d, 350, &[("p2", vec![period(0, 350, PeriodState::Matched)])]).await;
    let g = prune::gate(&s, &params(&[(&d, 1)])).await.unwrap();
    assert_eq!(first_unsafe(&g, &d), Some((4, Bound::AcsCommitments)));
    assert_eq!(g.largest_safe(), 3);
    assert_eq!(g.check(3), Ok(()));
    assert_eq!(g.check(4), Err(Refusal { domain: Some(d.clone()), bound: Bound::AcsCommitments, largest_safe: 3 }));

    // p3's outstanding (150, 350] lowers the clean time to 150: offset 2 (stamped 150) is
    // unsafe.
    commitments(&s, &d, 350, &[("p3", vec![period(0, 150, PeriodState::Matched),
        period(150, 350, PeriodState::Outstanding)])]).await;
    let g = prune::gate(&s, &params(&[(&d, 1)])).await.unwrap();
    assert_eq!(first_unsafe(&g, &d), Some((2, Bound::AcsCommitments)));
    // ALL accepts the outstanding period, MATCH_MISMATCH does not.
    let all = GateParams { accepted: SafeToPrune::All, ..params(&[(&d, 1)]) };
    assert_eq!(first_unsafe(&prune::gate(&s, &all).await.unwrap(), &d), Some((4, Bound::AcsCommitments)));
    let mm = GateParams { accepted: SafeToPrune::MatchMismatch, ..params(&[(&d, 1)]) };
    assert_eq!(first_unsafe(&prune::gate(&s, &mm).await.unwrap(), &d), Some((2, Bound::AcsCommitments)));
    // Mismatched instead: MATCH_MISMATCH now accepts it, MATCH still does not.
    commitments(&s, &d, 350, &[("p3", vec![period(0, 150, PeriodState::Matched),
        period(150, 350, PeriodState::Mismatched)])]).await;
    assert_eq!(first_unsafe(&prune::gate(&s, &mm).await.unwrap(), &d), Some((4, Bound::AcsCommitments)));
    assert_eq!(first_unsafe(&prune::gate(&s, &params(&[(&d, 1)])).await.unwrap(), &d),
        Some((2, Bound::AcsCommitments)));
    // p3 on the no-wait list never blocks; on another domain's list it still does.
    prune::set_no_wait(&s, &[dom("elsewhere")], &["p3".into()]).await.unwrap();
    assert_eq!(first_unsafe(&prune::gate(&s, &params(&[(&d, 1)])).await.unwrap(), &d),
        Some((2, Bound::AcsCommitments)));
    prune::set_no_wait(&s, std::slice::from_ref(&d), &["p3".into()]).await.unwrap();
    assert_eq!(first_unsafe(&prune::gate(&s, &params(&[(&d, 1)])).await.unwrap(), &d),
        Some((4, Bound::AcsCommitments)));
    prune::reset_no_wait(&s, std::slice::from_ref(&d), &["p3".into()]).await.unwrap();
    assert_eq!(first_unsafe(&prune::gate(&s, &params(&[(&d, 1)])).await.unwrap(), &d),
        Some((2, Bound::AcsCommitments)));
}

/// A domain with no checkpoint closed has nothing safe, and a prune past the ledger end
/// fails `after_ledger_end`.
#[tokio::test]
async fn no_checkpoint_blocks_the_domain_and_the_ledger_end_bounds_every_prune() {
    let server = TestServer::start().await;
    let s = store(&server, "none").await;
    let d = DomainId::default_domain();
    history(&s, &d, 3).await;
    let g = prune::gate(&s, &params(&[(&d, 1)])).await.unwrap();
    assert_eq!(g.ledger_end, 3);
    assert_eq!(first_unsafe(&g, &d), Some((1, Bound::AcsCommitments)));
    assert_eq!(g.largest_safe(), 0);
    assert_eq!(g.check(1), Err(Refusal { domain: Some(d.clone()), bound: Bound::AcsCommitments, largest_safe: 0 }));

    commitments(&s, &d, 10_000, &[]).await;
    let g = prune::gate(&s, &params(&[(&d, 1)])).await.unwrap();
    // The ledger time bound now sets the first unsafe offset: the last update, stamped 250.
    assert_eq!(first_unsafe(&g, &d), Some((3, Bound::LedgerTime)));
    assert_eq!(g.check(4), Err(Refusal { domain: None, bound: Bound::AfterLedgerEnd, largest_safe: 2 }));
    // An empty store has nothing to prune and nothing refused below its end of 0.
    let empty = store(&server, "empty").await;
    let g = prune::gate(&empty, &params(&[])).await.unwrap();
    assert_eq!((g.ledger_end, g.domains.clone(), g.largest_safe()), (0, Vec::<DomainGate>::new(), 0));
    assert_eq!(g.check(1).unwrap_err().bound, Bound::AfterLedgerEnd);
}

/// Design section 4.2 (3): an update stamped at or after the domain's latest record time
/// less twice its tolerance is unsafe, and a domain whose tolerance is unknown has nothing
/// safe.
#[tokio::test]
async fn the_ledger_time_bound_keeps_twice_the_tolerance() {
    let server = TestServer::start().await;
    let s = store(&server, "lt").await;
    let d = DomainId::default_domain();
    history(&s, &d, 6).await; // the latest record time is 550
    commitments(&s, &d, 10_000, &[]).await;
    // 550 - 2 * 100 = 350, offset 4's stamp: it is unsafe, offset 3 is not.
    let g = prune::gate(&s, &params(&[(&d, 100)])).await.unwrap();
    assert_eq!(first_unsafe(&g, &d), Some((4, Bound::LedgerTime)));
    // One microsecond more tolerance moves the threshold to 348, below offset 4's stamp,
    // so offset 4 is still the first; 101 more reaches offset 3.
    let g = prune::gate(&s, &params(&[(&d, 101)])).await.unwrap();
    assert_eq!(first_unsafe(&g, &d), Some((4, Bound::LedgerTime)));
    let g = prune::gate(&s, &params(&[(&d, 150)])).await.unwrap();
    assert_eq!(first_unsafe(&g, &d), Some((3, Bound::LedgerTime)));
    let g = prune::gate(&s, &params(&[])).await.unwrap();
    assert_eq!(first_unsafe(&g, &d), Some((1, Bound::LedgerTime)));
}

/// A reassignment is an update too: an assignment stamped past the clean time is unsafe
/// although no transaction there is (found by independent review: every other fixture
/// writes transactions only).
#[tokio::test]
async fn a_reassignment_past_the_clean_time_is_unsafe() {
    use altcanton_validation::reassignment::{reassignment_id, stakeholder_informees, ReassignmentEnvelope,
        ReassignmentKind, ReassignmentView};
    let server = TestServer::start().await;
    let s = store(&server, "reassign").await;
    let (a, b) = (dom("a"), dom("b"));
    assert_eq!(apply(&s, &b, 0, 50).await, 1);
    assert_eq!(apply(&s, &b, 1, 150).await, 2);
    let c = altcanton_validation::InputContract { salt: altcanton_model::Salt([3; 32]), created_at: 1,
        package: altcanton_model::PackageId([7; 32]), contract_id: ContractId("moved".into()),
        code_ref: CodeRef::new("m", "T"), signatories: vec![p("alice")], observers: vec![], arguments: fm! {"v" => 1i64} };
    let (informees, threshold) = stakeholder_informees(&c);
    let env = ReassignmentEnvelope { request_signature: altcanton_model::Signature::unsigned(),
        party_signatures: Vec::new(), submitter: p("alice"),
        view: ReassignmentView { seed: altcanton_model::Seed([2; 32]),
            kind: ReassignmentKind::Assign { unassignment_seq: 1,
                reassignment_id: reassignment_id(&a, &b, 1, &c.contract_id, 1) },
            contract: c, counter: 1, source: a.clone(), target: b.clone(), informees, threshold } };
    let (out, offset) = altcanton_view::apply_reassignment_with(&s, &b, 2, 2, Hash([9; 32]), &env, None,
        Some(250), None).await.unwrap();
    assert_eq!((out, offset), (ApplyOutcome::Applied, Some(3)));
    assert_eq!(apply(&s, &b, 3, 350).await, 4);
    // The clean time is 200: the assignment at 250 is the first update at or after it.
    commitments(&s, &b, 200, &[]).await;
    let g = prune::gate(&s, &params(&[(&b, 1)])).await.unwrap();
    assert_eq!(first_unsafe(&g, &b), Some((3, Bound::AcsCommitments)));
}

/// An update stored without a record time (a store written before the ledger time design's
/// T1) cannot be placed in time, so no threshold makes it safe.
#[tokio::test]
async fn an_update_without_a_record_time_is_never_safe() {
    let server = TestServer::start().await;
    let s = store(&server, "untimed").await;
    let d = DomainId::default_domain();
    apply(&s, &d, 0, 50).await;
    let top = create("untimed");
    let mut meta = ApplyMeta { ledger_time: Some(0), hosted: Some([p("alice")].into()), ..Default::default() };
    meta.push_top(&top, vec![None], vec![]);
    let (_, offset) = apply_views_with(&s, &d, 1, Hash([1; 32]),
        altcanton_view::Evidence::request(altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([7; 32]), [7; 64])),
        &[p("alice")], vec![top], 0, None, None, meta).await.unwrap();
    assert_eq!(offset, Some(2));
    apply(&s, &d, 2, 250).await;
    apply(&s, &d, 3, 350).await;
    // Both thresholds (300 and 348) fall on offset 4, stamped 350; the untimed update at
    // offset 2 comes first.
    commitments(&s, &d, 300, &[]).await;
    let g = prune::gate(&s, &params(&[(&d, 1)])).await.unwrap();
    assert_eq!(first_unsafe(&g, &d).map(|(u, _)| u), Some(2));
}

/// Design section 4.2 (2): an accepted deduplication record inside the window keeps the
/// transaction it links; one outside the window, or one not accepted, does not.
#[tokio::test]
async fn an_accepted_dedup_record_inside_the_window_keeps_its_transaction() {
    let server = TestServer::start().await;
    let s = store(&server, "dedup").await;
    let d = DomainId::default_domain();
    history(&s, &d, 6).await;
    commitments(&s, &d, 10_000, &[]).await;
    let mut sc = Script::transaction();
    let dv = sc.bind(string(d.as_str()));
    for (cmd, state, seq, at) in [("old", "accepted", 0i64, 100i64), ("pending", "pending", 1, 900),
        ("kept", "accepted", 2, 900), ("later", "accepted", 4, 900)]
    {
        let c = sc.bind(string(cmd));
        let st = sc.bind(string(state));
        let q = sc.bind(int(seq));
        let a = sc.bind(int(at));
        sc.stmt(format!("UPSERT type::record('dedup', [{c}, ['alice']]) SET state = {st}, domain = {dv}, \
            sequence = {q}, transaction = type::record('transaction', [{dv}, {q}]), at = {a} RETURN NONE"));
    }
    s.inner.run(sc).await.unwrap();
    // The window starts after 100: "old" is outside it; "kept" links sequence 2, offset 3.
    let g = prune::gate(&s, &GateParams { dedup_cutoff: 100, ..params(&[(&d, 1)]) }).await.unwrap();
    assert_eq!(first_unsafe(&g, &d), Some((3, Bound::Deduplication)));
    // With the window starting before 100, "old" (offset 1) is inside it.
    let g = prune::gate(&s, &GateParams { dedup_cutoff: 99, ..params(&[(&d, 1)]) }).await.unwrap();
    assert_eq!(first_unsafe(&g, &d), Some((1, Bound::Deduplication)));
    // With the window past every record, only the ledger time bound remains.
    let g = prune::gate(&s, &GateParams { dedup_cutoff: 900, ..params(&[(&d, 1)]) }).await.unwrap();
    assert_eq!(first_unsafe(&g, &d), Some((6, Bound::LedgerTime)));
}

/// Every domain with a watermark counts, configured or not: a second domain whose
/// checkpoint never closed refuses a prune that reaches its first update, and the refusal
/// names it, with the largest safe offset, which the gate then accepts.
#[tokio::test]
async fn every_domain_the_store_used_bounds_the_prune() {
    let server = TestServer::start().await;
    let s = store(&server, "two").await;
    let (a, b) = (dom("domain-a"), dom("domain-b"));
    assert_eq!(apply(&s, &a, 0, 50).await, 1);
    assert_eq!(apply(&s, &a, 1, 150).await, 2);
    // b's clock leads a's, so a's own bound is the earliest and this test isolates the checkpoint.
    assert_eq!(apply(&s, &b, 0, 400).await, 3);
    assert_eq!(apply(&s, &a, 2, 250).await, 4);
    assert_eq!(apply(&s, &a, 3, 350).await, 5);
    commitments(&s, &a, 10_000, &[]).await;
    let g = prune::gate(&s, &params(&[(&a, 1), (&b, 1)])).await.unwrap();
    assert_eq!(first_unsafe(&g, &a), Some((5, Bound::LedgerTime)));
    assert_eq!(first_unsafe(&g, &b), Some((3, Bound::AcsCommitments)));
    let refused = g.check(4).unwrap_err();
    assert_eq!(refused, Refusal { domain: Some(b.clone()), bound: Bound::AcsCommitments, largest_safe: 2 });
    assert_eq!(refused.to_string(), "unsafe to prune: domain domain-b, bound acs_commitments, largest safe offset 2");
    assert_eq!(g.check(refused.largest_safe), Ok(()));
    assert_eq!(prune::known_domains(&s).await.unwrap(), vec![a.clone(), b.clone()]);
}

/// Canton's `GetSafePruningOffset`: the gate's largest safe offset, never past the ledger
/// end asked for, and never past an update stamped after `before_or_at`, on any domain.
#[tokio::test]
async fn the_safe_pruning_offset_honours_before_or_at_and_the_ledger_end() {
    let server = TestServer::start().await;
    let s = store(&server, "safe").await;
    let (a, b) = (dom("domain-a"), dom("domain-b"));
    assert_eq!(apply(&s, &a, 0, 50).await, 1);
    assert_eq!(apply(&s, &b, 0, 400).await, 2);
    assert_eq!(apply(&s, &a, 1, 150).await, 3);
    assert_eq!(apply(&s, &a, 2, 250).await, 4);
    assert_eq!(apply(&s, &a, 3, 350).await, 5);
    commitments(&s, &a, 10_000, &[]).await;
    commitments(&s, &b, 10_000, &[]).await;
    let p = params(&[(&a, 1), (&b, 1)]);
    // The gate: a's last update (5) and b's only one (2) are within the tolerance.
    assert_eq!(prune::gate(&s, &p).await.unwrap().largest_safe(), 1);
    assert_eq!(prune::safe_pruning_offset(&s, &p, 10_000, 5).await.unwrap(), Some(1));
    // Stamped exactly on before_or_at is allowed; one microsecond earlier is not.
    assert_eq!(prune::safe_pruning_offset(&s, &p, 50, 5).await.unwrap(), Some(1));
    assert_eq!(prune::safe_pruning_offset(&s, &p, 49, 5).await.unwrap(), None);
    // A ledger end below the gate's answer caps it, and 0 has no offset at all.
    assert_eq!(prune::safe_pruning_offset(&s, &p, 10_000, 0).await.unwrap(), None);

    // A negative tolerance puts b's ledger time threshold past every stamp, so b's update
    // at 400 bounds by before_or_at alone.
    let wide = params(&[(&a, 1), (&b, -1_000)]);
    assert_eq!(prune::gate(&s, &wide).await.unwrap().largest_safe(), 4);
    assert_eq!(prune::safe_pruning_offset(&s, &wide, 10_000, 5).await.unwrap(), Some(4));
    assert_eq!(prune::safe_pruning_offset(&s, &wide, 399, 5).await.unwrap(), Some(1));
    assert_eq!(prune::safe_pruning_offset(&s, &wide, 10_000, 3).await.unwrap(), Some(3));
}

/// The no-wait list is stored, so it survives a restart; an empty list on either side
/// changes nothing, as in Canton.
#[tokio::test]
async fn the_no_wait_list_survives_a_restart() {
    let server = TestServer::start().await;
    let cfg = server.database("nowait").await;
    {
        let s = ParticipantStore::connect("alice-node", &cfg).await.unwrap();
        s.bootstrap().await.unwrap();
        prune::set_no_wait(&s, &[dom("a"), dom("b")], &["p2".into(), "p3".into()]).await.unwrap();
        prune::set_no_wait(&s, &[], &["p4".into()]).await.unwrap();
        prune::set_no_wait(&s, &[dom("a")], &[]).await.unwrap();
        prune::reset_no_wait(&s, &[dom("b")], &["p3".into()]).await.unwrap();
    }
    let s = ParticipantStore::connect("alice-node", &cfg).await.unwrap();
    s.bootstrap().await.unwrap();
    let got: Vec<(String, String)> = prune::no_wait(&s).await.unwrap().into_iter()
        .map(|(d, p)| (d.to_string(), p)).collect();
    let want: Vec<(String, String)> = [("a", "p2"), ("a", "p3"), ("b", "p2")].iter()
        .map(|(d, p)| (d.to_string(), p.to_string())).collect();
    assert_eq!(got, want);
}

/// Design section 4.3: the gate reads `e_prev` and the periods in one transaction, so it
/// never sees a checkpoint without the outstanding period saved with it. A writer flips
/// between two saves, each a checkpoint with an outstanding last period; a consistent read
/// finds the clean time at that period's start (900 or 1,900), while one that mixed the
/// two saves would find 1,000 or 2,000, and so a later first unsafe offset.
// Two worker threads, so the writer runs beside the reads rather than in lockstep with them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_gate_never_mixes_two_saves_of_the_commitment_state() {
    let server = TestServer::start().await;
    let s = store(&server, "race").await;
    let d = DomainId::default_domain();
    history(&s, &d, 30).await; // stamped 50..=2,950
    // A connection of its own: on the reader's, the server would answer the two in turn.
    let writer_store = ParticipantStore::connect("alice-node", &server.database("race").await).await.unwrap();
    let wd = d.clone();
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop_w = stop.clone();
    commitments(&s, &d, 1_000, &[("p2", vec![period(900, 1_000, PeriodState::Outstanding)])]).await;
    let writer = tokio::spawn(async move {
        let mut k = 0u64;
        while !stop_w.load(std::sync::atomic::Ordering::Relaxed) {
            let e = if k.is_multiple_of(2) { 1_000 } else { 2_000 };
            commitments(&writer_store, &wd, e, &[("p2", vec![period(e - 100, e, PeriodState::Outstanding)])]).await;
            k += 1;
        }
        k
    });
    let mut seen = BTreeMap::new();
    for _ in 0..300 {
        let g = prune::gate(&s, &params(&[(&d, 1)])).await.unwrap();
        *seen.entry(first_unsafe(&g, &d)).or_insert(0) += 1;
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let saves = writer.await.unwrap();
    assert!(saves > 10, "the writer saved only {saves} times");
    // Both saves were read, so the reads did race the writer.
    assert!(seen.len() >= 2, "every read saw one save: {seen:?}");
    for got in seen.keys() {
        // 900 is offset 10's stamp (950) onwards, 1,900 offset 20's.
        assert!(matches!(got, Some((10 | 20, Bound::AcsCommitments))), "a mixed read: {seen:?}");
    }
}

/// Issue #407, decision 1: the ledger time bound compares every domain's clock. Domain `lag`'s
/// clock reads 350 where `lead`'s reads 1,350, a lag of 1,000 and well over twice the
/// tolerance (100). A contract pruned from `lead` stamped 1,000 could be created again on `lag`
/// (a create there may be stamped up to 100 before `lag`'s clock, 250), so it must be unsafe
/// although it is 350 behind `lead`'s own head, beyond that domain's own `2 * 100`.
#[tokio::test]
async fn a_lagging_domain_clock_keeps_the_other_domains_recent_updates() {
    let server = TestServer::start().await;
    let s = store(&server, "lag").await;
    let (lead, lag) = (dom("lead"), dom("lag"));
    assert_eq!(apply(&s, &lead, 0, 150).await, 1);
    assert_eq!(apply(&s, &lead, 1, 1_000).await, 2);
    assert_eq!(apply(&s, &lead, 2, 1_350).await, 3);
    assert_eq!(apply(&s, &lag, 0, 150).await, 4);
    assert_eq!(apply(&s, &lag, 1, 350).await, 5);
    commitments(&s, &lead, 100_000, &[]).await;
    commitments(&s, &lag, 100_000, &[]).await;
    let p = params(&[(&lead, 100), (&lag, 100)]);
    // earliest = min(1350 - 100, 350 - 100) = 250. Each domain's threshold is 250 - 100 = 150.
    let g = prune::gate(&s, &p).await.unwrap();
    assert_eq!(first_unsafe(&g, &lead), Some((1, Bound::LedgerTime)), "stamped 150 is at the threshold");
    assert_eq!(first_unsafe(&g, &lag), Some((4, Bound::LedgerTime)));
    assert_eq!(g.largest_safe(), 0, "lead's own bound alone (1350 - 200) would have left offsets 1 and 2");
    // With lag's clock only 100 behind, the bound is the old one for lead: 1250 - 100 = 1150.
    let s2 = store(&server, "lag2").await;
    assert_eq!(apply(&s2, &lead, 0, 150).await, 1);
    assert_eq!(apply(&s2, &lead, 1, 1_000).await, 2);
    assert_eq!(apply(&s2, &lead, 2, 1_350).await, 3);
    assert_eq!(apply(&s2, &lag, 0, 1_250).await, 4);
    commitments(&s2, &lead, 100_000, &[]).await;
    commitments(&s2, &lag, 100_000, &[]).await;
    let g = prune::gate(&s2, &params(&[(&lead, 100), (&lag, 100)])).await.unwrap();
    assert_eq!(first_unsafe(&g, &lead), Some((3, Bound::LedgerTime)));
    assert_eq!(first_unsafe(&g, &lag), Some((4, Bound::LedgerTime)));
}

/// The bound is `min(R - tolerance)` over the domains, and each domain subtracts its own
/// tolerance: boundaries, and a domain whose tolerance is unknown.
#[test]
fn the_ledger_time_threshold_is_the_earliest_clock_less_the_domains_own_tolerance() {
    let (a, b) = (dom("a"), dom("b"));
    let clocks = [(a.clone(), Some(1_000)), (b.clone(), Some(700))];
    let t = |ta: i64, tb: i64| prune::ledger_time_thresholds(&clocks, &[(a.clone(), ta), (b.clone(), tb)].into());
    // earliest = min(1000 - 10, 700 - 50) = 650.
    assert_eq!(t(10, 50), [(a.clone(), 640), (b.clone(), 600)].into());
    // One microsecond of tolerance on b moves the earliest clock by one, and both thresholds.
    assert_eq!(t(10, 51), [(a.clone(), 639), (b.clone(), 598)].into());
    // One domain reduces to R - 2 * tolerance.
    let one = prune::ledger_time_thresholds(&[(a.clone(), Some(1_000))], &[(a.clone(), 100)].into());
    assert_eq!(one, [(a.clone(), 800)].into());
    // A domain with a record time and no tolerance leaves nothing safe anywhere.
    let none = prune::ledger_time_thresholds(&clocks, &[(a.clone(), 10)].into());
    assert_eq!(none, [(a.clone(), i64::MIN), (b.clone(), i64::MIN)].into());
    // A domain with no record time is no recreation target, and its own updates stay unsafe.
    let nt = prune::ledger_time_thresholds(&[(a.clone(), Some(1_000)), (b.clone(), None)],
        &[(a.clone(), 100)].into());
    assert_eq!(nt, [(a.clone(), 800), (b.clone(), i64::MIN)].into());
}
