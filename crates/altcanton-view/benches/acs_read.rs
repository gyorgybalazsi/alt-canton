//! The cost of reading the active contract set on a store whose history is mostly archived
//! contracts (issue #338): `cargo bench -p altcanton-view --bench acs_read`.
//!
//! Each size N builds one store: N contracts created and then archived, in transactions of
//! 1,000 nodes, and 100 contracts created after them and left active. It then streams the
//! whole ACS at the ledger end, in pages of 100 as `GetActiveContracts` does, and once more
//! at the offset of the last batch's create, where that batch is active and its archive
//! not yet applied. For each read it prints the wall time, the entries returned,
//! and the activation records the read walks, counted from the key ranges its pages scan
//! (`reads::active_contracts_rows_read` says why they are counted, not observed).
//!
//! Like `store_throughput`, it starts its own in-memory `surreal` server and skips itself
//! without the program. `ALTCANTON_BENCH_SIZES` replaces the default sizes, 1,000 and
//! 10,000.

use altcanton_model::transaction::{Action, Create, Exercise};
use altcanton_model::{fm, CodeRef, ContractId, DomainId, NonEmpty, PartyId};
use altcanton_store::testing::TestServer;
use altcanton_validation::Hash;
use altcanton_view::reads::{self, EventFormat};
use altcanton_view::{apply_views_with, ApplyMeta, ApplyOutcome, Evidence, ParticipantStore};
use std::time::Instant;

const ACTIVE: usize = 100;
const BATCH: usize = 1_000;
const PAGE: usize = 100;

fn surreal_available() -> bool {
    if std::env::var_os("SURREAL_BIN").is_some() { return true; }
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join("surreal").is_file()))
}

fn sizes() -> Vec<usize> {
    std::env::var("ALTCANTON_BENCH_SIZES").ok()
        .map(|s| s.split(',').map(|n| n.trim().parse().expect("a contract count")).collect())
        .unwrap_or_else(|| vec![1_000, 10_000])
}

fn alice() -> PartyId { PartyId("alice".into()) }

fn create(cid: &str) -> Action {
    Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0,
        package: altcanton_model::PackageId([7; 32]), contract_id: ContractId(cid.into()),
        code_ref: CodeRef::new("m", "T"), signatories: NonEmpty::one(alice()), observers: vec![],
        arguments: fm! {"v" => 1i64} })
}

fn archive(cid: &str) -> Action {
    Action::Exercise(Exercise { target: ContractId(cid.into()), choice: "Archive".into(),
        actors: NonEmpty::one(alice()), choice_observers: vec![], argument: fm! {}, consuming: true,
        consequences: vec![], interface: None })
}

/// Applies `tops` as the next sequence on the default domain and returns its offset.
async fn apply(store: &ParticipantStore, seq: &mut u64, tops: Vec<Action>) -> i64 {
    let mut meta = ApplyMeta { ledger_time: Some(0), hosted: Some([alice()].into()), ..Default::default() };
    for t in &tops {
        let result = matches!(t, Action::Exercise(_)).then_some(altcanton_model::Value::Unit);
        meta.push_top(t, vec![result], vec![]);
    }
    let mut h = [0u8; 32];
    h[..8].copy_from_slice(&seq.to_be_bytes());
    let (outcome, offset) = apply_views_with(store, &DomainId::default_domain(), *seq, Hash(h),
        Evidence::request(altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([7; 32]), [7; 64])),
        &[alice()], tops, 0, None, Some(5), meta).await.unwrap();
    assert!(matches!(outcome, ApplyOutcome::Applied), "{outcome:?}");
    *seq += 1;
    offset.unwrap()
}

/// The whole ACS at `at`, page by page: its entries, and the time it took.
async fn stream(store: &ParticipantStore, at: i64) -> (usize, f64) {
    let format = EventFormat::wildcard_for([alice()]);
    let t = Instant::now();
    let (mut n, mut after) = (0, None);
    loop {
        let (page, next) = reads::active_contracts(store, at, &format, after.as_ref(), PAGE).await.unwrap();
        n += page.len();
        match next { Some(c) => after = Some(c), None => break }
    }
    (n, t.elapsed().as_secs_f64() * 1e3)
}

#[tokio::main]
async fn main() {
    if !surreal_available() {
        eprintln!("acs_read: no `surreal` program on PATH or at SURREAL_BIN; skipped");
        return;
    }
    let server = TestServer::start().await;
    println!("| archived | active | read at | entries | records walked | ms |");
    println!("|---:|---:|---|---:|---:|---:|");
    for n in sizes() {
        let mut store = ParticipantStore::connect("bench-node", &server.database(&format!("acs{n}")).await).await.unwrap();
        store.inner = store.inner.clone().with_timeout(std::time::Duration::from_secs(1_800));
        store.bootstrap().await.unwrap();
        let (mut seq, mut mid) = (0, 0);
        for lo in (0..n).step_by(BATCH) {
            let ids: Vec<String> = (lo..(lo + BATCH).min(n)).map(|i| format!("old{i:07}")).collect();
            mid = apply(&store, &mut seq, ids.iter().map(|c| create(c)).collect()).await;
            apply(&store, &mut seq, ids.iter().map(|c| archive(c)).collect()).await;
        }
        let end = apply(&store, &mut seq, (0..ACTIVE).map(|i| create(&format!("new{i:07}"))).collect()).await;
        for (label, at) in [("end", end), ("last batch's create", mid)] {
            let (entries, ms) = stream(&store, at).await;
            let rows = reads::active_contracts_rows_read(&store, at, PAGE).await.unwrap();
            println!("| {n} | {ACTIVE} | {label} | {entries} | {rows} | {ms:.1} |");
        }
    }
}
