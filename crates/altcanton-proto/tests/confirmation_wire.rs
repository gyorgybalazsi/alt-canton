use altcanton_proto::confirmation_proto as conf;

// The messages exist with §7.2's shape. A field this test names and the proto
// lacks is a compile error, which is the point: §7.2 fixes the field numbers and
// the plan must not quietly drift from them.
#[test]
fn the_confirmation_messages_have_seventy_twos_shape() {
    let step = conf::AncestorStep {
        core_hash: vec![0; 32],
        inputs_hash: vec![1; 32],
        informee_hash: vec![2; 32],
        anchors_hash: vec![3; 32],
        subview_hashes: vec![vec![4; 32]],
    };
    assert_eq!(step.subview_hashes.len(), 1);

    let informee = conf::Informee { party: "alice".into(), confirming: true };
    assert!(informee.confirming);

    let reason = conf::RejectReason { code: "conflict".into(), detail: "locked".into() };
    assert_eq!(reason.code, "conflict");

    let counted = conf::CountedResponse {
        view_hash: vec![5; 32],
        party: "bob".into(),
        approve: false,
        participant: "p2".into(),
    };
    assert!(!counted.approve);
}

use altcanton_model::transaction::{Create, Fetch, InterfaceRef};
use altcanton_model::{fm, CodeRef, ContractId, NonEmpty, PartyId, Seed};
use altcanton_proto::codec::CodecError;
use altcanton_proto::confirmation::{
    decode_confirmation_response_bytes, decode_informee_tree_bytes, decode_verdict,
    decode_verdict_bytes, decode_view_envelope, decode_view_envelope_bytes, decode_informee_tree,
    encode_confirmation_response_bytes, encode_informee_tree, encode_informee_tree_bytes, encode_verdict,
    encode_verdict_bytes, encode_view_envelope, encode_view_envelope_bytes,
};
use altcanton_validation::confirmation::{
    ConfirmationResponse, CountedResponse, Verdict, ViewResponse,
};
use altcanton_validation::hash::{view_hash, Hash};
use altcanton_validation::informee::{informee_tree, InformeeTree};
use altcanton_validation::reason::{ReasonCode, ViewRejection};
use altcanton_validation::spine::{envelope_for, ViewEnvelope};
use altcanton_validation::view::{
    Anchor, CoreAction, CoreExercise, CoreKind, Informee, InputContract, Role, Subview, View,
};
use std::collections::BTreeSet;

fn p(s: &str) -> PartyId { PartyId(s.into()) }
fn seed(b: u8) -> Seed { Seed([b; 32]) }

/// An interface reference (#264, I6) with a package of no zero byte, so a dropped package
/// cannot pass for it, and a module and name unlike any template's in the fixtures.
fn iface(name: &str, b: u8) -> Option<InterfaceRef> {
    Some(InterfaceRef { code_ref: CodeRef::new("asset", name), package: altcanton_model::PackageId([b; 32]) })
}

/// One input the core's exercise targets. A recipient is often an informee
/// through `actors` alone and has never stored the target, so the view carries
/// it (§6.3 item 3). The codec must round-trip its field map.
fn input(id: &str) -> InputContract {
    InputContract { salt: altcanton_model::Salt([3; 32]), created_at: 1_764_000_123_456_789, package: altcanton_model::PackageId([7; 32]),
        contract_id: ContractId(id.into()),
        code_ref: CodeRef::new("m", "T"),
        signatories: vec![p("alice")],
        observers: vec![p("bob")],
        arguments: fm!{"amount" => 5i64, "memo" => "hi"},
    }
}

/// Carol's view, which hangs under bob's as a subview. A maximal view travels
/// with its subviews inside it, so this is the only way a `conf::Subview`
/// reaches the codec at all.
fn nested_view() -> View {
    View {
        core: vec![CoreAction {
            node_seed: seed(5),
            parent: None,
            kind: CoreKind::Exercise(CoreExercise {
                target: ContractId("t2".into()),
                choice: "Ack".into(),
                actors: NonEmpty::one(p("carol")),
                choice_observers: vec![],
                argument: fm!{"ok" => true},
                consuming: false,
                interface: None,
            }),
        }],
        inputs: vec![input("t2")],
        informees: vec![Informee { party: p("carol"), role: Role::Confirming }],
        threshold: 1,
        subviews: vec![],
    }
}

