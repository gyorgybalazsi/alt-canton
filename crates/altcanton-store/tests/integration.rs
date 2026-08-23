use altcanton_store::Neo4jStore;
use testcontainers_modules::{neo4j::Neo4j, testcontainers::runners::AsyncRunner};

async fn start() -> (impl Sized, Neo4jStore) {
    let container = Neo4j::default()
        .with_password("password")
        .start()
        .await
        .unwrap();
    let uri = format!(
        "neo4j://127.0.0.1:{}",
        container.get_host_port_ipv4(7687).await.unwrap()
    );
    let store = Neo4jStore::connect(&uri, "neo4j", "password")
        .await
        .unwrap();
    (container, store)
}

#[tokio::test]
async fn bootstrap_is_idempotent() {
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();
    store.bootstrap().await.unwrap(); // second run must not error
}

use altcanton_model::ContractId;
use altcanton_validation::{ContractStatus, LedgerStore};

#[tokio::test]
async fn reads_active_and_archived_and_unknown() {
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();
    // Seed one active and one archived contract directly via Cypher.
    store.graph.run(neo4rs::query(
        "CREATE (c:Created {contract_id:'a1', template_name:'m#T', offset:1}) \
         CREATE (p:Party {party_id:'alice'}) MERGE (c)-[:SIGNATORY]->(p)"
    )).await.unwrap();
    store.graph.run(neo4rs::query(
        "CREATE (c:Created {contract_id:'a2', template_name:'m#T', offset:1}) \
         CREATE (e:Exercised {choice_name:'Archive', offset:2}) \
         MERGE (e)-[:TARGET]->(c) MERGE (e)-[:CONSUMES]->(c)"
    )).await.unwrap();

    let snap = store.snapshot_for(&[
        ContractId("a1".into()), ContractId("a2".into()), ContractId("zzz".into()),
    ]).await.unwrap();

    assert_eq!(snap.contract_info(&ContractId("a1".into())).unwrap().status, ContractStatus::Active);
    assert_eq!(snap.contract_info(&ContractId("a2".into())).unwrap().status, ContractStatus::Archived);
    assert_eq!(snap.contract_info(&ContractId("zzz".into())).unwrap().status, ContractStatus::Unknown);
    assert_eq!(snap.contract_info(&ContractId("a1".into())).unwrap().signatories,
               vec![altcanton_model::PartyId("alice".into())]);
}

use altcanton_model::{CodeRef, NonEmpty, PartyId};
use altcanton_model::fm;
use altcanton_model::transaction::{Action, Create, Transaction};


#[tokio::test]
async fn commit_create_then_read_active() {
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();
    let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())], roots: vec![
        Action::Create(Create { contract_id: ContractId("c0".into()), code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(PartyId("alice".into())), observers: vec![], arguments: fm!{"x" => 1i64} })
    ] };
    let committed = store.commit(&tx).await.unwrap();
    assert_eq!(committed.contract_ids.len(), 1);
    let cid = &committed.contract_ids[0];
    let info = store.contract_info_async(cid).await.unwrap();
    assert_eq!(info.status, ContractStatus::Active);
    assert_eq!(info.signatories, vec![PartyId("alice".into())]);
}

#[tokio::test]
async fn resolve_contract_returns_code_ref_and_arguments() {
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();
    let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())], roots: vec![
        Action::Create(Create { contract_id: ContractId("c0".into()), code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(PartyId("alice".into())), observers: vec![PartyId("bob".into())],
            arguments: fm!{"x" => 1i64} })
    ] };
    let committed = store.commit(&tx).await.unwrap();
    let cid = &committed.contract_ids[0];

    let row = store.resolve_contract(cid).await.unwrap().unwrap();
    assert_eq!(row.code_ref, CodeRef::new("m", "T"));
    assert_eq!(row.arguments, fm!{"x" => 1i64});
    assert_eq!(row.signatories, vec!["alice".to_string()]);
    assert_eq!(row.observers, vec!["bob".to_string()]);
    assert!(row.active);

    let unknown = store.resolve_contract(&ContractId("zzz".into())).await.unwrap();
    assert!(unknown.is_none());
}

