//! The desktop UI's reads: every list `browse` offers, read back from a store the real apply path
//! wrote.
//!
//! **Every fixture value differs from what a dropped column reads as.** The payload holds an
//! integer, a string, a `true` and a non-empty list; each contract has an observer; the archived
//! contract sits beside an active one; the topology transaction is a remove with a nonzero serial
//! at a nonzero offset. A column the read drops then fails an assertion rather than matching a
//! default.

use altcanton_model::fieldmap::Scalar;
use altcanton_model::topology::{Mapping, Op, TopologyTransaction};
use altcanton_model::transaction::{Action, Create, Exercise, Transaction};
use altcanton_model::{fm, CodeRef, ContractId, DomainId, NonEmpty, PartyId, Seed};
use altcanton_validation::topology::SignedTopologyTransaction;
use altcanton_view::browse::{self, ContractState, RootAction};
use altcanton_view::{apply_sequenced, apply_topology, ApplyOutcome, ParticipantStore};
use testcontainers_modules::{neo4j::Neo4j, testcontainers::runners::AsyncRunner};

async fn start() -> (impl Sized, ParticipantStore) {
    let container = Neo4j::default().with_password("password").start().await.unwrap();
    let uri = format!("neo4j://127.0.0.1:{}", container.get_host_port_ipv4(7687).await.unwrap());
    let store = ParticipantStore::connect("alice-node", &uri, "neo4j", "password").await.unwrap();
    store.bootstrap().await.unwrap();
    (container, store)
}

fn p(s: &str) -> PartyId { PartyId(s.into()) }

fn create(cid: &str) -> Transaction {
    Transaction {
        seed: Seed::ZERO,
        submitters: vec![p("alice")],
        roots: vec![Action::Create(Create {
            contract_id: ContractId(cid.into()),
            code_ref: CodeRef::new("iou", "Iou"),
            signatories: NonEmpty::one(p("alice")),
            observers: vec![p("bob")],
            arguments: fm! {"amount" => 7i64, "owner" => "alice", "paid" => true},
        })],
    }
}

#[tokio::test]
async fn every_list_reads_back_what_the_apply_path_wrote() {
    let (_c, store) = start().await;
    let dom = DomainId::default_domain();
    let alice = [p("alice")];
    let mut first = create("c0");
    if let Action::Create(c) = &mut first.roots[0] {
        c.arguments.0.insert("tags".into(), Scalar::List(vec![Scalar::Str("x".into()), Scalar::Str("y".into())]));
    }
    assert!(matches!(apply_sequenced(&store, &dom, 0, &first, &alice).await.unwrap(), ApplyOutcome::Applied));
    assert!(matches!(apply_sequenced(&store, &dom, 1, &create("c1"), &alice).await.unwrap(), ApplyOutcome::Applied));
    let archive = Transaction {
        seed: Seed::ZERO,
        submitters: vec![p("alice")],
        roots: vec![Action::Exercise(Exercise {
            target: ContractId("c1".into()),
            choice: "Archive".into(),
            actors: NonEmpty::one(p("alice")),
            choice_observers: vec![],
            argument: fm! {},
            consuming: true,
            consequences: vec![],
        })],
    };
    assert!(matches!(apply_sequenced(&store, &dom, 2, &archive, &alice).await.unwrap(), ApplyOutcome::Applied));
    // `apply_topology` stores what its caller folded and checks no signature itself.
    let removed = SignedTopologyTransaction {
        tx: TopologyTransaction { op: Op::Remove, serial: 4,
            mapping: Mapping::Hosting { party: p("carol"), participant: "p2".into() } },
        signature: [3; 64],
        co_signatures: vec![],
    };
    assert!(matches!(apply_topology(&store, &dom, 3, &[removed], None).await.unwrap(), ApplyOutcome::Applied));

    let domains = browse::domains(&store).await.unwrap();
    assert_eq!(domains, vec![browse::DomainCursor { domain: dom.as_str().into(), applied_seq: 3 }]);

    let active = browse::contracts(&store, false).await.unwrap();
    assert_eq!(active.len(), 1, "{active:?}");
    let c0 = &active[0];
    assert_eq!(c0.contract_id, ContractId("c0".into()));
    assert_eq!(c0.code_ref, CodeRef::new("iou", "Iou"));
    assert_eq!(c0.domain.as_deref(), Some(dom.as_str()));
    assert_eq!(c0.offset, 0);
    assert_eq!(c0.state, ContractState::Active);
    assert_eq!(c0.signatories, vec!["alice".to_string()]);
    assert_eq!(c0.observers, vec!["bob".to_string()]);
    // The structural properties stay out of the payload: `domain` and `offset` are on the node.
    let mut expected = fm! {"amount" => 7i64, "owner" => "alice", "paid" => true};
    expected.0.insert("tags".into(), Scalar::List(vec![Scalar::Str("x".into()), Scalar::Str("y".into())]));
    assert_eq!(c0.arguments, expected);

    let all = browse::contracts(&store, true).await.unwrap();
    let states: Vec<_> = all.iter().map(|c| (c.contract_id.0.as_str(), c.state.clone(), c.offset)).collect();
    assert_eq!(states, vec![("c0", ContractState::Active, 0), ("c1", ContractState::Archived, 1)]);

    let txs = browse::transactions(&store, 10).await.unwrap();
    let offsets: Vec<i64> = txs.iter().map(|t| t.offset).collect();
    assert_eq!(offsets, vec![2, 1, 0], "newest first");
    assert_eq!(txs[0].submitters, vec!["alice".to_string()]);
    assert_eq!(txs[0].domain.as_deref(), Some(dom.as_str()));
    assert_eq!(txs[0].roots, vec![RootAction::Exercise {
        choice: "Archive".into(), consuming: true, target: Some("c1".into()) }]);
    assert_eq!(txs[2].roots, vec![RootAction::Create {
        code_ref: CodeRef::new("iou", "Iou"), contract_id: "c0".into() }]);
    assert_eq!(browse::transactions(&store, 1).await.unwrap().len(), 1, "the limit holds");

    let topology = browse::topology(&store).await.unwrap();
    assert_eq!(topology, vec![browse::TopologyEntry {
        domain: dom.as_str().into(), offset: 3, position: 0, op: Op::Remove.as_str().into(),
        serial: 4, mapping: "hosting".into(), member_id: None, party: Some("carol".into()),
        participant: Some("p2".into()),
    }]);

    assert_eq!(browse::parties(&store).await.unwrap(), vec!["alice", "bob", "carol"]);
}
