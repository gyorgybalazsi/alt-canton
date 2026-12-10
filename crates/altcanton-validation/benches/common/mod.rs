//! The stages both benchmarks run, over one generated transaction.
//!
//! Each stage is one call, or one loop, that a node runs on the request path,
//! in the order a request meets them: the submitter's Layer 1 checks, its
//! decomposition, the informee tree it sends the mediator and the envelopes it
//! sends each participant, its signature, and then a recipient's §9 checks
//! over one envelope. The Wasm re-interpretation of check 3 is left out,
//! because it measures the contracts rather than the ledger model.

use altcanton_model::transaction::Transaction;
use altcanton_model::{DomainId, PartyId};
use altcanton_testkit::scale::{scenario, Scenario, Shape, LEDGER_TIME};
use altcanton_testkit::FakeStore;
use altcanton_validation::projection::{informees, projection_for};
use altcanton_validation::signature::{request_hash, sign, verify};
use altcanton_validation::{check_envelope_consistency, check_inclusion, check_input_contracts, check_seeds_and_ids,
    check_top_grounding, check_view_conflict, check_view_consistency, check_view_informees,
    decompose, envelope_for, informee_tree, root_hash, validate, view_hash, LockRegistry, View,
    ViewEnvelope};
use altcanton_validation::signature::SigningKey;
use std::collections::BTreeSet;
use std::hint::black_box;

/// The participants the parties are spread over, round-robin.
pub const PARTICIPANTS: usize = 10;
/// The parties every scenario draws from.
pub const PARTIES: usize = 50;

pub struct Fixture {
    pub name: String,
    pub s: Scenario,
    pub views: Vec<View>,
    /// Each participant's hosted parties, in participant order.
    pub hosted: Vec<BTreeSet<PartyId>>,
    /// Participant 1's envelope: it hosts no submitter, so it is an ordinary
    /// recipient.
    pub envelope: ViewEnvelope,
    pub key: SigningKey,
    pub domain: DomainId,
}

/// Each shape, and the node counts it runs at. `ALTCANTON_BENCH_SIZES`, a
/// comma-separated list, replaces every shape's counts.
///
/// `deep` is a chain of exercises 100 deep, the deepest `MAX_DEPTH` lets a guest
/// build. `chain` is deeper, at four leaves per exercise: 200 and 400 exercises deep at its two
/// sizes, which no guest can build but a peer can send. Two stages grow with the square of its depth, so it
/// runs at 1,000 and 2,000 nodes rather than 10,000.
pub fn shapes() -> Vec<(&'static str, Shape, Vec<usize>)> {
    let pick = |default: Vec<usize>| std::env::var("ALTCANTON_BENCH_SIZES").ok()
        .map(|s| s.split(',').map(|n| n.trim().parse().expect("a node count")).collect())
        .unwrap_or(default);
    vec![
        ("wide", Shape::Wide, pick(vec![1_000, 10_000])),
        ("balanced", Shape::Balanced { fanout: 10 }, pick(vec![1_000, 10_000])),
        ("deep", Shape::Deep { leaves: 99 }, pick(vec![10_000])),
        ("chain", Shape::Deep { leaves: 4 }, pick(vec![1_000, 2_000])),
    ]
}

pub fn fixture(name: &str, shape: Shape, nodes: usize) -> Fixture {
    let s = scenario(shape, nodes, PARTIES);
    let views = decompose(&s.tx, &s.index).expect("decompose");
    let mut hosted = vec![BTreeSet::new(); PARTICIPANTS];
    for (i, p) in s.parties.iter().enumerate() {
        hosted[i % PARTICIPANTS].insert(p.clone());
    }
    let envelope = envelope_for(&views, &s.tx.submitters, LEDGER_TIME, &hosted[1]);
    Fixture { name: format!("{name}/{}", s.nodes), s, views, hosted, envelope,
        key: SigningKey::from_bytes(&[3u8; 32]), domain: DomainId::default_domain() }
}

/// Every view, parents before their subviews: the order `informee_tree` and
/// the recipient's per-view walk both use.
pub fn all_views(roots: &[View]) -> Vec<&View> {
    fn push<'a>(v: &'a View, out: &mut Vec<&'a View>) {
        out.push(v);
        for s in &v.subviews { push(&s.view, out); }
    }
    let mut out = Vec::new();
    for v in roots { push(v, &mut out); }
    out
}