#[tokio::test]
async fn double_archive_is_rejected_by_uniqueness_constraint() {
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();
    // Create c, then commit two separate archiving transactions on it.
    let create = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())], roots: vec![
        Action::Create(Create { contract_id: ContractId("c0".into()), code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(PartyId("alice".into())), observers: vec![], arguments: fm!{} })
    ] };
    let committed = store.commit(&create).await.unwrap();
    let cid = committed.contract_ids[0].clone();

    let archive = |cid: altcanton_model::ContractId| Transaction {
        seed: altcanton_model::Seed::ZERO,
        submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Exercise(altcanton_model::transaction::Exercise {
            target: cid,
            choice: "Archive".into(), actors: NonEmpty::one(PartyId("alice".into())),
            choice_observers: vec![], argument: fm!{}, consuming: true, consequences: vec![] })],
    };
    store.commit(&archive(cid.clone())).await.unwrap();
    // Second archive of the same contract must fail on the CONSUMES uniqueness constraint.
    assert!(store.commit(&archive(cid)).await.is_err());

    // Sanity check that the store is still usable after a rejected archival — NOT a
    // regression guard for the rollback fix itself: this test runs sequentially on a
    // single pooled connection, so deadpool's checkout-time `RESET` would absorb an
    // un-rolled-back transaction here too, masking a missing `txn.rollback()`. Rollback
    // correctness is established by code review of the explicit commit-or-rollback
    // branch in `Neo4jStore::commit()`, not by this assertion.
    let another = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())], roots: vec![
        Action::Create(Create { contract_id: ContractId("c1".into()), code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(PartyId("alice".into())), observers: vec![], arguments: fm!{} })
    ] };
    assert!(store.commit(&another).await.is_ok());
}

use altcanton_model::transaction::{Exercise, Fetch};

// I1: commit() must re-check that a TARGET's Created is active *inside the commit txn*,
// not merely at snapshot time. A non-consuming exercise or a fetch whose target was
// archived by an earlier commit must be rejected by commit() directly (rolling back),
// closing the snapshot->commit window for non-consuming actions. This drives commit()
// straight (bypassing validate_and_commit) so it proves the store-layer guard itself.
#[tokio::test]
async fn commit_rejects_non_consuming_exercise_on_archived_target() {
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();

    // Create c, then archive it via a consuming exercise.
    let create = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())], roots: vec![
        Action::Create(Create { contract_id: ContractId("c0".into()), code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(PartyId("alice".into())), observers: vec![], arguments: fm!{} })
    ] };
    let cid = store.commit(&create).await.unwrap().contract_ids[0].clone();
    let archive = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())], roots: vec![
        Action::Exercise(Exercise { target: cid.clone(), choice: "Archive".into(),
            actors: NonEmpty::one(PartyId("alice".into())), choice_observers: vec![], argument: fm!{},
            consuming: true, consequences: vec![] })
    ] };
    store.commit(&archive).await.unwrap();

    // A non-consuming exercise on the now-archived contract must be rejected by commit().
    let nonconsuming = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())], roots: vec![
        Action::Exercise(Exercise { target: cid.clone(), choice: "Peek".into(),
            actors: NonEmpty::one(PartyId("alice".into())), choice_observers: vec![], argument: fm!{},
            consuming: false, consequences: vec![] })
    ] };
    assert!(store.commit(&nonconsuming).await.is_err());

    // A fetch on the archived contract must likewise be rejected by commit().
    let fetch = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())], roots: vec![
        Action::Fetch(Fetch { target: cid, actors: NonEmpty::one(PartyId("alice".into())) })
    ] };
    assert!(store.commit(&fetch).await.is_err());
}

