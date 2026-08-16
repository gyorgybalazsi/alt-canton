use altcanton_model::transaction::{Action, Create, Exercise, Fetch, Transaction};
use altcanton_model::{CodeRef, ContractId, PartyId, Seed};
use altcanton_view::{apply_sequenced, ApplyOutcome, ParticipantStore};
use testcontainers_modules::{neo4j::Neo4j, testcontainers::runners::AsyncRunner};

async fn start() -> (impl Sized, ParticipantStore) {
    let container = Neo4j::default().with_password("password").start().await.unwrap();
    let uri = format!("neo4j://127.0.0.1:{}", container.get_host_port_ipv4(7687).await.unwrap());
    let store = ParticipantStore::connect(&uri, "neo4j", "password").await.unwrap();
    store.bootstrap().await.unwrap();
    (container, store)
}

async fn count_rel(store: &ParticipantStore, rel: &str) -> i64 {
    let mut r = store.inner.graph
        .execute(neo4rs::query(&format!("MATCH ()-[x:{rel}]->() RETURN count(x) AS c")))
        .await.unwrap();
    r.next().await.unwrap().unwrap().get::<i64>("c").unwrap()
}

fn create_tx(cid: &str, sig: &str) -> Transaction {
    Transaction {
        seed: Seed::ZERO,
        submitters: vec![PartyId(sig.into())],
        roots: vec![Action::Create(Create {
            contract_id: ContractId(cid.into()),
            code_ref: CodeRef("m#T".into()),
            signatories: vec![PartyId(sig.into())],
            observers: vec![],
            arguments: serde_json::json!({"v": 1}),
        })],
    }
}

fn archive_tx(cid: &str, sig: &str) -> Transaction {
    Transaction {
        seed: Seed::ZERO,
        submitters: vec![PartyId(sig.into())],
        roots: vec![Action::Exercise(Exercise {
            target: ContractId(cid.into()),
            choice: "Archive".into(),
            actors: vec![PartyId(sig.into())],
            choice_observers: vec![],
            argument: serde_json::json!({}),
            consuming: true,
            consequences: vec![],
        })],
    }
}

#[tokio::test]
async fn creates_then_archives_in_sequence() {
    let (_c, store) = start().await;
    let alice = [PartyId("alice".into())];
    // seq 0: create c0 (alice signs) -> stored active
    assert!(matches!(apply_sequenced(&store, 0, &create_tx("c0", "alice"), &alice).await.unwrap(), ApplyOutcome::Applied));
    // seq 1: archive c0 -> applied, c0 now archived
    assert!(matches!(apply_sequenced(&store, 1, &archive_tx("c0", "alice"), &alice).await.unwrap(), ApplyOutcome::Applied));
    // seq 2: archive c0 again -> rejected (already archived): first-sequenced-wins
    assert!(matches!(apply_sequenced(&store, 2, &archive_tx("c0", "alice"), &alice).await.unwrap(), ApplyOutcome::Rejected(_)));
    assert_eq!(store.applied_seq().await.unwrap(), 2);
}

#[tokio::test]
async fn non_stakeholder_stores_nothing() {
    let (_c, store) = start().await;
    let bob = [PartyId("bob".into())];
    // alice's contract; bob hosts only bob -> witnesses nothing -> Skipped
    assert!(matches!(apply_sequenced(&store, 0, &create_tx("c0", "alice"), &bob).await.unwrap(), ApplyOutcome::Skipped));
}

#[tokio::test]
async fn root_unauthorized_is_rejected() {
    let (_c, store) = start().await;
    let alice = [PartyId("alice".into())];
    // create signed by alice but submitted by bob; alice witnesses (signatory) -> root authz reject
    let mut tx = create_tx("c0", "alice");
    tx.submitters = vec![PartyId("bob".into())];
    assert!(matches!(apply_sequenced(&store, 0, &tx, &alice).await.unwrap(), ApplyOutcome::Rejected(_)));
}