/// Bob's view: an exercise on `t0`, a second exercise folded under it, and a
/// create and a subview hanging under that second one. The create's anchor is
/// what exercises `CoreAction.has_parent`; the first exercise's `None` is what
/// exercises the other branch.
///
/// **Two anchor fields carry a non-zero value on purpose.** The create hangs
/// from core index 1, and the subview hangs at position 1 of core index 1. A
/// dropped `parent_index`, `anchor_core_index` or `anchor_position` decodes back
/// to zero, so a fixture whose every anchor is `{0, 0}` cannot tell a preserved
/// field from a dropped one.
fn folded_view() -> View {
    View {
        core: vec![
            CoreAction {
                node_seed: seed(2),
                parent: None,
                kind: CoreKind::Exercise(CoreExercise {
                    target: ContractId("t0".into()),
                    choice: "Do".into(),
                    actors: NonEmpty::one(p("bob")),
                    choice_observers: vec![p("carol")],
                    argument: fm!{"n" => 3i64},
                    consuming: true,
                    interface: None,
                }),
            },
            CoreAction {
                node_seed: seed(6),
                parent: Some(Anchor { core_index: 0, position: 0 }),
                kind: CoreKind::Exercise(CoreExercise {
                    target: ContractId("t1".into()),
                    choice: "Inner".into(),
                    actors: NonEmpty::one(p("bob")),
                    choice_observers: vec![],
                    argument: fm!{"n" => 7i64},
                    consuming: false,
                    // Set, so a dropped `CoreExercise.interface` decodes to `None` and fails
                    // the round trip; the other exercises keep `None` for the absent branch.
                    interface: iface("Asset", 9),
                }),
            },
            CoreAction {
                node_seed: seed(3),
                parent: Some(Anchor { core_index: 1, position: 0 }),
                kind: CoreKind::Create(Create { salt: altcanton_model::Salt([3; 32]), created_at: 1_764_000_123_456_789, package: altcanton_model::PackageId([7; 32]),
                    contract_id: ContractId("c0".into()),
                    code_ref: CodeRef::new("m", "T"),
                    signatories: NonEmpty::one(p("bob")),
                    // Non-empty deliberately: carol is already this view's
                    // plain informee, and an empty list here is what a
                    // dropped `observers` field would decode back to as well.
                    observers: vec![p("carol")],
                    arguments: fm!{"n" => 4i64},
                }),
            },
            // The third `CoreKind`, otherwise unexercised by any fixture: without it
            // the codec's `Fetch` arm round-trips nothing and no test would notice.
            CoreAction {
                node_seed: seed(4),
                parent: Some(Anchor { core_index: 0, position: 1 }),
                kind: CoreKind::Fetch(Fetch {
                    target: ContractId("t0".into()),
                    actors: NonEmpty::one(p("bob")),
                    // Another interface and build than the exercise's, so the two cannot be
                    // swapped unnoticed.
                    interface: iface("Holding", 10),
                }),
            },
        ],
        inputs: vec![input("t0"), input("t1")],
        informees: vec![
            Informee { party: p("bob"), role: Role::Confirming },
            Informee { party: p("carol"), role: Role::Plain },
        ],
        threshold: 1,
        subviews: vec![Subview {
            anchor: Anchor { core_index: 1, position: 1 },
            view: nested_view(),
        }],
    }
}

/// Alice's root, holding bob's view. `envelope_for` with parties {bob} then
/// gives bob's view a spine of length one, so the codec's `AncestorStep` arm is
/// reached.
fn root_view() -> View {
    View {
        core: vec![CoreAction {
            node_seed: seed(1),
            parent: None,
            kind: CoreKind::Exercise(CoreExercise {
                target: ContractId("r0".into()),
                choice: "Run".into(),
                actors: NonEmpty::one(p("alice")),
                choice_observers: vec![],
                argument: fm!{},
                consuming: false,
                interface: None,
            }),
        }],
        inputs: vec![input("r0")],
        informees: vec![Informee { party: p("alice"), role: Role::Confirming }],
        threshold: 1,
        subviews: vec![Subview {
            anchor: Anchor { core_index: 0, position: 0 },
            view: folded_view(),
        }],
    }
}