// I2: commit a nested tree (an Exercise with two Create consequences) end-to-end and
// assert the CONSEQUENCE edges, their `index` ordering, and the assigned contract_ids
// all follow the transaction preorder.
#[tokio::test]
async fn commit_nested_tree_wires_consequence_edges_in_preorder() {
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();

    // Seed an active target c0 for the root exercise.
    let seed = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())], roots: vec![
        Action::Create(Create { contract_id: ContractId("c0".into()), code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(PartyId("alice".into())), observers: vec![], arguments: fm!{} })
    ] };
    let c0 = store.commit(&seed).await.unwrap().contract_ids[0].clone();

    // Root = non-consuming Exercise on c0 with two Create consequences (local 1, local 2).
    // Preorder indices: 0 = Exercise, 1 = create(1), 2 = create(2).
    let child = |local: u32| Action::Create(Create { contract_id: ContractId(format!("c{local}")),
        code_ref: CodeRef::new("m", "T"), signatories: NonEmpty::one(PartyId("alice".into())),
        observers: vec![], arguments: fm!{} });
    let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())], roots: vec![
        Action::Exercise(Exercise { target: c0, choice: "Do".into(),
            actors: NonEmpty::one(PartyId("alice".into())), choice_observers: vec![], argument: fm!{},
            consuming: false, consequences: vec![child(1), child(2)] })
    ] };
    let committed = store.commit(&tx).await.unwrap();
    let offset = committed.offset.0;

    // contract_ids follow preorder over Creates: index 0 = child(1), index 1 = child(2),
    // carrying the ids supplied on the input transaction.
    assert_eq!(committed.contract_ids[0].0, "c1");
    assert_eq!(committed.contract_ids[1].0, "c2");

    // The Exercised node (this txn's root) has two CONSEQUENCE edges to the two Created
    // children, ordered by `index` 0,1 and pointing at the preorder-matching contract_ids.
    let mut rows = store.graph.execute(neo4rs::query(
        "MATCH (t:Transaction {offset:$o})-[:ACTION]->(e:Exercised)-[r:CONSEQUENCE]->(c:Created) \
         RETURN r.index AS idx, c.contract_id AS cid ORDER BY r.index"
    ).param("o", offset)).await.unwrap();
    let mut got = Vec::new();
    while let Some(row) = rows.next().await.unwrap() {
        let idx: i64 = row.get("idx").unwrap();
        let cid: String = row.get("cid").unwrap();
        got.push((idx, cid));
    }
    assert_eq!(got, vec![
        (0, "c1".to_string()),
        (1, "c2".to_string()),
    ]);
}

#[tokio::test]
async fn resolve_contract_reconstructs_the_payload_including_a_timestamp() {
    let (_c, store) = start().await; // testcontainer helper at integration.rs:4
    store.bootstrap().await.unwrap();
    // `at` is the reason this test names a timestamp. The write path stores it as a
    // Neo4j temporal value, so a read path with no DateTime arm drops the leaf
    // entirely and the round trip loses a field without erroring.
    let args = fm!{
        "amount" => 100i64, "owner" => "alice", "tags" => vec!["x", "y"],
        "at" => altcanton_model::Scalar::Timestamp(1_700_000_000_000_000),
    };
    let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Create(Create {
            contract_id: ContractId("cid-rt".into()), code_ref: CodeRef::new("m", "Iou"),
            signatories: NonEmpty::one(PartyId("alice".into())), observers: vec![], arguments: args.clone() })] };
    store.commit(&tx).await.unwrap();

    let row = store.resolve_contract(&ContractId("cid-rt".into())).await.unwrap().unwrap();
    assert_eq!(row.arguments, args); // byte-identical round-trip
    assert_eq!(row.code_ref, CodeRef::new("m", "Iou"));
    assert!(row.active);
}

/// chrono represents about plus or minus 262,000 years; an i64 of micros spans about
/// 292,000. `i64::MAX` therefore has no datetime. Substituting one would store the Unix
/// epoch for a value the contract id was hashed from, so the store's copy would disagree
/// with its own content-addressed id, in silence. It reports instead.
#[tokio::test]
async fn a_timestamp_outside_the_representable_range_is_reported_not_substituted() {
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();
    let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Create(Create {
            contract_id: ContractId("cid-farfuture".into()), code_ref: CodeRef::new("m", "Iou"),
            signatories: NonEmpty::one(PartyId("alice".into())), observers: vec![],
            arguments: fm!{"at" => altcanton_model::Scalar::Timestamp(i64::MAX)},
        })] };
    let err = store.commit(&tx).await.unwrap_err();
    assert!(format!("{err:?}").contains("outside the range"), "{err:?}");

    // And nothing was stored under a substituted value.
    assert!(store.resolve_contract(&ContractId("cid-farfuture".into())).await.unwrap().is_none());
}

/// Neo4j refuses a collection inside a collection. A peer can build one, because the
/// codec recurses into `ValueList` and nothing flattens it now that `lower` is gone from
/// this path. The store names the fault itself rather than passing Neo4j something it will
/// refuse with `Neo.ClientError.Statement.TypeError`.
#[tokio::test]
async fn a_nested_list_is_reported_rather_than_handed_to_neo4j() {
    use altcanton_model::Scalar;
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();
    let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Create(Create {
            contract_id: ContractId("cid-nested".into()), code_ref: CodeRef::new("m", "Iou"),
            signatories: NonEmpty::one(PartyId("alice".into())), observers: vec![],
            arguments: fm!{"xs" => Scalar::List(vec![Scalar::List(vec![Scalar::Int(1)])])},
        })] };
    let err = store.commit(&tx).await.unwrap_err();
    assert!(format!("{err:?}").contains("nested list"), "{err:?}");
}

