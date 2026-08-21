mod common;

use altcanton_ledger::validate_and_commit;
use altcanton_model::{CodeRef, ContractId, NonEmpty, PartyId};
use altcanton_model::transaction::{Action, Create, Exercise, Transaction};
use serde_json::json;

// §11 #4: after commits, assert graph invariants — no dangling TARGET/CONSUMES, and
// the cross-transaction causal DAG is acyclic. Commits self-contained transactions
// (built inline, not fixtures) so each `validate_and_commit` result can be asserted
// Ok without depending on shared-fixture ordering.
#[tokio::test]
async fn graph_integrity_after_commit() {
    let (_c, store) = common::start().await;
    let sig = |p: &str| vec![PartyId(p.into())];

    // 1. A plain create.
    let create_a = Transaction { seed: altcanton_model::Seed::ZERO, submitters: sig("alice"), roots: vec![
        Action::Create(Create { contract_id: ContractId("c0".into()), code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::new(sig("alice")).unwrap(), observers: vec![], arguments: json!({}) })
    ] };
    let cid_a = validate_and_commit(&store, &create_a).await.unwrap().contract_ids[0].clone();

    // 2. Archive it in a *separate* transaction — this is the cross-transaction causal
    //    edge (the archiving tx depends on the earlier creating tx).
    let archive_a = Transaction { seed: altcanton_model::Seed::ZERO, submitters: sig("alice"), roots: vec![
        Action::Exercise(Exercise { target: cid_a, choice: "Archive".into(),
            actors: NonEmpty::new(sig("alice")).unwrap(), choice_observers: vec![], argument: json!({}),
            consuming: true, consequences: vec![] })
    ] };
    validate_and_commit(&store, &archive_a).await.unwrap();

    // 3. A self-contained create-then-consume.
    let create_then_consume = Transaction { seed: altcanton_model::Seed::ZERO, submitters: sig("alice"), roots: vec![
        Action::Create(Create { contract_id: ContractId("c1".into()), code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::new(sig("alice")).unwrap(), observers: vec![], arguments: json!({}) }),
        Action::Exercise(Exercise { target: ContractId("c1".into()), choice: "Archive".into(),
            actors: NonEmpty::new(sig("alice")).unwrap(), choice_observers: vec![], argument: json!({}),
            consuming: true, consequences: vec![] })
    ] };
    validate_and_commit(&store, &create_then_consume).await.unwrap();

    // No TARGET/CONSUMES edge points at a non-existent Created.
    let mut rows = store.graph.execute(neo4rs::query(
        "MATCH ()-[r:TARGET|CONSUMES]->(c) WHERE NOT c:Created RETURN count(r) AS dangling"
    )).await.unwrap();
    let dangling: i64 = rows.next().await.unwrap().unwrap().get("dangling").unwrap();
    assert_eq!(dangling, 0);

    // Causal-DAG acyclicity (§4, §11 #4): a causal edge runs from the transaction that
    // created a contract to a transaction that later targets/consumes it. Because a
    // transaction only ever references already-committed contracts (lower offset) or its
    // own new ones (same offset), such an edge never runs from a higher offset to a lower
    // one — which is exactly what forbids a cycle. Assert no backward causal edge exists.
    let mut rows = store.graph.execute(neo4rs::query(
        "MATCH (creator:Transaction)-[:ACTION|CONSEQUENCE*1..]->(:Created)<-[:TARGET|CONSUMES]-(ue), \
               (user:Transaction)-[:ACTION|CONSEQUENCE*1..]->(ue) \
         WHERE creator.offset > user.offset \
         RETURN count(*) AS backward"
    )).await.unwrap();
    let backward: i64 = rows.next().await.unwrap().unwrap().get("backward").unwrap();
    assert_eq!(backward, 0);
}

// §11 #1 (real-store subset): draw a handful of generated well-formed transactions and
// commit each against the real Neo4j store, so the generator's invariants are exercised
// against the Cypher commit path (not just the in-memory fake).
#[tokio::test]
async fn real_store_generated_transactions_commit() {
    use altcanton_testkit::generators::arb_valid_transaction;
    use proptest::strategy::{Strategy, ValueTree};
    use proptest::test_runner::TestRunner;

    let (_c, store) = common::start().await;
    let strat = arb_valid_transaction();
    let mut runner = TestRunner::deterministic();
    for _ in 0..12 {
        let tx = strat.new_tree(&mut runner).unwrap().current();
        validate_and_commit(&store, &tx)
            .await
            .expect("generated well-formed transaction should validate and commit");
    }
}

// §11 #3: an ancestor-witness sees a descendant it is not a stakeholder of (divulgence).
#[test]
fn projection_round_trip_divulgence() {
    use altcanton_model::{CodeRef, ContractId, PartyId};
    use altcanton_model::transaction::{Action, Create, Exercise, Transaction};
    use altcanton_testkit::FakeStore;
    use altcanton_validation::projection::projection_for;
    use serde_json::json;

    let mut store = FakeStore::new();
    store.insert_active("c1", &["bob"], &[]); // c1's signatory is bob
    let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())], roots: vec![
        Action::Exercise(Exercise { target: ContractId("c1".into()),
            choice: "Do".into(), actors: NonEmpty::one(PartyId("alice".into())), choice_observers: vec![],
            argument: json!({}), consuming: false,
            consequences: vec![Action::Create(Create { contract_id: ContractId("c2".into()), code_ref: CodeRef::new("m", "T"),
                signatories: NonEmpty::one(PartyId("carol".into())), observers: vec![], arguments: json!({}) })] })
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
    use altcanton_model::{CodeRef, ContractId, PartyId};
    use altcanton_model::transaction::{Action, Create, Transaction};
    use serde_json::json;

    let (_c, store) = common::start().await;
    for party in ["a", "alice", "z9z"] {
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId(party.into())], roots: vec![
            Action::Create(Create { contract_id: ContractId(format!("c-{party}")), code_ref: CodeRef::new("m", "T"),
                signatories: NonEmpty::one(PartyId(party.into())), observers: vec![], arguments: json!({}) })
        ] };
        let committed = validate_and_commit(&store, &tx).await.unwrap();
        let cid = committed.contract_ids[0].clone();
        let info = store.contract_info_async(&cid).await.unwrap();
        assert_eq!(info.status, altcanton_validation::ContractStatus::Active);
    }
}
