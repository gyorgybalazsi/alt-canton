//! §10's aggregation events, read back as the JSON a real subscriber writes.
//!
//! One test in this file on purpose: `set_global_default` takes effect once per
//! process, and an integration-test file compiles to its own binary. A second
//! test here would write into the same buffer and break these counts.

use altcanton_validation::testing::{keyed, signed_response};
use altcanton_model::transaction::Create;
use altcanton_model::{fm, CodeRef, ContractId, NonEmpty, PartyId, Seed, Topology};
use altcanton_sync::mediator::{Aggregator, ConfirmationResponse, ViewResponse};
use altcanton_validation::hash::Hash;
use altcanton_validation::informee::{informee_tree, InformeeTree};
use altcanton_validation::reason::{ReasonCode, ViewRejection};
use altcanton_validation::view::{Anchor, CoreAction, CoreExercise, CoreKind, Informee, Role,
    Subview, View};
use std::io::Write;
use std::sync::{Arc, Mutex};

/// A writer the test can read back. `tracing_subscriber` accepts any
/// `Fn() -> impl Write` as its writer factory, so a clone per event is enough.
#[derive(Clone)]
struct Buffer(Arc<Mutex<Vec<u8>>>);

impl Write for Buffer {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().write(bytes)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}


/// Piece 5-2: `a.on_response(r, t)` with `r` signed by its sender's member key
/// and `t` keyed, so a test of the aggregation reaches the aggregation. The
/// signature check itself has tests of its own.
fn respond(a: &mut Aggregator, r: &ConfirmationResponse, t: &Topology) -> Vec<altcanton_sync::mediator::Ignored> {
    a.on_response(&signed_response(r.clone(), &altcanton_model::DomainId::default_domain()),
        &keyed(t.clone()))
}
fn events(buffer: &Buffer) -> Vec<serde_json::Value> {
    let captured = String::from_utf8(buffer.0.lock().unwrap().clone()).unwrap();
    captured
        .lines()
        .map(|line| serde_json::from_str(line).expect("every line is one JSON object"))
        .collect()
}

fn with_message<'a>(events: &'a [serde_json::Value], message: &str) -> Vec<&'a serde_json::Value> {
    events.iter().filter(|e| e["fields"]["message"] == message).collect()
}

fn p(s: &str) -> PartyId { PartyId(s.into()) }
fn seed(b: u8) -> Seed { Seed([b; 32]) }

fn create(id: &str) -> CoreKind {
    CoreKind::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
        contract_id: ContractId(id.into()), code_ref: CodeRef::new("m", "T"),
        signatories: NonEmpty::one(p("bob")), observers: vec![], arguments: fm!{"n" => 1i64},
    })
}

fn exercise(target: &str) -> CoreKind {
    CoreKind::Exercise(CoreExercise {
        target: ContractId(target.into()), choice: "Do".into(),
        actors: NonEmpty::one(p("alice")), choice_observers: vec![], argument: fm!{},
        consuming: false,
        interface: None,
    })
}

/// One root view alice confirms, with one subview bob confirms. Two views and
/// two participants, which is the smallest shape where "every view approves"
/// differs from "one view approves".
fn views() -> Vec<View> {
    vec![View {
        core: vec![CoreAction { node_seed: seed(1), parent: None, kind: exercise("t") }],
        inputs: vec![],
        informees: vec![Informee { party: p("alice"), role: Role::Confirming }],
        threshold: 1,
        subviews: vec![Subview {
            anchor: Anchor { core_index: 0, position: 0 },
            view: View {
                core: vec![CoreAction { node_seed: seed(2), parent: None, kind: create("c0") }],
                inputs: vec![],
                informees: vec![Informee { party: p("bob"), role: Role::Confirming }],
                threshold: 1,
                subviews: vec![],
            },
        }],
    }]
}

fn tree() -> InformeeTree { informee_tree(&views(), &[p("alice")], LT) }

fn topo() -> Topology {
    Topology::from_pairs([
        (p("alice"), "participant-a".to_string()),
        (p("bob"), "participant-b".to_string()),
    ])
}

fn answer(sender: &str, root: Hash, view: Hash, party: &str, approve: bool)
    -> ConfirmationResponse
{
    ConfirmationResponse { signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]),
        sender: sender.to_string(), root_hash: root,
        views: vec![ViewResponse {
            view_hash: view, parties: vec![p(party)], approve,
            reason: if approve { None } else {
                Some(ViewRejection::new(ReasonCode::Conformance, "tampered core")) },
        }],
    }
}

/// §10: each entry the mediator ignores is a fault worth reporting. Each writes
/// a warning, and none may change a verdict. All four `Ignored` variants appear
/// here, because each has its own arm in `Aggregator::warn` and an arm no test
/// reaches is an arm that can go silent unnoticed.
///
/// The assertion is on `node` as a field of its own. A span is a convenience and
/// the field is the guarantee: a filter that names targets disables every target
/// it does not name, and an event relying on span context arrives anonymous.
#[test]
fn every_ignored_entry_writes_a_warning_naming_the_mediator() {
    let buffer = Buffer(Arc::new(Mutex::new(Vec::new())));
    let writer = buffer.clone();
    let subscriber = tracing_subscriber::fmt()
        .json()
        .with_current_span(true)
        .with_span_list(true)
        .with_env_filter(tracing_subscriber::EnvFilter::new("altcanton_sync=debug"))
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::set_global_default(subscriber).unwrap();

    let t = tree();
    let (root, v0) = (t.root_hash, t.views[0].view_hash);
    let mut a = Aggregator::start("mediator", &altcanton_model::DomainId::default_domain(), &t, &topo(), 10, 0, 5, 0, 500);
    respond(&mut a, &answer("participant-a", root, v0, "alice", true), &topo());
    respond(&mut a, &answer("participant-a", root, v0, "alice", true), &topo());
    respond(&mut a, &answer("participant-a", root, Hash([9u8; 32]), "alice", true), &topo());
    respond(&mut a, &answer("participant-b", root, v0, "alice", true), &topo());
    respond(&mut a, &answer("participant-a", Hash([8u8; 32]), v0, "alice", true), &topo());

    let captured = events(&buffer);
    for message in ["duplicate response entry",
                    "response names a view this mediator does not know",
                    "response names a party this sender may not answer for",
                    "response names another transaction"] {
        let hits = with_message(&captured, message);
        assert_eq!(hits.len(), 1, "expected exactly one {message:?}");
        assert_eq!(hits[0]["fields"]["node"], "mediator");
    }
    assert!(a.verdict().is_none(), "no ignored entry changed the verdict");
}

/// A ledger time for a request built by hand (the ledger time design, L2). The mediator
/// checks no time, and a test that runs the recipient tolerance check says so.
const LT: i64 = 1_764_000_000_000_000;
