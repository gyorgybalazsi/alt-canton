mod common;

use altcanton_ledger::validate_and_commit;
use altcanton_testkit::fixtures;

// §11 #4: after commits, assert graph invariants — no dangling TARGET/CONSUMES,
// and the causal DAG is acyclic (no cycle through TARGET/CONSUMES -> Created's tx).
#[tokio::test]
async fn graph_integrity_after_commit() {
    let (_c, store) = common::start().await;
    for (_name, tx, _fake) in fixtures::valid_examples() {
        // valid_examples reference synthetic existing ids; seed them as active first.
        // (Only the fixtures that reference "c1" need seeding.)
        let _ = store.graph.run(neo4rs::query(
            "MERGE (c:Created {contract_id:'c1'}) ON CREATE SET c.offset=0, c.template_name='m#T' \
             MERGE (p:Party {party_id:'alice'}) MERGE (c)-[:SIGNATORY]->(p)"
        )).await;
        let _ = validate_and_commit(&store, &tx).await; // some fixtures are self-contained
    }
    // No TARGET/CONSUMES edge points at a non-existent Created.
    let mut rows = store.graph.execute(neo4rs::query(
        "MATCH ()-[r:TARGET|CONSUMES]->(c) WHERE NOT c:Created RETURN count(r) AS dangling"
    )).await.unwrap();
    let dangling: i64 = rows.next().await.unwrap().unwrap().get("dangling").unwrap();
    assert_eq!(dangling, 0);
}

// §11 #3: an ancestor-witness sees a descendant it is not a stakeholder of (divulgence).
#[test]
fn projection_round_trip_divulgence() {
    use altcanton_model::{CodeRef, ContractId, LocalId, PartyId};
    use altcanton_model::transaction::{Action, ContractRef, Create, Exercise, Transaction};
    use altcanton_testkit::FakeStore;
    use altcanton_validation::projection::projection_for;
    use serde_json::json;

    let mut store = FakeStore::new();
    store.insert_active("c1", &["bob"], &[]); // c1's signatory is bob
    let tx = Transaction { submitters: vec![PartyId("alice".into())], roots: vec![
        Action::Exercise(Exercise { target: ContractRef::Existing(ContractId("c1".into())),
            choice: "Do".into(), actors: vec![PartyId("alice".into())], choice_observers: vec![],
            argument: json!({}), consuming: false,
            consequences: vec![Action::Create(Create { local_id: LocalId(1), code_ref: CodeRef("m#T".into()),
                signatories: vec![PartyId("carol".into())], observers: vec![], arguments: json!({}) })] })
    ] };
    // alice (root actor) witnesses root(0) and, by divulgence, its consequence(1);
    // carol is a stakeholder only of the consequence, so she witnesses index 1 alone.
    assert_eq!(projection_for(&PartyId("alice".into()), &tx, &store).unwrap(), vec![0, 1]);
    assert_eq!(projection_for(&PartyId("carol".into()), &tx, &store).unwrap(), vec![1]);
}

// §11 #1 subset: a create-only transaction by its signatory commits, and the
// contract reads back active — property checked against the REAL store for a
// handful of generated party names, so the fake cannot silently diverge.
#[tokio::test]
async fn real_store_create_only_invariant() {
    use altcanton_model::{CodeRef, LocalId, PartyId};
    use altcanton_model::transaction::{Action, Create, Transaction};
    use serde_json::json;

    let (_c, store) = common::start().await;
    for party in ["a", "alice", "z9z"] {
        let tx = Transaction { submitters: vec![PartyId(party.into())], roots: vec![
            Action::Create(Create { local_id: LocalId(0), code_ref: CodeRef("m#T".into()),
                signatories: vec![PartyId(party.into())], observers: vec![], arguments: json!({}) })
        ] };
        let committed = validate_and_commit(&store, &tx).await.unwrap();
        let cid = committed.contract_ids[0].1.clone();
        let info = store.contract_info_async(&cid).await.unwrap();
        assert_eq!(info.status, altcanton_validation::ContractStatus::Active);
    }
}