#[tokio::test]
async fn created_node_has_native_typed_properties() {
    let (_c, store) = start().await; // `start()` is the existing testcontainer helper at integration.rs:4
    store.bootstrap().await.unwrap();
    let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Create(Create {
            contract_id: ContractId("cid-native".into()), code_ref: CodeRef::new("m", "Iou"),
            signatories: NonEmpty::one(PartyId("alice".into())), observers: vec![],
            arguments: fm!{"amount" => 100i64, "owner" => "alice", "meta_ref" => "r1"},
        })] };
    store.commit(&tx).await.unwrap();

    // amount comes back as a native integer; meta.ref as a native string; no blob.
    let mut rows = store.graph.execute(neo4rs::query(
        "MATCH (c:Created {contract_id:'cid-native'}) \
         RETURN c.amount AS amount, c.meta_ref AS meta_ref, c.create_arguments AS blob, \
                c.template_module AS module, c.template_name AS name"
    )).await.unwrap();
    let row = rows.next().await.unwrap().unwrap();
    assert_eq!(row.get::<i64>("amount").unwrap(), 100);
    assert_eq!(row.get::<String>("meta_ref").unwrap(), "r1");
    assert!(row.get::<Option<String>>("blob").unwrap().is_none());
    // Directional: reading the two properties by name is what pins which one
    // holds which half of the code ref. `resolve_contract` round-trips both, so
    // it passes even if the write and the read swap them. `template_name` now
    // holds a template name, which is what it always claimed to.
    assert_eq!(row.get::<String>("module").unwrap(), "m");
    assert_eq!(row.get::<String>("name").unwrap(), "Iou");
}

#[tokio::test]
async fn create_payload_field_colliding_with_reserved_name_is_rejected() {
    let (_c, store) = start().await; // testcontainer helper at integration.rs:4
    store.bootstrap().await.unwrap();
    let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Create(Create {
            contract_id: ContractId("cid-reserved".into()), code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(PartyId("alice".into())), observers: vec![],
            arguments: fm!{"offset" => 7i64}, // collides with the structural `offset`
        })] };
    assert!(store.commit(&tx).await.is_err());

    // A second, independent payload. One payload holding both keys would reject
    // on `offset` and prove nothing about `template_module`.
    let tx2 = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Create(Create {
            contract_id: ContractId("cid-reserved-module".into()), code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(PartyId("alice".into())), observers: vec![],
            arguments: fm!{"template_module" => 7i64},
        })] };
    assert!(store.commit(&tx2).await.is_err());
}

#[tokio::test]
async fn create_payload_field_colliding_with_transient_name_is_rejected() {
    let (_c, store) = start().await; // testcontainer helper at integration.rs:4
    store.bootstrap().await.unwrap();
    let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Create(Create {
            contract_id: ContractId("cid-reserved-tmp".into()), code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(PartyId("alice".into())), observers: vec![],
            arguments: fm!{"tmp_offset" => 7i64}, // collides with the transient `tmp_offset`
        })] };
    assert!(store.commit(&tx).await.is_err());
}

#[tokio::test]
async fn exercised_node_has_native_arg_properties() {
    let (_c, store) = start().await; // testcontainer helper at integration.rs:4
    store.bootstrap().await.unwrap();
    let create = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Create(Create {
            contract_id: ContractId("cid-exercise-arg".into()), code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(PartyId("alice".into())), observers: vec![], arguments: fm!{} })] };
    let committed = store.commit(&create).await.unwrap();
    let cid = committed.contract_ids[0].clone();

    let exercise = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Exercise(Exercise { target: cid, choice: "Transfer".into(),
            actors: NonEmpty::one(PartyId("alice".into())), choice_observers: vec![],
            argument: fm!{"to" => "bob", "qty" => 3i64}, consuming: false, consequences: vec![] })] };
    store.commit(&exercise).await.unwrap();

    // arg.to/arg.qty come back as native typed properties; no choice_argument blob.
    let mut rows = store.graph.execute(neo4rs::query(
        "MATCH (e:Exercised {choice_name:'Transfer'}) \
         RETURN e.`arg.to` AS arg_to, e.`arg.qty` AS arg_qty, e.choice_argument AS blob"
    )).await.unwrap();
    let row = rows.next().await.unwrap().unwrap();
    assert_eq!(row.get::<String>("arg_to").unwrap(), "bob");
    assert_eq!(row.get::<i64>("arg_qty").unwrap(), 3);
    assert!(row.get::<Option<String>>("blob").unwrap().is_none());
}