/// A stage: its name, and the work, run once.
pub type Stage = (&'static str, Box<dyn Fn(&Fixture)>);

pub fn stages() -> Vec<Stage> {
    vec![
        ("tx/preorder_nodes", Box::new(|f: &Fixture| { black_box(f.s.tx.preorder_nodes()); })),
        ("tx/clone", Box::new(|f: &Fixture| { black_box(f.s.tx.clone()); })),
        // Layer 1: what `validate_and_commit` and `apply_sequenced` run.
        ("layer1/validate", Box::new(|f: &Fixture| {
            assert!(matches!(validate(&f.s.tx, &f.s.store), Ok(Ok(()))));
        })),
        ("projection/informees", Box::new(|f: &Fixture| {
            black_box(informees(&f.s.tx, &f.s.store).unwrap());
        })),
        // `apply_sequenced` projects once per hosted party: one participant's
        // five, here.
        ("projection/one_participant", Box::new(|f: &Fixture| {
            for p in &f.hosted[1] { black_box(projection_for(p, &f.s.tx, &f.s.store).unwrap()); }
        })),
        // The submitter's side of 3d.
        ("submit/decompose", Box::new(|f: &Fixture| {
            black_box(decompose(&f.s.tx, &f.s.index).unwrap());
        })),
        ("submit/root_hash", Box::new(|f: &Fixture| {
            let hs: Vec<_> = f.views.iter().map(view_hash).collect();
            black_box(root_hash(&hs, &f.s.tx.submitters, LEDGER_TIME));
        })),
        ("submit/informee_tree", Box::new(|f: &Fixture| {
            black_box(informee_tree(&f.views, &f.s.tx.submitters, LEDGER_TIME));
        })),
        // `confirmation_request_signed` builds one envelope per participant.
        ("submit/envelopes", Box::new(|f: &Fixture| {
            for h in &f.hosted { black_box(envelope_for(&f.views, &f.s.tx.submitters, LEDGER_TIME, h)); }
        })),
        ("submit/sign", Box::new(|f: &Fixture| {
            black_box(sign(&f.key, &request_hash(&f.domain, &f.envelope.root_hash)));
        })),
        ("submit/views_clone", Box::new(|f: &Fixture| { black_box(f.views.clone()); })),
        // A recipient's §9 checks over participant 1's envelope, in
        // `validate_envelope`'s order, without the Wasm re-interpretation.
        ("recipient/sign_and_verify", Box::new(|f: &Fixture| {
            let h = request_hash(&f.domain, &f.envelope.root_hash);
            let s = sign(&f.key, &h);
            assert!(verify(&altcanton_validation::signature::public_key(&f.key), &h, &s));
        })),
        ("recipient/check_inclusion", Box::new(|f: &Fixture| {
            check_inclusion(&f.envelope).unwrap();
        })),
        ("recipient/whole_subtree", Box::new(|f: &Fixture| {
            for top in &f.envelope.tops {
                let subtree = top.view.subtree().unwrap();
                check_seeds_and_ids(&top.view, LEDGER_TIME).unwrap();
                assert!(check_view_consistency(&subtree, &f.s.store).unwrap().is_ok());
            }
        })),
        // Every input copy's id recomputed from its salt, time and fields (L4, L5).
        ("recipient/input_contracts", Box::new(|f: &Fixture| {
            for top in &f.envelope.tops {
                check_input_contracts(&top.view, LEDGER_TIME).unwrap();
            }
        })),
        ("recipient/per_view_informees", Box::new(|f: &Fixture| {
            for top in &f.envelope.tops {
                for v in all_views(std::slice::from_ref(&top.view)) {
                    let subtree = v.subtree().unwrap();
                    assert!(check_view_informees(v, &subtree, &f.s.store).unwrap().is_ok());
                }
            }
        })),
        ("recipient/conflict_and_grounding", Box::new(|f: &Fixture| {
            let locks = LockRegistry::new();
            let mut passed = Vec::new();
            for top in &f.envelope.tops {
                assert!(check_view_conflict(&top.view, &locks, &altcanton_model::DomainId::new("bench").unwrap(), f.envelope.root_hash, &f.s.store)
                    .unwrap().is_ok());
                assert!(check_top_grounding(top, &f.hosted[1]).is_ok());
                passed.push(top.view.subtree().unwrap());
            }
            assert!(check_envelope_consistency(&passed, &f.s.store).unwrap().is_ok());
        })),
    ]
}

/// Sanity: the transaction is the size it says, and the envelope is not empty,
/// so no recipient stage measures nothing.
pub fn describe(f: &Fixture) -> String {
    let views = all_views(&f.views).len();
    let env_views: usize = f.envelope.tops.iter()
        .map(|t| all_views(std::slice::from_ref(&t.view)).len()).sum();
    // Every sibling hash a spine step carries, across all ten participants' envelopes: what
    // check 1 needs on the wire beside the views themselves.
    let spine_hashes: usize = f.hosted.iter()
        .map(|h| envelope_for(&f.views, &f.s.tx.submitters, LEDGER_TIME, h))
        .flat_map(|e| e.tops).flat_map(|t| t.spine).map(|s| s.subview_hashes.len()).sum();
    format!("{}: {} nodes, {} views, participant 1's envelope holds {} tops and {} views, \
             {} input contracts; the ten envelopes' spines carry {} sibling hashes ({:.1} MB)",
        f.name, f.s.nodes, views, f.envelope.tops.len(), env_views, f.s.inputs.len(), spine_hashes,
        spine_hashes as f64 * 32.0 / 1e6)
}

#[allow(dead_code)]
pub fn tx_of(f: &Fixture) -> &Transaction { &f.s.tx }

#[allow(dead_code)]
pub fn store_of(f: &Fixture) -> &FakeStore { &f.s.store }