fn envelope_fixture() -> ViewEnvelope {
    let bob: BTreeSet<PartyId> = [p("bob")].into_iter().collect();
    // A signature of no zero byte, so a dropped field cannot pass for it.
    // Two party signatures with distinct values: a repeated field is not self-defending.
    ViewEnvelope { request_signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]),
        party_signatures: vec![(p("carol"), altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([7; 32]), [7; 64])), (p("dave"), altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([8; 32]), [8; 64]))],
        ..envelope_for(&[root_view()], &[p("alice")], LT, &bob) }
}

// A round trip must be the identity on the whole envelope, not on a summary of
// it. §9's check 1 recomputes every view hash from the content that arrives, so
// a field the codec drops changes a hash and rejects the transaction.
#[test]
fn a_view_envelope_round_trips_whole() {
    let envelope = envelope_fixture();
    let back = decode_view_envelope_bytes(&encode_view_envelope_bytes(&envelope)).unwrap();
    assert_eq!(back, envelope);
}

// The hashes are what the round trip is for. Asserting equality of the struct
// alone would stay green if two fields swapped places inside one view.
#[test]
fn a_round_tripped_view_hashes_to_the_same_value() {
    let envelope = envelope_fixture();
    let back = decode_view_envelope_bytes(&encode_view_envelope_bytes(&envelope)).unwrap();
    for (a, b) in envelope.tops.iter().zip(back.tops.iter()) {
        assert_eq!(view_hash(&a.view), view_hash(&b.view));
    }
    assert_eq!(back.root_hash, envelope.root_hash);
}

// Decoding takes bytes off the sequencer stream, so every field is untrusted.
// proto3 cannot constrain the length of `bytes`, and a 32-byte hash is the one
// length every check below depends on.
#[test]
fn a_hash_of_the_wrong_length_is_rejected() {
    let mut wire = encode_view_envelope(&envelope_fixture());
    wire.root_hash = vec![0; 31];
    assert!(matches!(
        decode_view_envelope(&wire),
        Err(CodecError::BadHashLength(31))
    ));
}

// proto3 makes every `oneof` optional on the wire. A core action with no kind is
// a message the model has no shape for.
#[test]
fn a_core_action_with_no_kind_is_rejected() {
    let mut wire = encode_view_envelope(&envelope_fixture());
    wire.tops[0].view.as_mut().unwrap().core[0].kind = None;
    assert!(matches!(
        decode_view_envelope(&wire),
        Err(CodecError::MissingField("CoreAction.kind"))
    ));
}

// `CoreExercise.actors` is a `NonEmpty` in the model, and proto3 cannot say so.
#[test]
fn an_exercise_with_no_actors_is_rejected() {
    let mut wire = encode_view_envelope(&envelope_fixture());
    let core = &mut wire.tops[0].view.as_mut().unwrap().core[0];
    match core.kind.as_mut().unwrap() {
        altcanton_proto::confirmation_proto::core_action::Kind::Exercise(ex) => ex.actors.clear(),
        other => panic!("the fixture's first core action is an exercise, got {other:?}"),
    }
    assert!(matches!(
        decode_view_envelope(&wire),
        Err(CodecError::EmptyPartySet("CoreExercise.actors"))
    ));
}

// The tree fixture reuses Task 8's views, so the two halves of the codec are
// tested against one shape.
fn tree_fixture() -> InformeeTree {
    InformeeTree { request_signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]), ..informee_tree(&[root_view()], &[p("alice")], LT) }
}

#[test]
fn an_informee_tree_round_trips_whole() {
    let tree = tree_fixture();
    let back = decode_informee_tree_bytes(&encode_informee_tree_bytes(&tree)).unwrap();
    assert_eq!(back, tree);
}

