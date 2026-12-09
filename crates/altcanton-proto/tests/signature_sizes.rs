//! #306 stage B, the crypto agility design's AC8 (#274's measurement): what ML-DSA-65 adds to
//! each signed message on the wire, and to a member key rotation on the topology ledger, and
//! what one signature and one verification cost. Every message is encoded twice, once signed
//! by an Ed25519 key and once by an ML-DSA-65 key, with every other field equal, so the
//! difference is the signature's alone. A signature's size adds to a message's whatever the
//! transaction holds, so the messages carry no views.
//!
//! `cargo test -p altcanton-proto --test signature_sizes -- --nocapture` prints the table that
//! `docs/reports/2026-12-05-scale-bottlenecks.md` quotes. The test asserts the sizes; the times
//! are printed only, since they depend on the machine.

use altcanton_model::topology::{Mapping, Op, TopologyTransaction};
use altcanton_model::{DomainId, PartyId, SigningScheme};
use altcanton_proto::confirmation::{encode_confirmation_response_bytes, encode_informee_tree_bytes,
    encode_settlement_notice_bytes, encode_verdict_bytes, encode_view_envelope_bytes};
use altcanton_proto::topology::encode_topology_transaction_bytes;
use altcanton_validation::confirmation::{ConfirmationResponse, SettlementNotice, Verdict, ViewResponse};
use altcanton_validation::hash::Hash;
use altcanton_validation::signature::{party_hash, request_hash, sign, sign_notice, sign_response,
    sign_verdict, verify, SigningKey};
use altcanton_validation::topology::{co_sign, SignedTopologyTransaction};
use altcanton_validation::{InformeeTree, ViewEnvelope};
use std::time::Instant;

fn dom() -> DomainId { DomainId::new("domain-a").unwrap() }

/// Each signed message's encoded size, signed by `k`: a view envelope from an external
/// submitter's participant (two signatures), the informee tree, one response, one verdict, one
/// notice, and a member key rotation to `k` (the topology key's signature and two co-signatures).
fn sizes(k: &SigningKey) -> Vec<(&'static str, usize)> {
    let root = Hash([5; 32]);
    let sig = sign(k, &request_hash(&dom(), &root));
    let envelope = ViewEnvelope { root_hash: root, ledger_time: 7, submitters: vec![PartyId("carol".into())],
        root_view_hashes: vec![Hash([6; 32])], tops: vec![], request_signature: sig.clone(),
        party_signatures: vec![(PartyId("carol".into()), sign(k, &party_hash(&dom(), &root)))] };
    let tree = InformeeTree { root_hash: root, submitters_hash: Hash([8; 32]), root_view_hashes: vec![Hash([6; 32])],
        ledger_time: Some(7), views: vec![], request_signature: sig };
    let mut response = ConfirmationResponse { sender: "p1".into(), root_hash: root,
        signature: altcanton_model::Signature::unsigned(),
        views: vec![ViewResponse { view_hash: Hash([6; 32]), parties: vec![PartyId("carol".into())],
            approve: true, reason: None }] };
    sign_response(k, &dom(), &mut response);
    let mut verdict = Verdict { root_hash: root, approve: true, reason: None, counted: vec![],
        reject_view_hash: None, signature: altcanton_model::Signature::unsigned() };
    sign_verdict(k, &dom(), &mut verdict);
    let mut notice = SettlementNotice { root_hash: root, rejected: None, signature: altcanton_model::Signature::unsigned() };
    sign_notice(k, &dom(), &mut notice);
    let tx = TopologyTransaction { op: Op::Replace, serial: 2,
        mapping: Mapping::Member { id: "p1".into(), key: Some(k.public_key().clone()) } };
    let rotation = SignedTopologyTransaction { signature: Some(sign(k, &altcanton_validation::topology::signing_hash(&dom(), &tx))),
        co_signatures: vec![co_sign(k, &dom(), &tx), co_sign(k, &dom(), &tx)], tx };
    vec![
        ("view envelope (request + party signature)", encode_view_envelope_bytes(&envelope).len()),
        ("informee tree", encode_informee_tree_bytes(&tree).len()),
        ("confirmation response", encode_confirmation_response_bytes(&response).len()),
        ("verdict", encode_verdict_bytes(&verdict).len()),
        ("settlement notice", encode_settlement_notice_bytes(&notice).len()),
        ("member key rotation (topology ledger)", encode_topology_transaction_bytes(&rotation).len()),
    ]
}

/// The median of `n` runs of `f`, in microseconds.
fn median_us(n: usize, mut f: impl FnMut()) -> f64 {
    let mut times: Vec<f64> = (0..n).map(|_| { let t = Instant::now(); f(); t.elapsed().as_secs_f64() * 1e6 }).collect();
    times.sort_by(f64::total_cmp);
    times[n / 2]
}

#[test]
fn ml_dsa_65_sizes_and_costs() {
    let (ed, ml) = (SigningKey::from_bytes(&[5; 32]), SigningKey::ml_dsa_65(&[5; 32]));
    assert_eq!(ml.scheme(), SigningScheme::MlDsa65);
    // Per signature, 3309 − 64 bytes more, plus a byte more of protobuf length prefix on the
    // bytes field and on the `Signature` message around it, each now past 127 bytes. A key
    // likewise grows by 1952 − 32 and two bytes of prefix.
    let per_signature = 3309 - 64 + 2;
    let per_key = 1952 - 32 + 2;
    let expect = [2 * per_signature, per_signature, per_signature, per_signature, per_signature,
        3 * per_signature + per_key];
    println!("| Message | Ed25519 | ML-DSA-65 | Growth |\n|---|---:|---:|---:|");
    for (((name, e), (_, m)), want) in sizes(&ed).into_iter().zip(sizes(&ml)).zip(expect) {
        println!("| {name} | {e} B | {m} B | +{} B |", m - e);
        // An enclosing message's length prefix grows too, where the signature pushes it past
        // 127 or 16383 bytes, so the growth is the signatures' and keys' within a few bytes.
        assert!((m - e).abs_diff(want) <= 6, "{name}: grew by {}, expected about {want}", m - e);
    }

    let h = Hash([1; 32]);
    let (es, ms) = (ed.sign(&h), ml.sign(&h));
    println!("\n| Operation | Ed25519 | ML-DSA-65 |\n|---|---:|---:|");
    println!("| sign (median of 200) | {:.1} µs | {:.1} µs |",
        median_us(200, || { std::hint::black_box(ed.sign(&h)); }),
        median_us(200, || { std::hint::black_box(ml.sign(&h)); }));
    println!("| verify (median of 200) | {:.1} µs | {:.1} µs |",
        median_us(200, || assert!(verify(ed.public_key(), &h, &es))),
        median_us(200, || assert!(verify(ml.public_key(), &h, &ms))));
}