#[tokio::test]
async fn divulged_targets_stored_without_edges() {
    // carol is a choice-observer of a root exercise (so she witnesses it), whose
    // consequence fetches a contract carol is NOT a stakeholder of. carol holds
    // neither target -> both are Unknown in her snapshot -> tolerated + applied,
    // and the witnessed event nodes are stored WITHOUT TARGET/CONSUMES edges.
    let (_c, store) = start().await;
    let carol = [PartyId("carol".into())];
    let tx = Transaction {
        seed: Seed::ZERO,
        submitters: vec![PartyId("dan".into())],
        roots: vec![Action::Exercise(Exercise {
            target: ContractId("A".into()),          // carol does not hold A
            choice: "Look".into(),
            actors: vec![PartyId("dan".into())],
            choice_observers: vec![PartyId("carol".into())], // carol witnesses this exercise
            argument: serde_json::json!({}),
            consuming: false,
            consequences: vec![Action::Fetch(Fetch {
                target: ContractId("c0".into()),      // carol does not hold c0 (witnessed via divulgence)
                actors: vec![PartyId("dan".into())],
            })],
        })],
    };
    assert!(matches!(apply_sequenced(&store, 0, &tx, &carol).await.unwrap(), ApplyOutcome::Applied));
    // Both witnessed events stored, but no target/consumes edges (divulged, unheld).
    let mut n = store.inner.graph
        .execute(neo4rs::query("MATCH (x) WHERE x:Exercised OR x:Fetched RETURN count(x) AS c"))
        .await.unwrap();
    assert_eq!(n.next().await.unwrap().unwrap().get::<i64>("c").unwrap(), 2);
    assert_eq!(count_rel(&store, "TARGET").await, 0);
    assert_eq!(count_rel(&store, "CONSUMES").await, 0);
    // Both nodes are witnessed, so the tree edge between them survives the
    // projection: the fetch is stored as a consequence of the exercise.
    assert_eq!(count_rel(&store, "CONSEQUENCE").await, 1);
}

fn create_then_consume_tx(cid: &str, sig: &str) -> Transaction {
    Transaction {
        seed: Seed::ZERO,
        submitters: vec![PartyId(sig.into())],
        roots: vec![
            Action::Create(Create {
                contract_id: ContractId(cid.into()),
                code_ref: CodeRef("m#T".into()),
                signatories: vec![PartyId(sig.into())],
                observers: vec![],
                arguments: serde_json::json!({"v": 1}),
            }),
            Action::Exercise(Exercise {
                target: ContractId(cid.into()),
                choice: "Archive".into(),
                actors: vec![PartyId(sig.into())],
                choice_observers: vec![],
                argument: serde_json::json!({}),
                consuming: true,
                consequences: vec![],
            }),
        ],
    }
}

/// A transaction may create a contract and consume it in the same tree, and
/// Layer 1 accepts that. The target is not in the snapshot, because the snapshot
/// only prefetches contracts the transaction does not create. The participant
/// must still record the archival, or its copy stays active forever and it will
/// accept a later transaction that every other participant rejects.
#[tokio::test]
async fn contract_created_and_consumed_in_one_transaction_is_archived() {
    let (_c, store) = start().await;
    let alice = [PartyId("alice".into())];
    assert!(matches!(
        apply_sequenced(&store, 0, &create_then_consume_tx("c1", "alice"), &alice).await.unwrap(),
        ApplyOutcome::Applied
    ));
    assert_eq!(count_rel(&store, "CONSUMES").await, 1);
    assert_eq!(count_rel(&store, "TARGET").await, 1);

    // The contract is gone, so consuming it again is rejected.
    assert!(matches!(
        apply_sequenced(&store, 1, &archive_tx("c1", "alice"), &alice).await.unwrap(),
        ApplyOutcome::Rejected(_)
    ));
}

/// A participant's store keeps the Layer-1 node shape, so Layer-2 readers work
/// against it unchanged. `resolve_contract` must rebuild exactly the payload the
/// transaction carried, with no structural property leaking in as a field.
#[tokio::test]
async fn stored_contract_reads_back_with_its_payload_intact() {
    let (_c, store) = start().await;
    let alice = [PartyId("alice".into())];
    apply_sequenced(&store, 0, &create_tx("c0", "alice"), &alice).await.unwrap();

    let row = store.inner.resolve_contract(&ContractId("c0".into())).await.unwrap().unwrap();
    assert_eq!(row.arguments, serde_json::json!({"v": 1}));
    assert_eq!(row.code_ref, "m#T");
    assert_eq!(row.signatories, vec!["alice".to_string()]);
    assert!(row.active);
}

