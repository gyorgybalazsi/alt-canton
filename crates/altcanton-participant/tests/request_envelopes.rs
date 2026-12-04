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
        roots: vec![Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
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

fn map() -> Topology { altcanton_execution::testing::vet_fixtures(altcanton_validation::testing::keyed(Topology::parse("alice=alice-node,bob=bob-node").unwrap())) }

#[tokio::test]
async fn the_tree_goes_to_the_mediator_and_one_envelope_goes_to_each_recipient() {
    let (views, submitters) = two_party_views();
    let (_root, envelopes) = confirmation_request(&views, &submitters, LT, &map(), u64::MAX, "mediator",
        &altcanton_model::DomainId::default_domain(), &altcanton_validation::testing::member_key("alice-node")).unwrap();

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
    let (root, envelopes) = confirmation_request(&views, &submitters, LT, &map(), u64::MAX, "mediator",
        &altcanton_model::DomainId::default_domain(), &altcanton_validation::testing::member_key("alice-node")).unwrap();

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
    let partial = altcanton_execution::testing::vet_fixtures(altcanton_validation::testing::keyed(Topology::parse("alice=alice-node").unwrap()));
    let err = confirmation_request(&views, &submitters, LT, &partial, u64::MAX, "mediator",
        &altcanton_model::DomainId::default_domain(), &altcanton_validation::testing::member_key("alice-node")).unwrap_err();
    assert!(matches!(&err, RequestError::Unplaceable(party) if party.0 == "bob"), "{err:?}");
    assert!(err.to_string().contains("bob"), "{err}");
}

/// Two parties on one participant get one envelope between them, not two.
/// §6.5 addresses an envelope to a participant, over the union of its parties.
#[tokio::test]
async fn two_parties_on_one_participant_share_one_envelope() {
    let (views, submitters) = two_party_views();
    let together = altcanton_execution::testing::vet_fixtures(altcanton_validation::testing::keyed(Topology::parse("alice=one-node,bob=one-node").unwrap()));
    let (_root, envelopes) = confirmation_request(&views, &submitters, LT, &together, u64::MAX, "mediator",
        &altcanton_model::DomainId::default_domain(), &altcanton_validation::testing::member_key("alice-node")).unwrap();
    assert_eq!(envelopes.len(), 2, "the mediator's, and one shared recipient's");
    assert_eq!(envelopes[1].recipients, vec!["one-node".to_string()]);
}

/// **The other half of the accept in §19 point 14.** Before piece 3 the
/// synchronizer admitted a node whose map was wrong about *another*
/// participant, and this shows what that admission permitted: the node
/// addresses bob's view to itself, and bob never receives it.
///
/// **Piece 3 closes the gap upstream, not here.** Every node now reads one
/// signed topology ledger, so no node holds a map of its own to be wrong. This
/// function still addresses views by whatever topology it is handed, so the
/// test still pins what a wrong one would do.
#[tokio::test]
async fn a_wrong_row_for_another_participant_misroutes_its_view() {
    let (views, submitters) = two_party_views();
    // alice=p1 is right, and p1 is the node doing the addressing. bob=p1 is
    // wrong — the synchronizer's own map puts bob on bob-node — and the
    // subscribe check never reads bob's row from p1.
    let wrong = altcanton_execution::testing::vet_fixtures(altcanton_validation::testing::keyed(Topology::parse("alice=p1,bob=p1").unwrap()));
    let (_root, envelopes) = confirmation_request(&views, &submitters, LT, &wrong, u64::MAX, "mediator",
        &altcanton_model::DomainId::default_domain(), &altcanton_validation::testing::member_key("alice-node")).unwrap();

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

/// **Piece 6: every host of an informee receives its envelope**, observers
/// included, so each co-host holds what the party holds.
#[tokio::test]
async fn every_host_of_an_informee_receives_an_envelope() {
    use altcanton_model::topology::{Mapping, Permission};
    let (views, submitters) = two_party_views();
    let hosting = |party: &str, hosts: &[(&str, Permission)]| Mapping::Hosting { party: p(party),
        threshold: 1, hosts: hosts.iter().map(|(h, perm)| (h.to_string(), *perm)).collect() };
    let topo = altcanton_validation::testing::keyed(Topology::from_hostings([
        hosting("alice", &[("a1", Permission::Submission), ("a2", Permission::Confirmation)]),
        hosting("bob", &[("b1", Permission::Confirmation), ("b2", Permission::Observation)]),
    ]));
    let (_root, envelopes) = confirmation_request(&views, &submitters, LT, &topo, u64::MAX, "mediator",
        &altcanton_model::DomainId::default_domain(), &altcanton_validation::testing::member_key("a1")).unwrap();
    let recipients: Vec<&str> = envelopes.iter().map(|e| e.recipients[0].as_str()).collect();
    assert_eq!(recipients, vec!["mediator", "a1", "a2", "b1", "b2"]);
}
/// A ledger time for a request built by hand (the ledger time design, L2). The mediator
/// checks no time, and a test that runs the recipient tolerance check says so.
const LT: i64 = 1_764_000_000_000_000;
