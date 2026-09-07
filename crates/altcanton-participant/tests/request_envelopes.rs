//! §8's fourth step: one envelope per recipient participant, plus the informee
//! tree addressed to the mediator.
//!
//! No store and no tonic here. `confirmation_request` reads views, a party map
//! and a name, and every one of those a test can build.

use altcanton_model::fm;
use altcanton_model::transaction::{Action, Create, Transaction};
use altcanton_model::{CodeRef, ContractId, NonEmpty, PartyId, Seed, Topology};
use altcanton_participant::request::{confirmation_request, RequestError};
use altcanton_proto::confirmation::{decode_informee_tree_bytes, decode_view_envelope_bytes};
use altcanton_validation::{decompose, ContractIndex};

fn p(s: &str) -> PartyId { PartyId(s.into()) }

/// One create signed by alice and observed by bob. Both are informees of the
/// one view, so the request addresses two participants and the mediator.
fn two_party_views() -> (Vec<altcanton_validation::View>, Vec<PartyId>) {
    let tx = Transaction {
        seed: Seed::ZERO,
        submitters: vec![p("alice")],
        roots: vec![Action::Create(Create {
            contract_id: ContractId("c0".into()),
            code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(p("alice")),
            observers: vec![p("bob")],
            arguments: fm! {"amount" => 1i64},
        })],
    };
    let views = decompose(&tx, &ContractIndex::new()).unwrap();
    (views, tx.submitters.clone())
}

fn map() -> Topology { Topology::parse("alice=alice-node,bob=bob-node").unwrap() }

#[tokio::test]
async fn the_tree_goes_to_the_mediator_and_one_envelope_goes_to_each_recipient() {
    let (views, submitters) = two_party_views();
    let (_root, envelopes) = confirmation_request(&views, &submitters, &map(), "mediator").unwrap();

    let recipients: Vec<Vec<String>> =
        envelopes.iter().map(|e| e.recipients.clone()).collect();
    assert_eq!(
        recipients,
        vec![
            vec!["mediator".to_string()],
            vec!["alice-node".to_string()],
            vec!["bob-node".to_string()],
        ]
    );
    // No envelope broadcasts. A broadcast reaches every subscriber, which is
    // the thing this whole branch exists to stop.
    assert!(envelopes.iter().all(|e| !e.recipients.is_empty()));
}

#[tokio::test]
async fn the_mediators_envelope_decodes_as_a_tree_and_a_recipients_as_an_envelope() {
    let (views, submitters) = two_party_views();
    let (root, envelopes) = confirmation_request(&views, &submitters, &map(), "mediator").unwrap();

    let tree = decode_informee_tree_bytes(&envelopes[0].payload).unwrap();
    assert_eq!(tree.root_hash, root);
    assert_eq!(tree.views.len(), 1);

    let env = decode_view_envelope_bytes(&envelopes[1].payload).unwrap();
    assert_eq!(env.root_hash, root);
    assert_eq!(env.tops.len(), 1);
    assert_eq!(env.submitters, submitters);
}

/// §8's fourth step. §10 checks only the confirming parties, so a plain
/// informee the map cannot place would receive nothing while the transaction
/// committed, and no check anywhere would notice.
#[tokio::test]
async fn a_plain_informee_the_map_cannot_place_is_refused_before_submitting() {
    let (views, submitters) = two_party_views();
    // bob is an observer of the create, so he is a plain informee of the view.
    let partial = Topology::parse("alice=alice-node").unwrap();
    let err = confirmation_request(&views, &submitters, &partial, "mediator").unwrap_err();
    assert!(matches!(&err, RequestError::Unplaceable(party) if party.0 == "bob"), "{err:?}");
    assert!(err.to_string().contains("bob"), "{err}");
}

/// Two parties on one participant get one envelope between them, not two.
/// §6.5 addresses an envelope to a participant, over the union of its parties.
#[tokio::test]
async fn two_parties_on_one_participant_share_one_envelope() {
    let (views, submitters) = two_party_views();
    let together = Topology::parse("alice=one-node,bob=one-node").unwrap();
    let (_root, envelopes) = confirmation_request(&views, &submitters, &together, "mediator").unwrap();
    assert_eq!(envelopes.len(), 2, "the mediator's, and one shared recipient's");
    assert_eq!(envelopes[1].recipients, vec!["one-node".to_string()]);
}

/// **The other half of the accept in §19 point 14**, and the half that makes
/// it an accept. `a_node_whose_own_row_is_right_subscribes_whatever_else_its_map_says`
/// in `altcanton-sync/tests/subscribe_declaration.rs` shows the synchronizer
/// admitting a node whose map is wrong about *another* participant. This shows
/// what that admission permits: the node addresses bob's view to itself, and
/// bob never receives it.
///
/// **Nothing anywhere catches this.** The subscribe check reads one row, and
/// for a plain informee §10 checks nothing either. §20 carries the gap and the
/// topology ledger is what closes it. A reader who closes it turns this test
/// red on purpose.
#[tokio::test]
async fn a_wrong_row_for_another_participant_misroutes_its_view() {
    let (views, submitters) = two_party_views();
    // alice=p1 is right, and p1 is the node doing the addressing. bob=p1 is
    // wrong — the synchronizer's own map puts bob on bob-node — and the
    // subscribe check never reads bob's row from p1.
    let wrong = Topology::parse("alice=p1,bob=p1").unwrap();
    let (_root, envelopes) = confirmation_request(&views, &submitters, &wrong, "mediator").unwrap();

    let recipients: Vec<Vec<String>> = envelopes.iter().map(|e| e.recipients.clone()).collect();
    assert_eq!(
        recipients,
        vec![vec!["mediator".to_string()], vec!["p1".to_string()]],
        "bob's view is addressed to p1 and bob-node receives nothing"
    );
    assert!(
        !envelopes.iter().any(|e| e.recipients.contains(&"bob-node".to_string())),
        "the misrouting is the point: no envelope reaches bob's real host"
    );
}