async fn count_label(store: &ParticipantStore, label: &str) -> i64 {
    let mut r = store.inner.graph
        .execute(neo4rs::query(&format!("MATCH (n:{label}) RETURN count(n) AS c")))
        .await.unwrap();
    r.next().await.unwrap().unwrap().get::<i64>("c").unwrap()
}

/// A participant groups its slice under a Transaction node of its own, so events
/// from different transactions are told apart in the graph. The node holds only
/// what this participant witnessed.
#[tokio::test]
async fn each_applied_transaction_gets_its_own_node() {
    let (_c, store) = start().await;
    let alice = [PartyId("alice".into())];
    apply_sequenced(&store, 0, &create_tx("c0", "alice"), &alice).await.unwrap();
    apply_sequenced(&store, 1, &archive_tx("c0", "alice"), &alice).await.unwrap();

    assert_eq!(count_label(&store, "Transaction").await, 2);
    // One ACTION edge per transaction: each has a single witnessed root.
    assert_eq!(count_rel(&store, "ACTION").await, 2);
    // The submitter is recorded, because root authorization is judged against it.
    assert_eq!(count_rel(&store, "REQUESTED").await, 2);

    let mut r = store.inner.graph
        .execute(neo4rs::query(
            "MATCH (t:Transaction)-[a:ACTION]->(n) RETURN t.offset AS seq, a.index AS idx, labels(n)[0] AS kind ORDER BY seq"))
        .await.unwrap();
    let mut rows = Vec::new();
    while let Some(row) = r.next().await.unwrap() {
        rows.push((row.get::<i64>("seq").unwrap(), row.get::<i64>("idx").unwrap(), row.get::<String>("kind").unwrap()));
    }
    assert_eq!(rows, vec![(0, 0, "Created".to_string()), (1, 0, "Exercised".to_string())]);
}

/// A participant that witnesses only a nested action stores that action as a
/// root of its own sub-forest. The ACTION edge records where the action really
/// sat in the transaction, not where it sits after pruning.
#[tokio::test]
async fn a_pruned_root_keeps_its_position_in_the_original_tree() {
    let (_c, store) = start().await;
    let bob = [PartyId("bob".into())];
    // alice exercises on her own contract; the consequence creates a contract bob
    // signs. Bob is not an informee of the exercise, so he witnesses index 1 only.
    let tx = Transaction {
        seed: Seed::ZERO,
        submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Exercise(Exercise {
            target: ContractId("A".into()),
            choice: "Split".into(),
            actors: vec![PartyId("alice".into())],
            choice_observers: vec![],
            argument: serde_json::json!({}),
            consuming: false,
            consequences: vec![Action::Create(Create {
                contract_id: ContractId("c9".into()),
                code_ref: CodeRef("m#T".into()),
                signatories: vec![PartyId("bob".into())],
                observers: vec![],
                arguments: serde_json::json!({}),
            })],
        })],
    };
    assert!(matches!(apply_sequenced(&store, 0, &tx, &bob).await.unwrap(), ApplyOutcome::Applied));

    // Bob stored the create and not the exercise above it.
    assert_eq!(count_label(&store, "Created").await, 1);
    assert_eq!(count_label(&store, "Exercised").await, 0);
    assert_eq!(count_rel(&store, "CONSEQUENCE").await, 0);

    let mut r = store.inner.graph
        .execute(neo4rs::query("MATCH (t:Transaction)-[a:ACTION]->(n:Created) RETURN a.index AS idx, n.contract_id AS cid"))
        .await.unwrap();
    let row = r.next().await.unwrap().unwrap();
    assert_eq!(row.get::<i64>("idx").unwrap(), 1, "the create sat at preorder index 1");
    assert_eq!(row.get::<String>("cid").unwrap(), "c9");
}
