//! **§15's third criterion, and the evidence that closes issue #74.** No
//! party's data travels in an envelope addressed to a participant that hosts
//! none of that view's informees.
//!
//! **The criterion is the subtree, not the single view.** §6.5 sends a maximal
//! view with its subviews inside it, and §9 has a recipient re-interpret views
//! it holds by divulgence alone. So a recipient legitimately receives views it
//! is not itself an informee of, as long as they sit under one it is. This test
//! forbids the other thing: a whole top no informee of which this participant
//! hosts.
//!
//! No store and no tonic. The sequencer's own handle is the seam — its
//! `subscribe` hands back the delivery channel, and reading two of them is what
//! shows the two participants receiving different bytes.
//!
//! Needs the WASM fixtures (`just build-contracts`).

use altcanton_execution::testing::fixture_package;
use altcanton_execution::interp::{Command, Interpreter};
use altcanton_execution::reader::InMemoryContracts;
use altcanton_model::{fm, CodeRef, ContractId, FieldMap, PartyId, Seed, Topology};
use altcanton_proto::confirmation::decode_view_envelope_bytes;
use altcanton_proto::SequencedMessage;
use altcanton_sync::SequencerHandle;
use altcanton_validation::hash::view_hash;
use altcanton_validation::view::{ContractIndex, InputContract, View};
use altcanton_validation::{decompose, Hash};
use std::collections::BTreeSet;
use std::sync::Arc;
use tokio::sync::mpsc;

const DISCLOSURE_WASM: &str =
    concat!(env!("CARGO_MANIFEST_DIR"), "/../altcanton-execution/tests/fixtures/disclosure.wasm");

const PARTY_MAP: &str = "alice=alice-node,bob=bob-node";
const MEDIATOR: &str = "mediator";

fn p(s: &str) -> PartyId { PartyId(s.into()) }
fn private_args(owner: &str, amount: i64) -> FieldMap { fm! {"owner" => altcanton_model::Value::Party(owner.into()), "amount" => amount} }

fn interp() -> Interpreter {
    Interpreter::new(vec![("disclosure".into(), DISCLOSURE_WASM.into())]).unwrap()
}

fn input(id: &str, owner: &str, amount: i64) -> InputContract {
    InputContract { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: fixture_package("disclosure"),
        contract_id: ContractId(id.into()),
        code_ref: CodeRef::new("disclosure", "Private"),
        signatories: vec![p(owner)],
        observers: vec![],
        arguments: private_args(owner, amount),
    }
}

fn reveal(target: &str, to: &str) -> Command {
    Command::Exercise {
        target: target.to_string(),
        code_ref: None,
        choice: "Reveal".to_string(),
        arg: fm! {"to" => altcanton_model::Value::Party(to.into())},
        interface: None,
    }
}

/// Two roots whose informee sets do not overlap. Measured 2026-09-07:
///
/// - Top 0 — alice reveals her own `Private` to bob. Its core view informs
///   `alice: Confirming, bob: Plain`, over a subview informing `alice` alone.
/// - Top 1 — bob reveals his own `Private` to himself. `Reveal`'s controller is
///   the owner and its choice observer is `to`, so **bob is the only informee of
///   either of its views, and alice is an informee of neither.**
///
/// That asymmetry is what makes a leak visible. With the two-root fixture
/// `two_phase.rs` uses, each party is an informee of both tops, so a broadcast
/// and an addressed send deliver the same views and nothing distinguishes them.
async fn two_roots_one_of_which_is_bobs_alone() -> Vec<View> {
    let mut own = InMemoryContracts::new();
    own.insert(fixture_package("disclosure"), "a#0", CodeRef::new("disclosure", "Private"), private_args("alice", 10),
        &["alice"], &[]);
    own.insert(fixture_package("disclosure"), "b#0", CodeRef::new("disclosure", "Private"), private_args("bob", 20),
        &["bob"], &[]);
    let mut ix = ContractIndex::new();
    ix.insert(input("a#0", "alice", 10));
    ix.insert(input("b#0", "bob", 20));

    let tx = interp()
        .with_reader(Arc::new(own))
        .run_commands(vec![p("alice"), p("bob")], Seed([31u8; 32]),
            &[reveal("a#0", "bob"), reveal("b#0", "bob")]).await
        .unwrap();
    decompose(&tx, &ix).unwrap()
}

