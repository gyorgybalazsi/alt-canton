//! The ledger explorer's read: `store_graph` returns every event node, transaction, topology
//! transaction and party a store holds, with the edges between them, and leaves the counters out.
//!
//! **Every edge type the explorer draws a tree or a contract's fate from is in the fixture**:
//! `ACTION` with its index, `CONSEQUENCE`, `TARGET` and `CONSUMES`, a party edge, and `HOSTS`.
//! The Layer 1 writer stands in for the pipeline's, since both write the same node and edge
//! shapes (`altcanton-view`'s crate docs), and Layer 1 writes the `Counter` the read must skip.

use altcanton_model::topology::{Mapping, Op, TopologyTransaction};
use altcanton_model::transaction::{Action, Create, Exercise, Transaction};
use altcanton_model::{fm, CodeRef, ContractId, DomainId, NonEmpty, PartyId};
use altcanton_validation::topology::{co_sign, SignedTopologyTransaction, SigningKey};
use altcanton_view::{apply_topology, store_graph, ParticipantStore};
use neo4rs::BoltType;
use testcontainers_modules::{neo4j::Neo4j, testcontainers::runners::AsyncRunner};

async fn start() -> (impl Sized, ParticipantStore) {
    let container = Neo4j::default().with_password("password").start().await.unwrap();
    let uri = format!("neo4j://127.0.0.1:{}", container.get_host_port_ipv4(7687).await.unwrap());
    let store = ParticipantStore::connect("alice-node", &uri, "neo4j", "password").await.unwrap();
    store.bootstrap().await.unwrap();
    (container, store)
}

fn alice() -> PartyId { PartyId("alice".into()) }

#[tokio::test]
async fn the_graph_holds_every_node_kind_and_edge_and_no_counter() {
    let (_c, store) = start().await;
    // Tx 1 creates c0. Tx 2 archives it and, as the consequence, creates c1.
    let create = |cid: &str| Action::Create(Create { contract_id: ContractId(cid.into()),
        code_ref: CodeRef::new("m", "T"), signatories: NonEmpty::one(alice()), observers: vec![],
        arguments: fm!{"amount" => 5i64} });
    store.inner.commit(&Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![alice()],
        roots: vec![create("c0")] }).await.unwrap();
    store.inner.commit(&Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![alice()],
        roots: vec![Action::Exercise(Exercise { target: ContractId("c0".into()), choice: "Archive".into(),
            actors: NonEmpty::one(alice()), choice_observers: vec![], argument: fm!{}, consuming: true,
            consequences: vec![create("c1")] })] }).await.unwrap();
    // One hosting, under the participant's own co-signature.
    let key = SigningKey::from_bytes(&[7; 32]);
    let d = DomainId::new("d").unwrap();
    let tx = TopologyTransaction { op: Op::Replace, serial: 1,
        mapping: Mapping::Hosting { party: alice(), participant: "alice-node".into() } };
    let signed = SignedTopologyTransaction { co_signatures: vec![co_sign(&key, &d, &tx)], tx, signature: [3; 64] };
    apply_topology(&store, &d, 0, &[signed], None).await.unwrap();

    let g = store_graph(&store).await.unwrap();
    let label = |id: &str| g.nodes.iter().find(|n| n.id == id).unwrap().labels[0].clone();
    let mut kinds: Vec<String> = g.nodes.iter().map(|n| n.labels[0].clone()).collect();
    kinds.sort();
    assert_eq!(kinds, ["Created", "Created", "Exercised", "Party", "TopologyTransaction", "Transaction",
        "Transaction"]);
    let mut edges: Vec<(String, String, String, Option<i64>)> = g.edges.iter()
        .map(|e| (label(&e.from), e.kind.clone(), label(&e.to), e.index)).collect();
    edges.sort();
    let e = |a: &str, k: &str, b: &str, i: Option<i64>| (a.to_string(), k.to_string(), b.to_string(), i);
    assert_eq!(edges, [
        e("Created", "SIGNATORY", "Party", None),
        e("Created", "SIGNATORY", "Party", None),
        e("Exercised", "ACTED", "Party", None),
        e("Exercised", "CONSEQUENCE", "Created", Some(0)),
        e("Exercised", "CONSUMES", "Created", None),
        e("Exercised", "TARGET", "Created", None),
        e("Party", "REQUESTED", "Transaction", None),
        e("Party", "REQUESTED", "Transaction", None),
        e("TopologyTransaction", "HOSTS", "Party", None),
        e("Transaction", "ACTION", "Created", Some(0)),
        e("Transaction", "ACTION", "Exercised", Some(0)),
    ]);
    // A property comes back with its type, and a byte string as bytes.
    let c0 = g.nodes.iter().find(|n| matches!(n.props.get("contract_id"), Some(BoltType::String(s)) if s.value == "c0"))
        .unwrap();
    assert!(matches!(c0.props.get("amount"), Some(BoltType::Integer(i)) if i.value == 5));
    let t = g.nodes.iter().find(|n| n.labels[0] == "TopologyTransaction").unwrap();
    assert!(matches!(t.props.get("signature"), Some(BoltType::Bytes(b)) if b.value.len() == 64));
}