// The sender is not in the body. It comes from the sequencer's own
// `SequencedMessage.sender`, so a decode has to be handed it.
#[test]
fn a_response_takes_its_sender_from_the_sequenced_message() {
    let r = ConfirmationResponse { signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]),
        sender: "participant-a".into(),
        root_hash: Hash([7; 32]),
        views: vec![
            ViewResponse {
                view_hash: Hash([8; 32]),
                parties: vec![PartyId("alice".into())],
                approve: true,
                reason: None,
            },
            // Both states of `reason`, deliberately, for the same reason the
            // verdict's `counted` carries both `approve` states: a fixture whose
            // only `reason` is `None` cannot tell a dropped reason from a
            // preserved one.
            ViewResponse {
                view_hash: Hash([9; 32]),
                parties: vec![PartyId("bob".into())],
                approve: false,
                reason: Some(ViewRejection::new(ReasonCode::Conflict, "contract c0 is locked")),
            },
        ],
    };
    let back = decode_confirmation_response_bytes(
        &encode_confirmation_response_bytes(&r),
        "participant-a",
    )
    .unwrap();
    assert_eq!(back, r);

    let other = decode_confirmation_response_bytes(
        &encode_confirmation_response_bytes(&r),
        "participant-b",
    )
    .unwrap();
    assert_eq!(other.sender, "participant-b", "the sequencer's sender wins");
}

#[test]
fn a_verdict_round_trips_with_its_evidence() {
    let v = Verdict { signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]),
        root_hash: Hash([1; 32]),
        approve: false,
        reason: Some(ViewRejection::new(ReasonCode::Conflict, "contract c0 is locked")),
        counted: vec![
            CountedResponse {
                view_hash: Hash([2; 32]),
                party: PartyId("bob".into()),
                participant: "p2".into(),
                approve: false,
            },
            // Both states, deliberately. With one entry the round trip cannot
            // tell a dropped `approve` from a preserved one, because a decode
            // that always reads `false` reproduces a `false` entry exactly.
            // Piece 6, H10: a second host of the same party, so a decode that
            // dropped or merged `participant` cannot reproduce both entries.
            CountedResponse {
                view_hash: Hash([2; 32]),
                party: PartyId("carol".into()),
                participant: "p3".into(),
                approve: true,
            },
            CountedResponse {
                view_hash: Hash([2; 32]),
                party: PartyId("carol".into()),
                participant: "p4".into(),
                approve: true,
            },
        ],
        reject_view_hash: None,
    };
    let back = decode_verdict_bytes(&encode_verdict_bytes(&v)).unwrap();
    assert_eq!(back, v);
}

/// Piece 6, H10: an empty `participant` is what a dropped field decodes to, and
/// it is refused rather than read as some host.
#[test]
fn a_counted_entry_without_its_host_is_refused() {
    let v = Verdict { signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]), root_hash: Hash([1; 32]), approve: true, reason: None,
        counted: vec![CountedResponse { view_hash: Hash([2; 32]), party: PartyId("bob".into()),
            participant: "p2".into(), approve: true }],
        reject_view_hash: None };
    let mut wire = encode_verdict(&v);
    wire.counted[0].participant.clear();
    assert_eq!(decode_verdict(&wire), Err(CodecError::MissingField("CountedResponse.participant")));
}

// §7.2's set is closed, and both the mediator's aggregation and §11's warnings
// key on the code. A code outside the set has nothing to key on, so it is a
// malformed message rather than one to pass along.
#[test]
fn a_reject_reason_outside_the_closed_set_is_rejected() {
    let mut wire = encode_verdict(&Verdict { signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]),
        root_hash: Hash([1; 32]),
        approve: false,
        reason: Some(ViewRejection::new(ReasonCode::Timeout, "no answer")),
        counted: vec![],
        reject_view_hash: None,
    });
    wire.reason.as_mut().unwrap().code = "made_up".into();
    assert!(matches!(
        decode_verdict(&wire),
        Err(CodecError::UnknownReasonCode(c)) if c == "made_up"
    ));
}

// proto3 has no null. An approving verdict carries no reason, and an unset
// message field is how that travels.
#[test]
fn an_approving_verdict_carries_no_reason() {
    let v = Verdict { signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]), root_hash: Hash([3; 32]), approve: true, reason: None, counted: vec![],
        reject_view_hash: None };
    let wire = encode_verdict(&v);
    assert!(wire.reason.is_none());
    assert_eq!(decode_verdict(&wire).unwrap(), v);
}

