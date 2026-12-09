//! §11's verdict audit, run against the body the mediator actually addresses.
//!
//! **This is the test that catches a narrowing that went too far.** Check 2
//! quantifies over every view a participant received, and a `narrow` that
//! dropped one of their counted entries would make every transaction reject
//! with `verdict_evidence`. `mediator_aggregation.rs`'s agreement test pins the
//! recipient map against `envelope_for`; this pins the consequence.
//!
//! It lives here rather than in `altcanton-participant`'s `two_phase.rs`
//! because `altcanton-participant` runs as its own suite group at
//! `--test-threads=1` behind Docker, so the same test is slower there.

use altcanton_model::transaction::Create;
use altcanton_model::{fm, CodeRef, ContractId, NonEmpty, PartyId, Seed, Topology};
use altcanton_participant::apply::{audit_verdict, Pending, VoteRule};
use altcanton_participant::confirm::views_in_order;
use altcanton_proto::confirmation::decode_verdict_bytes;
use altcanton_proto::{Envelope, SequencedMessage};
use altcanton_sync::config::MediatorConfig;
use altcanton_sync::mediator::{self, ConfirmationResponse, Verdict, ViewResponse};
use altcanton_sync::SequencerHandle;
use altcanton_validation::envelope_for;
use altcanton_validation::hash::view_hash;
// **No `Hash` import.** Every use of the type here is inferred — `confirming_by_view`
// from `BTreeMap::new()`, `root_hash` from `env`. Importing it is an unused_imports
// warning, and this plan's Global Constraints forbid an eighth clippy location.
use altcanton_model::DomainId;
use altcanton_validation::informee::{informee_tree, InformeeTree};
use altcanton_validation::testing::{keyed, signed_response, signed_tree, topology_key};
use altcanton_validation::view::{Anchor, CoreAction, CoreExercise, CoreKind, Informee, Role,
    Subview, View};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;
use tokio::sync::mpsc;


/// Piece 5-2: every tree here is p1's, signed with p1's member key.
fn encode_informee_tree_bytes(t: &InformeeTree) -> Vec<u8> {
    altcanton_proto::confirmation::encode_informee_tree_bytes(
        &signed_tree(t.clone(), "p1", &DomainId::default_domain()))
}

/// Piece 5-2: every response here is signed by its own sender's member key.
fn encode_confirmation_response_bytes(r: &ConfirmationResponse) -> Vec<u8> {
    altcanton_proto::confirmation::encode_confirmation_response_bytes(
        &signed_response(r.clone(), &DomainId::default_domain()))
}
fn p(s: &str) -> PartyId { PartyId(s.into()) }
fn seed(b: u8) -> Seed { Seed([b; 32]) }

/// One root alice confirms, with one subview bob confirms. p1 receives both,
/// and is an informee of only the first — the shape whose counted entries a
/// too-narrow map would drop.
fn nested_views() -> Vec<View> {
    vec![View {
        core: vec![CoreAction {
            node_seed: seed(1), parent: None,
            kind: CoreKind::Exercise(CoreExercise {
                target: ContractId("t".into()), choice: "Do".into(),
                actors: NonEmpty::one(p("alice")), choice_observers: vec![], argument: fm!{},
                consuming: false,
                interface: None,
            }),
        }],
        inputs: vec![],
        informees: vec![Informee { party: p("alice"), role: Role::Confirming }],
        threshold: 1,
        subviews: vec![Subview {
            anchor: Anchor { core_index: 0, position: 0 },
            view: View {
                core: vec![CoreAction {
                    node_seed: seed(2), parent: None,
                    kind: CoreKind::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
                        contract_id: ContractId("c0".into()), code_ref: CodeRef::new("m", "T"),
                        signatories: NonEmpty::one(p("bob")), observers: vec![],
                        arguments: fm!{"n" => 1i64},
                    }),
                }],
                inputs: vec![],
                informees: vec![Informee { party: p("bob"), role: Role::Confirming }],
                threshold: 1,
                subviews: vec![],
            },
        }],
    }]
}

fn config() -> MediatorConfig {
    MediatorConfig {
        mediator: "mediator".to_string(),
        parties: keyed(Topology::from_pairs([
            (p("alice"), "p1".to_string()),
            (p("bob"), "p2".to_string()),
        ])).into(),
        confirmation_timeout_ms: 30_000,
        deadline_backstop_ms: 30_000,
        topology_key: None,
        domain: DomainId::default_domain(),
        signers: topology_key().into(),
        limits: altcanton_sync::MediatorLimits::default(),
    }
}

async fn read_verdict(rx: &mut mpsc::Receiver<SequencedMessage>) -> Verdict {
    let read = async {
        while let Some(msg) = rx.recv().await {
            for env in &msg.envelopes {
                if let Ok(v) = decode_verdict_bytes(&env.payload) { return v; }
            }
        }
        panic!("the sequencer closed before a verdict arrived");
    };
    tokio::time::timeout(Duration::from_secs(5), read).await.expect("a verdict within 5s")
}