/// A `Created` node written before the two-property split has no
/// `template_module`. neo4rs deserializes a null column into unit and `String`
/// rejects it, so the read is loud rather than yielding an empty module. That
/// separates a stale node from `Ok(None)`, which means no node at all.
#[tokio::test]
async fn resolve_contract_rejects_a_node_with_no_template_module() {
    let (_c, store) = start().await; // testcontainer helper at integration.rs:4
    store.bootstrap().await.unwrap();
    store.graph.run(neo4rs::query(
        "CREATE (c:Created {contract_id:'old-shape', template_name:'m#T', offset:0})"
    )).await.unwrap();
    let got = store.resolve_contract(&ContractId("old-shape".into())).await;
    // Every `row.get` in `resolve_contract` maps its error to `Backend`, so the
    // variant alone would not say which column failed. neo4rs does not name it,
    // so `resolve_contract` prefixes the property onto the message.
    let Err(altcanton_validation::StoreError::Backend(msg)) = got else {
        panic!("expected a Backend error, got {got:?}")
    };
    assert!(msg.contains("template_module"), "the error should name the property, got: {msg}");
}

/// `_lock` is not a structural property a reader sees, so it is easy to miss.
/// This module sets it on the target of an exercise or a fetch and removes it at
/// the end of the commit. Before it joined the reserved list, a contract created
/// with a `_lock` payload field kept the field until something targeted it, and
/// the first exercise deleted it: `resolve_contract` returned
/// `FieldMap({"v": Int(1)})` where the payload held `_lock` too. The id was
/// hashed from the payload that still had it.
#[tokio::test]
async fn a_payload_field_named_lock_is_rejected_rather_than_silently_deleted() {
    let (_c, store) = start().await; // testcontainer helper at integration.rs:4
    store.bootstrap().await.unwrap();
    let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Create(Create {
            contract_id: ContractId("cid-lock".into()), code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(PartyId("alice".into())), observers: vec![],
            arguments: fm!{"_lock" => 7i64, "v" => 1i64} })] };
    let err = store.commit(&tx).await.unwrap_err();
    assert!(format!("{err:?}").contains("_lock"), "{err:?}");
}

/// `tmp_tx` marks an `altcanton-view` `Transaction` node, and that module strips
/// it from every node in the transaction. This module never writes it, so the
/// guard here protects a contract the other writer would later damage.
#[tokio::test]
async fn a_payload_field_named_tmp_tx_is_rejected() {
    let (_c, store) = start().await; // testcontainer helper at integration.rs:4
    store.bootstrap().await.unwrap();
    let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Create(Create {
            contract_id: ContractId("cid-tmp-tx".into()), code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(PartyId("alice".into())), observers: vec![],
            arguments: fm!{"tmp_tx" => 7i64} })] };
    let err = store.commit(&tx).await.unwrap_err();
    assert!(format!("{err:?}").contains("tmp_tx"), "{err:?}");
}

/// The 3c submission service holds one store and clones it into an `Rc` per request,
/// so a clone must share the connection pool rather than open a second one. This
/// proves a clone can read what the original committed; it does not by itself prove
/// the pool is shared — a clone that opened a second pool against the same database
/// would pass it identically. The real guarantee is `Neo4jStore`'s `#[derive(Clone)]`
/// over `neo4rs::Graph`, which is reference-counted over a `deadpool` pool, and
/// `Clone` is a sync trait, so no implementation of it could open a connection.
#[tokio::test]
async fn a_cloned_store_reads_what_the_original_wrote() {
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();
    let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())], roots: vec![
        Action::Create(Create { contract_id: ContractId("c0".into()), code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(PartyId("alice".into())), observers: vec![],
            arguments: fm!{"x" => 1i64} })
    ] };
    // `commit` derives the stored id; the one in the `Create` is not it.
    let committed = store.commit(&tx).await.unwrap();
    let cid = committed.contract_ids[0].clone();

    let twin = store.clone();
    let row = twin.resolve_contract(&cid).await.unwrap().unwrap();
    assert_eq!(row.arguments, fm!{"x" => 1i64});
}