// §7.1's per-recipient narrowing gates a participant's reject detail on this
// field, so a verdict that lost it would hand the detail to every recipient.
// **The `Some` fixture is the one that proves the field travels.** An absent
// `optional bytes` decodes to `None`, which is exactly what a dropped field
// produces, so a `None`-only fixture would prove nothing — the rule this file
// already follows for `CountedResponse.approve`.
#[test]
fn a_verdict_carries_the_view_whose_rejection_settled_it() {
    let v = Verdict { signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]),
        root_hash: Hash([1; 32]),
        approve: false,
        reason: Some(ViewRejection::new(ReasonCode::Grounding, "core action 0 needs authority")),
        counted: vec![CountedResponse {
            view_hash: Hash([2; 32]),
            party: PartyId("bob".into()),
            participant: "p2".into(),
            approve: false,
        }],
        reject_view_hash: Some(Hash([2; 32])),
    };
    let wire = encode_verdict(&v);
    assert_eq!(wire.reject_view_hash.as_deref(), Some(&[2u8; 32][..]),
        "the encoder must write the field, not merely accept it");
    assert_eq!(decode_verdict_bytes(&encode_verdict_bytes(&v)).unwrap(), v);
}

// A rejection the mediator authored names no view: §13's timeout, or a tree
// that failed §10's shape checks. The field is absent rather than an empty byte
// string, because `hash_of` refuses anything that is not 32 bytes.
#[test]
fn a_mediator_authored_rejection_carries_no_view_hash() {
    let v = Verdict { signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]),
        root_hash: Hash([3; 32]),
        approve: false,
        reason: Some(ViewRejection::new(ReasonCode::Timeout, "no verdict by sequence 15")),
        counted: vec![],
        reject_view_hash: None,
    };
    let wire = encode_verdict(&v);
    assert!(wire.reject_view_hash.is_none());
    assert_eq!(decode_verdict(&wire).unwrap(), v);
}

/// Piece 5-2: every signature field is exactly 64 bytes on decode, so a dropped
/// signature (zero bytes) or a cut one fails before any check reads it. One
/// case per message.
#[test]
fn a_signature_of_any_other_width_is_refused() {
    use altcanton_proto::confirmation::{decode_informee_tree, decode_settlement_notice_bytes,
        encode_informee_tree, encode_settlement_notice_bytes};
    use altcanton_validation::confirmation::SettlementNotice;
    use prost::Message;
    let bad = |field: &'static str, len: usize| Err::<(), _>(CodecError::BadLength { field, len });

    let mut wire = encode_view_envelope(&envelope_fixture());
    wire.request_signature = None;
    assert_eq!(decode_view_envelope(&wire).map(|_| ()),
        Err(CodecError::MissingField("ViewEnvelope.request_signature")));
    let mut wire = encode_view_envelope(&envelope_fixture());
    wire.party_signatures[1].signature.as_mut().unwrap().signature.push(0);
    assert_eq!(decode_view_envelope(&wire).map(|_| ()), bad("PartySignature.signature", 65));

    let mut wire = encode_informee_tree(&tree_fixture());
    wire.request_signature.as_mut().unwrap().signature.pop();
    assert_eq!(decode_informee_tree(&wire).map(|_| ()), bad("InformeeTree.request_signature", 63));

    let r = ConfirmationResponse { signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]), sender: "p1".into(), root_hash: Hash([7; 32]),
        views: Vec::new() };
    let mut wire = conf::ConfirmationResponse::decode(encode_confirmation_response_bytes(&r).as_slice()).unwrap();
    wire.signature.as_mut().unwrap().signature.push(0);
    assert_eq!(decode_confirmation_response_bytes(&wire.encode_to_vec(), "p1").map(|_| ()),
        bad("ConfirmationResponse.signature", 65));

    let mut wire = encode_verdict(&Verdict { signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]), root_hash: Hash([3; 32]), approve: true,
        reason: None, counted: vec![], reject_view_hash: None });
    wire.signature.as_mut().unwrap().signature.clear();
    assert_eq!(decode_verdict(&wire).map(|_| ()), bad("Verdict.signature", 0));

    let n = SettlementNotice { signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]), root_hash: Hash([3; 32]), rejected: None };
    let mut wire = conf::SettlementNotice::decode(encode_settlement_notice_bytes(&n).as_slice()).unwrap();
    wire.signature = None;
    assert_eq!(decode_settlement_notice_bytes(&wire.encode_to_vec()).map(|_| ()),
        Err(CodecError::MissingField("SettlementNotice.signature")));
    // And the whole notice, signature included, round trips.
    assert_eq!(decode_settlement_notice_bytes(&encode_settlement_notice_bytes(&n)).unwrap(), n);
}