/// The `Pending` a participant hosting `parties` would have recorded for this
/// transaction: `confirming_by_view` over every view it received, which is what
/// `ApplyState::on_envelope` builds from `views_in_order` per top.
fn pending_for(views: &[View], submitters: &[PartyId], parties: &BTreeSet<PartyId>) -> Pending {
    let env = envelope_for(views, submitters, LT, parties);
    let mut confirming_by_view = BTreeMap::new();
    for top in &env.tops {
        for v in views_in_order(&top.view) {
            let confirmers: Vec<PartyId> = v.informees.iter()
                .filter(|i| i.role == Role::Confirming).map(|i| i.party.clone()).collect();
            confirming_by_view.insert(view_hash(v), confirmers);
        }
    }
    // Piece 6, H10: each confirming party's rule, read from the mediator's own
    // topology, so the audit checks the host each counted entry names.
    let topo = Topology::from_pairs([(p("alice"), "p1".to_string()), (p("bob"), "p2".to_string())]);
    let rules = confirming_by_view.values().flatten()
        .map(|q: &PartyId| (q.clone(), VoteRule::of(&topo, q, 0))).collect();
    Pending {
        node: "p1".into(),
        rules,
        overrulable: Vec::new(),
        root_hash: env.root_hash,
        submitters: submitters.to_vec(),
        request_signature: altcanton_model::Signature::unsigned(),
        party_signatures: vec![],
        passed: Vec::new(),
        discarded: Vec::new(),
        // Check 3 reads this. The test fills in what p1 sent: since piece 6
        // an entry in p1's name that p1 never sent is evidence.
        sent: Vec::new(),
        ledger_time: None,
        hosted: BTreeSet::new(),
        confirming_by_view,
        dropped: Vec::new(),
        reassignment: None,
        request_seq: None,
    }
}

/// **§11's check 2, against the body the mediator addressed.** p1 received the
/// subview it is no informee of, so check 2 demands bob's entry for it. A
/// `narrow` that filtered on "the views p1 is an informee of" would drop that
/// entry, and this audit would reject every transaction with
/// `verdict_evidence`.
#[tokio::test]
async fn a_narrowed_verdict_satisfies_the_audit_of_the_recipient_it_was_narrowed_to() {
    let handle = SequencerHandle::spawn(1024);
    let mut p1 = handle.subscribe("p1".into()).await;
    let cfg = config();
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));

    let views = nested_views();
    let submitters = [p("alice")];
    let tree = informee_tree(&views, &submitters, LT);
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
        encode_informee_tree_bytes(&tree))]).await.unwrap();
    for v in &tree.views {
        let party = v.informees[0].party.clone();
        let sender = if party == p("alice") { "p1" } else { "p2" };
        let response = ConfirmationResponse { signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]),
            sender: sender.into(),
            root_hash: tree.root_hash,
            views: vec![ViewResponse {
                view_hash: v.view_hash, parties: vec![party], approve: true, reason: None,
            }],
        };
        handle.submit(sender.into(), vec![Envelope::to(vec!["mediator".into()],
            encode_confirmation_response_bytes(&response))]).await.unwrap();
    }

    let verdict = read_verdict(&mut p1).await;
    assert!(verdict.approve, "{verdict:?}");

    let mut pending = pending_for(&views, &submitters, &BTreeSet::from([p("alice")]));
    // What p1 sent, since piece 6's check 3 refuses an entry in p1's name that
    // p1 never sent.
    pending.sent = tree.views.iter().filter(|v| v.informees[0].party == p("alice"))
        .map(|v| ViewResponse { view_hash: v.view_hash, parties: vec![p("alice")], approve: true, reason: None })
        .collect();
    // The fixture must give check 2 something to quantify over, or an `Ok`
    // below would mean the loop ran zero times.
    assert_eq!(pending.confirming_by_view.len(), 2,
        "p1 received both views, and check 2 quantifies over both");
    // The `Ok` payload is the views the verdict did not credit. An empty vec is
    // what "the mediator addressed exactly what the submitter sent" looks like,
    // and it is the half of this assertion that pins the two selections
    // agreeing rather than merely not rejecting.
    assert_eq!(audit_verdict(&verdict, &pending), Ok(Vec::new()),
        "the body the mediator addressed p1 must satisfy p1's own audit, omitting nothing");
}

/// **A plain informee is a recipient.** It receives an envelope, records a
/// `Pending` and takes a lock, so a recipient map built from confirming
/// informees alone would leave it waiting for ever. carol confirms nothing here
/// and hosts on p3.
#[tokio::test]
async fn a_plain_informees_participant_receives_the_verdict() {
    let handle = SequencerHandle::spawn(1024);
    let mut p3 = handle.subscribe("p3".into()).await;
    let mut cfg = config();
    cfg.parties = keyed(Topology::from_pairs([
        (p("alice"), "p1".to_string()),
        (p("bob"), "p2".to_string()),
        (p("carol"), "p3".to_string()),
    ])).into();
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));

    // carol joins the root view as a plain informee, so no response ever names
    // her and §10 never waits for her.
    let mut views = nested_views();
    views[0].informees.push(Informee { party: p("carol"), role: Role::Plain });
    let submitters = [p("alice")];
    let tree = informee_tree(&views, &submitters, LT);
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
        encode_informee_tree_bytes(&tree))]).await.unwrap();
    for v in &tree.views {
        let party = v.informees.iter()
            .find(|i| i.role == Role::Confirming).expect("every view has one").party.clone();
        let sender = if party == p("alice") { "p1" } else { "p2" };
        let response = ConfirmationResponse { signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]),
            sender: sender.into(),
            root_hash: tree.root_hash,
            views: vec![ViewResponse {
                view_hash: v.view_hash, parties: vec![party], approve: true, reason: None,
            }],
        };
        handle.submit(sender.into(), vec![Envelope::to(vec!["mediator".into()],
            encode_confirmation_response_bytes(&response))]).await.unwrap();
    }

    let verdict = read_verdict(&mut p3).await;
    assert!(verdict.approve, "{verdict:?}");
    assert_eq!(verdict.root_hash, tree.root_hash);
}

/// A ledger time for a request built by hand (the ledger time design, L2). The mediator
/// checks no time, and a test that runs the recipient tolerance check says so.
const LT: i64 = 1_764_000_000_000_000;