fn all_view_hashes(v: &View, out: &mut BTreeSet<Hash>) {
    out.insert(view_hash(v));
    for s in &v.subviews {
        all_view_hashes(&s.view, out);
    }
}

/// Every view hash this subscriber actually received, read off the wire. It
/// decodes each envelope rather than searching its bytes: a byte search for
/// `"alice"` would pass on an envelope carrying her data under another encoding,
/// and fail on one that names her legitimately as a submitter.
async fn views_delivered_to(rx: &mut mpsc::Receiver<SequencedMessage>) -> BTreeSet<Hash> {
    let msg = rx.recv().await.expect("the sequencer delivered the request");
    let mut seen = BTreeSet::new();
    for env in &msg.envelopes {
        // The informee tree is addressed to the mediator, so it is not here. A
        // payload that decodes as neither is a fault this test should not hide.
        let decoded = decode_view_envelope_bytes(&env.payload)
            .expect("a participant's envelope carries views");
        for top in &decoded.tops {
            all_view_hashes(&top.view, &mut seen);
        }
    }
    seen
}

#[tokio::test]
async fn no_party_data_travels_in_an_envelope_addressed_elsewhere() {
    let views = two_roots_one_of_which_is_bobs_alone().await;
    let topo = Topology::parse(PARTY_MAP).unwrap();
    let submitters = vec![p("alice"), p("bob")];

    // The fixture's own claim, asserted before the wire is read. If `decompose`
    // ever folds these into one top, the test below would compare two identical
    // sets and pass while proving nothing.
    let mut alices: BTreeSet<Hash> = BTreeSet::new();
    all_view_hashes(&views[0], &mut alices);
    let mut bobs_alone: BTreeSet<Hash> = BTreeSet::new();
    all_view_hashes(&views[1], &mut bobs_alone);
    assert!(alices.is_disjoint(&bobs_alone), "the two tops must share no view");
    assert!(
        !views[1].informees.iter().any(|i| i.party == p("alice")),
        "top 1 must be bob's alone, or there is nothing to leak: {:?}",
        views[1].informees
    );

    let handle = SequencerHandle::spawn(1024);
    let mut alice_node = handle.subscribe("alice-node".to_string()).await;
    let mut bob_node = handle.subscribe("bob-node".to_string()).await;

    let (_root, envelopes) = altcanton_participant::request::confirmation_request(
        &views, &submitters, altcanton_chain::wall_clock_micros(), &topo, u64::MAX, MEDIATOR,
        &altcanton_model::DomainId::default_domain(), &altcanton_validation::testing::member_key("alice-node"),
    )
    .unwrap();
    handle.submit("alice-node".to_string(), envelopes).await.unwrap();

    let to_alice = views_delivered_to(&mut alice_node).await;
    let to_bob = views_delivered_to(&mut bob_node).await;

    // The criterion. Alice's node hosts no informee of top 1, so no view of it
    // may reach her — subview included, because §6.5 sends a top whole.
    assert!(
        to_alice.is_disjoint(&bobs_alone),
        "a view of a top alice hosts no informee of reached her node: {:?}",
        to_alice.intersection(&bobs_alone).collect::<Vec<_>>()
    );

    // And the control, without which the assertion above passes on a node that
    // received nothing at all.
    assert!(to_alice.is_superset(&alices),
        "alice must still receive the top she confirms, and its subview with it");
    assert!(to_bob.is_superset(&bobs_alone), "bob must receive his own top");
    assert!(to_bob.is_superset(&alices),
        "bob is a plain informee of top 0's core view, so §6.5 sends him that top whole");
}