// Every create and every input names a package, the SHA-256 of a component, so a
// dropped field is 0 bytes and fails decoding rather than naming some default build.
fn first_create(v: &mut conf::FullView) -> Option<&mut altcanton_proto::transaction::Create> {
    if let Some(i) = v.core.iter().position(|a| matches!(a.kind, Some(conf::core_action::Kind::Create(_)))) {
        let Some(conf::core_action::Kind::Create(c)) = v.core[i].kind.as_mut() else { unreachable!() };
        return Some(c);
    }
    v.subviews.iter_mut().find_map(|s| s.view.as_mut().and_then(first_create))
}

fn first_input(v: &mut conf::FullView) -> Option<&mut conf::InputContract> {
    if !v.inputs.is_empty() { return v.inputs.first_mut(); }
    v.subviews.iter_mut().find_map(|s| s.view.as_mut().and_then(first_input))
}

#[test]
fn a_create_with_no_package_is_rejected() {
    let mut wire = encode_view_envelope(&envelope_fixture());
    let view = wire.tops.iter_mut().find_map(|t| t.view.as_mut().and_then(first_create))
        .expect("the fixture holds a create");
    view.package.clear();
    assert!(matches!(
        decode_view_envelope(&wire),
        Err(CodecError::BadLength { field: "Create.package", len: 0 })
    ));
}

#[test]
fn an_input_with_no_package_is_rejected() {
    let mut wire = encode_view_envelope(&envelope_fixture());
    let input = wire.tops.iter_mut().find_map(|t| t.view.as_mut().and_then(first_input))
        .expect("the fixture holds an input");
    input.package.clear();
    assert!(matches!(
        decode_view_envelope(&wire),
        Err(CodecError::BadLength { field: "InputContract.package", len: 0 })
    ));
}

/// A ledger time for a request built by hand (the ledger time design, L2).
const LT: i64 = 1_764_000_000_000_000;

// ---- the ledger time (T2) ----

// The root hash covers the ledger time, so a recipient needs it. An envelope with none
// is malformed, never one at time zero.
#[test]
fn an_envelope_with_no_ledger_time_is_rejected() {
    let mut wire = encode_view_envelope(&envelope_fixture());
    wire.ledger_time = None;
    assert!(matches!(decode_view_envelope(&wire),
        Err(CodecError::MissingField("ViewEnvelope.ledger_time"))));
}

// A time no store can record is refused at decode, on both messages, one microsecond
// past each end of the range.
#[test]
fn a_ledger_time_outside_the_storable_range_is_rejected() {
    // The contract crate's `Timestamp::MIN` and `MAX`, which a model test pins to the store's.
    const MIN: i64 = -8_334_601_228_800_000_000;
    const MAX: i64 = 8_210_266_876_799_999_999;
    for (micros, ok) in [(MIN - 1, false), (MIN, true), (MAX, true), (MAX + 1, false)] {
        let mut env = encode_view_envelope(&envelope_fixture());
        env.ledger_time = Some(micros);
        let mut tree = encode_informee_tree(&tree_fixture());
        tree.ledger_time = Some(micros);
        assert_eq!(decode_view_envelope(&env).is_ok(), ok, "envelope at {micros}");
        assert_eq!(decode_informee_tree(&tree).is_ok(), ok, "tree at {micros}");
        if !ok {
            assert!(matches!(decode_view_envelope(&env),
                Err(CodecError::UnstorableLedgerTime { field: "ViewEnvelope.ledger_time", .. })));
            assert!(matches!(decode_informee_tree(&tree),
                Err(CodecError::UnstorableLedgerTime { field: "InformeeTree.ledger_time", .. })));
        }
    }
}

// A tree's ledger time says which root hash the mediator recomputes: present for a
// transaction, absent for a reassignment. Presence survives the wire, a zero included,
// so a transaction at the epoch is not read as a reassignment.
#[test]
fn a_trees_ledger_time_keeps_its_presence_across_the_wire() {
    for ledger_time in [None, Some(0), Some(LT)] {
        let tree = InformeeTree { ledger_time, ..tree_fixture() };
        let back = decode_informee_tree_bytes(&encode_informee_tree_bytes(&tree)).unwrap();
        assert_eq!(back.ledger_time, ledger_time);
    }
}

