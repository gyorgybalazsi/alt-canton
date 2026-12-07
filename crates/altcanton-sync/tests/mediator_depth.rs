//! The mediator's depth must not follow the submitter's.
//!
//! **This file is one test because its failure is an abort, not an assertion.**
//! A recursive `collect_addressed`/`collect_subtree` does not fail this test —
//! it overflows the thread stack and kills the whole test binary with
//! `fatal runtime error: stack overflow, aborting`. Keeping it alone means that
//! abort cannot take another test's result with it.

use altcanton_model::{PartyId, Topology};
use altcanton_sync::mediator::{check_tree, Aggregator};
use altcanton_validation::hash::{informee_hash, root_hash_from_parts, view_hash_from_parts,
    FieldHashes, Hash};
use altcanton_validation::informee::{InformeeTree, InformeeView};
use altcanton_validation::view::{Informee, Role};

fn p(s: &str) -> PartyId { PartyId(s.into()) }

/// A chain of `n` views, each the single subview of the one above.
///
/// **Built bottom-up so every hash is the one check 1 recomputes**, and every
/// view names one confirming party topology hosts so check 4 passes too. That
/// is what makes this the production path rather than a hand-built shape: a
/// submitter authors the tree, so it can compute these hashes as easily as an
/// honest one computes its own.
fn chain(n: usize) -> InformeeTree {
    let informees = vec![Informee { party: p("alice"), role: Role::Confirming }];
    let f = |i: usize| {
        let mut b = [0u8; 32];
        b[..8].copy_from_slice(&(i as u64).to_le_bytes());
        Hash(b)
    };
    let mut views: Vec<InformeeView> = Vec::with_capacity(n);
    let mut child: Option<Hash> = None;
    for i in (0..n).rev() {
        let subview_hashes: Vec<Hash> = child.into_iter().collect();
        let view_hash = view_hash_from_parts(&FieldHashes {
            core: f(i),
            inputs: f(i + 1_000_000),
            informees: informee_hash(&informees, 1),
            anchors: f(i + 2_000_000),
        }, &subview_hashes);
        views.push(InformeeView {
            view_hash,
            core_hash: f(i),
            inputs_hash: f(i + 1_000_000),
            anchors_hash: f(i + 2_000_000),
            informees: informees.clone(),
            threshold: 1,
            subview_hashes,
        });
        child = Some(view_hash);
    }
    views.reverse();
    let root = views[0].view_hash;
    let submitters_hash = f(7_000_000);
    InformeeTree { request_signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]),
        root_hash: root_hash_from_parts(&[root], submitters_hash, LT),
        submitters_hash,
        root_view_hashes: vec![root],
        ledger_time: Some(LT),
        views,
    }
}

/// **A submitted tree may not choose how deep the mediator recurses.** Measured
/// 2026-09-09: with both walks recursive, `check_tree` accepted a 20 000-view
/// chain and `Aggregator::start` then aborted the process with a stack
/// overflow. The synchronizer hosts the sequencer, so that is the whole network
/// down from one message.
///
/// The depth below is well past the measured threshold, which sat between
/// 10 000 and 20 000 on a 2 MB thread.
#[test]
fn a_deep_chain_does_not_overflow_the_mediators_stack() {
    const DEPTH: usize = 50_000;
    let topo = Topology::from_pairs([(p("alice"), "p1".to_string())]);
    let tree = chain(DEPTH);

    // **The control, and it is what makes this test about the mediator's walk.**
    // A tree `check_tree` refused would never reach `Aggregator::start`, so the
    // test would pin nothing at all.
    check_tree(&tree, &topo, 10).expect("this chain is well formed and answerable");

    let a = Aggregator::start("mediator", &altcanton_model::DomainId::default_domain(), &tree, &topo, 10, 0, 5, 0, 500);

    // The root names alice, so the walk stops there and takes the whole subtree.
    let views = a.recipients().get("p1").expect("alice is hosted on p1");
    assert_eq!(views.len(), DEPTH, "p1 is addressed every view of the chain");
}

/// A ledger time for a request built by hand (the ledger time design, L2). The mediator
/// checks no time, and a test that runs the recipient tolerance check says so.
const LT: i64 = 1_764_000_000_000_000;