/// The fixture's interface exercise (`Inner`, core index 1 of bob's view) on the wire.
fn wire_interface_exercise(wire: &mut conf::ViewEnvelope) -> &mut altcanton_proto::transaction::InterfaceRef {
    let core = &mut wire.tops[0].view.as_mut().unwrap().core[1];
    match core.kind.as_mut().unwrap() {
        conf::core_action::Kind::Exercise(ex) => ex.interface.as_mut()
            .expect("the fixture's second core action is exercised through an interface"),
        other => panic!("the fixture's second core action is an exercise, got {other:?}"),
    }
}

/// The fixture's interface fetch (core index 3 of bob's view) on the wire.
fn wire_interface_fetch(wire: &mut conf::ViewEnvelope) -> &mut altcanton_proto::transaction::InterfaceRef {
    let core = &mut wire.tops[0].view.as_mut().unwrap().core[3];
    match core.kind.as_mut().unwrap() {
        conf::core_action::Kind::Fetch(f) => f.interface.as_mut()
            .expect("the fixture's fourth core action is a fetch through an interface"),
        other => panic!("the fixture's fourth core action is a fetch, got {other:?}"),
    }
}

// #264 I6: an interface's package is a build, 32 bytes, as a create's is. A dropped one
// decodes to an empty `bytes` and must fail here, not decode to some default build.
#[test]
fn an_interface_without_its_package_is_rejected() {
    let mut wire = encode_view_envelope(&envelope_fixture());
    wire_interface_exercise(&mut wire).package.clear();
    assert!(matches!(decode_view_envelope(&wire),
        Err(CodecError::BadLength { field: "CoreExercise.interface.package", len: 0 })));
    let mut wire = encode_view_envelope(&envelope_fixture());
    wire_interface_fetch(&mut wire).package = vec![1; 31];
    assert!(matches!(decode_view_envelope(&wire),
        Err(CodecError::BadLength { field: "Fetch.interface.package", len: 31 })));
}

// An interface present on the wire names its interface: a present message with no code ref
// is a shape the model has no value for, not an action by template.
#[test]
fn an_interface_without_its_code_ref_is_rejected() {
    let mut wire = encode_view_envelope(&envelope_fixture());
    wire_interface_exercise(&mut wire).code_ref = None;
    assert!(matches!(decode_view_envelope(&wire),
        Err(CodecError::MissingField("CoreExercise.interface.code_ref"))));
    let mut wire = encode_view_envelope(&envelope_fixture());
    wire_interface_fetch(&mut wire).code_ref = None;
    assert!(matches!(decode_view_envelope(&wire),
        Err(CodecError::MissingField("Fetch.interface.code_ref"))));
}

// The interface is part of what the view hash binds (#264 I6, `CORE_DS` v2): a view whose
// interface is dropped, renamed or names another build hashes differently, so §9's check 1
// refuses it as a forged view would be.
#[test]
fn the_view_hash_binds_the_interface_and_its_build() {
    let base = folded_view();
    let h = view_hash(&base);
    let with = |f: &dyn Fn(&mut Option<InterfaceRef>)| {
        let mut v = folded_view();
        match &mut v.core[1].kind { CoreKind::Exercise(ex) => f(&mut ex.interface), _ => unreachable!() }
        view_hash(&v)
    };
    assert_ne!(h, with(&|i| *i = None), "a dropped interface must change the hash");
    assert_ne!(h, with(&|i| i.as_mut().unwrap().code_ref = CodeRef::new("asset", "Other")),
        "another interface must change the hash");
    assert_ne!(h, with(&|i| i.as_mut().unwrap().package = altcanton_model::PackageId([11; 32])),
        "another build of the interface must change the hash");
    let fetch = |f: &dyn Fn(&mut Option<InterfaceRef>)| {
        let mut v = folded_view();
        match &mut v.core[3].kind { CoreKind::Fetch(x) => f(&mut x.interface), _ => unreachable!() }
        view_hash(&v)
    };
    assert_ne!(h, fetch(&|i| *i = None), "a fetch's dropped interface must change the hash");
    assert_ne!(h, fetch(&|i| i.as_mut().unwrap().code_ref = CodeRef::new("asset", "Other")),
        "a fetch's other interface must change the hash");
    assert_ne!(h, fetch(&|i| i.as_mut().unwrap().package = altcanton_model::PackageId([11; 32])),
        "a fetch's other build must change the hash");
}
