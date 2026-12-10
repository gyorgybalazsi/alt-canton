use altcanton_store::testing::TestServer;
use altcanton_store::SurrealStore;
use surrealdb::types::Value;

/// A fresh database on its own throwaway server. The server handle comes back so the
/// test holds it, and the server lives as long as the test.
async fn start() -> (TestServer, SurrealStore) {
    let server = TestServer::start().await;
    let store = SurrealStore::connect(&server.database("ledger").await).await.unwrap();
    (server, store)
}

/// Runs raw SurrealQL against the store and returns its last statement's value.
async fn q(store: &SurrealStore, sql: &str) -> Value {
    let mut r = store.db.query(sql).await.unwrap();
    let errors = r.take_errors();
    assert!(errors.is_empty(), "{sql}: {errors:?}");
    let last = r.num_statements() - 1;
    r.take::<Value>(last).unwrap()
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
    // Seed one active and one archived contract directly via SurrealQL.
    q(&store,
        "CREATE created:a1 SET contract_id = 'a1', template_name = 'm#T', offset = 1; \
         CREATE party:alice SET party_id = 'alice'; \
         RELATE created:a1->signatory->party:alice;"
    ).await;
    q(&store,
        "CREATE created:a2 SET contract_id = 'a2', template_name = 'm#T', offset = 1; \
         CREATE exercised:['local', 2, 0] SET choice_name = 'Archive', offset = 2; \
         RELATE exercised:['local', 2, 0]->target->created:a2; \
         RELATE exercised:['local', 2, 0]->consumes->created:a2;"
    ).await;

    let snap = store.snapshot_for(&[
        ContractId("a1".into()), ContractId("a2".into()), ContractId("zzz".into()),
    ]).await.unwrap();

    assert_eq!(snap.contract_info(&ContractId("a1".into())).unwrap().status, ContractStatus::Active);
    assert_eq!(snap.contract_info(&ContractId("a2".into())).unwrap().status, ContractStatus::Archived);
    assert_eq!(snap.contract_info(&ContractId("zzz".into())).unwrap().status, ContractStatus::Unknown);
    assert_eq!(snap.contract_info(&ContractId("a1".into())).unwrap().signatories,
               vec![altcanton_model::PartyId("alice".into())]);
}

/// Issue #291: `snapshot_for` reads every id in one call. Each contract's every field holds
/// a value a dropped field could not produce (a domain, a counter above 0, a signatory, an
/// observer, each status), and the ids are interleaved with an unknown one, so a batched read
/// that dropped a field, or paired a result with the wrong id, fails.
///
/// Issue #401: the domain, the counter and the transit state come from `reassignment`
/// records linked by `unassigns` and `assigns`, never from `created`. `b1` was created on
/// `dz` and assigned to `da`, so a read of `created.domain` alone answers `dz`; each
/// contract also holds a half below its deciding one, which a read must ignore.
#[tokio::test]
async fn one_snapshot_reads_every_field_of_every_id() {
    use altcanton_model::DomainId;
    use altcanton_validation::ContractInfo;
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();
    q(&store,
        "CREATE party:alice SET party_id = 'alice'; \
         CREATE party:bob SET party_id = 'bob'; \
         CREATE party:carol SET party_id = 'carol'; \
         CREATE created:b1 SET contract_id = 'b1', template_name = 'm#T', offset = 1, domain = 'dz'; \
         CREATE reassignment:['dz', 5] SET kind = 'unassign', counter = 3, source = 'dz', target = 'da', ledger_offset = 5; \
         CREATE reassignment:['da', 6] SET kind = 'assign', counter = 3, source = 'dz', target = 'da', ledger_offset = 6; \
         CREATE reassignment:['dz', 2] SET kind = 'unassign', counter = 2, source = 'dz', target = 'dq', ledger_offset = 7; \
         RELATE reassignment:['dz', 5]->unassigns->created:b1; RELATE reassignment:['da', 6]->assigns->created:b1; \
         RELATE reassignment:['dz', 2]->unassigns->created:b1; \
         RELATE created:b1->signatory->party:alice; RELATE created:b1->observer->party:bob; \
         CREATE created:b2 SET contract_id = 'b2', template_name = 'm#T', offset = 1, domain = 'db'; \
         RELATE created:b2->signatory->party:bob; RELATE created:b2->observer->party:carol; \
         CREATE exercised:['db', 2, 0] SET choice_name = 'Archive', offset = 2; \
         RELATE exercised:['db', 2, 0]->consumes->created:b2; \
         CREATE created:b3 SET contract_id = 'b3', template_name = 'm#T', offset = 1, domain = 'dy'; \
         CREATE reassignment:['dy', 3] SET kind = 'assign', counter = 1, source = 'dy', target = 'da', ledger_offset = 3; \
         CREATE reassignment:['da', 4] SET kind = 'unassign', counter = 2, source = 'da', target = 'dc', ledger_offset = 4; \
         RELATE reassignment:['dy', 3]->assigns->created:b3; RELATE reassignment:['da', 4]->unassigns->created:b3; \
         RELATE created:b3->signatory->party:carol; RELATE created:b3->signatory->party:alice;"
    ).await;

    let ids: Vec<ContractId> = ["b3", "zzz", "b1", "b2"].iter().map(|i| ContractId(i.to_string())).collect();
    let snap = store.snapshot_for(&ids).await.unwrap();
    let info = |i: &str| snap.contract_info(&ContractId(i.into())).unwrap();
    let p = |i: &str| PartyId(i.into());
    let d = |i: &str| Some(DomainId::new(i).unwrap());

    assert_eq!(info("b1"), ContractInfo { status: ContractStatus::Active,
        signatories: vec![p("alice")], observers: vec![p("bob")], domain: d("da"), counter: 3 });
    assert_eq!(info("b2"), ContractInfo { status: ContractStatus::Archived,
        signatories: vec![p("bob")], observers: vec![p("carol")], domain: d("db"), counter: 0 });
    let mut b3 = info("b3");
    b3.signatories.sort();
    assert_eq!(b3, ContractInfo {
        status: ContractStatus::ReassignedAway { target: DomainId::new("dc").unwrap(), counter: 2 },
        signatories: vec![p("alice"), p("carol")], observers: vec![], domain: d("da"), counter: 2 });
    assert_eq!(info("zzz"), ContractInfo { status: ContractStatus::Unknown,
        signatories: vec![], observers: vec![], domain: None, counter: 0 });
    // The batched read and the single read agree, id by id.
    for id in &ids {
        let mut one = store.contract_info_async(id).await.unwrap();
        let mut many = snap.contract_info(id).unwrap();
        one.signatories.sort();
        many.signatories.sort();
        assert_eq!(one, many, "{}", id.0);
    }
    // No ids, no query.
    let empty = store.snapshot_for(&[]).await.unwrap();
    assert_eq!(empty.contract_info(&ContractId("b1".into())).unwrap().status, ContractStatus::Unknown);
}

/// Issue #401: `latest_move` replays piece 2c's write rule, which changed a contract's
/// state only for a half above its counter, or for an assignment at its counter to the
/// domain it was in transit to. Each contract holds two halves at one counter, applied in
/// the order its `ledger_offset`s give, and one case per tie the rule breaks.
#[tokio::test]
async fn the_deciding_half_follows_piece_2cs_rule() {
    use altcanton_model::DomainId;
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();
    // `[contract, (kind, target, ledger_offset)...]`, every half at counter 4 from `s`.
    type Half = (&'static str, &'static str, i64);
    let cases: [(&str, &[Half]); 6] = [
        // The assignment overtook its unassignment: it applied first, so it decides.
        ("e1", &[("assign", "t", 1), ("unassign", "t", 2)]),
        // The usual order: in transit to `t`, then assigned there.
        ("e2", &[("unassign", "t", 1), ("assign", "t", 2)]),
        // An assignment elsewhere at the in-transit counter: 2c ignored it.
        ("e3", &[("unassign", "t", 1), ("assign", "x", 2)]),
        // Two assignments at one counter: the first applied decides.
        ("e4", &[("assign", "x", 1), ("assign", "t", 2)]),
        // An unassignment alone: in transit.
        ("e5", &[("unassign", "t", 1)]),
        // An assignment elsewhere applied first decides too: 2c's counter was below it then.
        ("e6", &[("assign", "x", 1), ("unassign", "t", 2)]),
    ];
    let mut sql = String::new();
    for (c, halves) in cases {
        sql += &format!("CREATE created:{c} SET contract_id = '{c}', template_name = 'm#T', domain = 's'; ");
        for (i, (kind, target, lo)) in halves.iter().enumerate() {
            let edge = if *kind == "assign" { "assigns" } else { "unassigns" };
            // Record ids sort opposite to the order the halves applied in: edge order
            // follows the record id (the domain), never the apply order.
            let r = 9 - i;
            sql += &format!("CREATE reassignment:['{c}', {r}] SET kind = '{kind}', counter = 4, source = 's', \
                target = '{target}', ledger_offset = {lo}; \
                RELATE reassignment:['{c}', {r}]->{edge}->created:{c}; ");
        }
    }
    q(&store, &sql).await;
    let d = |s: &str| DomainId::new(s).unwrap();
    let state = |c: &str| {
        let store = &store;
        let c = ContractId(c.into());
        async move { let i = store.contract_info_async(&c).await.unwrap(); (i.status, i.domain, i.counter) }
    };
    let active = |on: &str| (ContractStatus::Active, Some(d(on)), 4);
    let away = (ContractStatus::ReassignedAway { target: d("t"), counter: 4 }, Some(d("s")), 4);
    assert_eq!(state("e1").await, active("t"));
    assert_eq!(state("e2").await, active("t"));
    assert_eq!(state("e3").await, away.clone());
    assert_eq!(state("e4").await, active("x"));
    assert_eq!(state("e5").await, away);
    assert_eq!(state("e6").await, active("x"));
}

/// Issue #401: a store written before this change still holds piece 2c's fields on
/// `created`: `domain` rewritten to where the contract went, `reassigned_to` and the counter.
/// They are read nowhere, so the halves alone decide, and no migration is needed. The stale
/// values here disagree with the halves, so a read of any of them fails.
#[tokio::test]
async fn a_store_written_before_401_reads_its_halves_not_its_stale_fields() {
    use altcanton_model::DomainId;
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();
    q(&store,
        "CREATE created:o1 SET contract_id = 'o1', template_name = 'm#T', domain = 'dq', \
             reassigned_to = 'dz', reassignment_counter = 7; \
         CREATE reassignment:['da', 1] SET kind = 'unassign', counter = 1, source = 'da', target = 'db', ledger_offset = 1; \
         CREATE reassignment:['db', 2] SET kind = 'assign', counter = 1, source = 'da', target = 'db', ledger_offset = 2; \
         RELATE reassignment:['da', 1]->unassigns->created:o1; RELATE reassignment:['db', 2]->assigns->created:o1;"
    ).await;
    let i = store.contract_info_async(&ContractId("o1".into())).await.unwrap();
    assert_eq!((i.status, i.domain, i.counter), (ContractStatus::Active, Some(DomainId::new("db").unwrap()), 1));
}

use altcanton_model::{CodeRef, NonEmpty, PartyId};
use altcanton_model::fm;
use altcanton_model::transaction::{Action, Create, Transaction};


#[tokio::test]
async fn commit_create_then_read_active() {
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();
    let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())], roots: vec![
        Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]), contract_id: ContractId("c0".into()), code_ref: CodeRef::new("m", "T"),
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
        Action::Create(Create { salt: altcanton_model::Salt([3; 32]), created_at: 1_764_000_123_456_789, package: altcanton_model::PackageId([9; 32]), contract_id: ContractId("c0".into()), code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(PartyId("alice".into())), observers: vec![PartyId("bob".into())],
            arguments: fm!{"x" => 1i64} })
    ] };
    let committed = store.commit(&tx).await.unwrap();
    let cid = &committed.contract_ids[0];

    let row = store.resolve_contract(cid).await.unwrap().unwrap();
    // Not the all-sevens most fixtures use, so a read that ignored the record
    // and returned a fixed package could not pass.
    assert_eq!(row.package, altcanton_model::PackageId([9; 32]));
    // The ledger time design, L3 and L4: neither reads back as a dropped field would.
    assert_eq!(row.salt, altcanton_model::Salt([3; 32]));
    assert_eq!(row.created_at, 1_764_000_123_456_789);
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
        Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]), contract_id: ContractId("c0".into()), code_ref: CodeRef::new("m", "T"),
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
            choice_observers: vec![], argument: fm!{}, consuming: true, consequences: vec![], interface: None })],
    };
    store.commit(&archive(cid.clone())).await.unwrap();
    // Second archive of the same contract must fail, and roll back whole: the counter
    // it bumped is not bumped, so the next commit takes the very next offset.
    let before = store.commit(&archive(cid.clone())).await.unwrap_err();
    assert!(format!("{before:?}").contains("is absent or archived"), "{before:?}");

    // The store is still usable after a rejected archival, and nothing of the rejected
    // transaction landed: the next commit takes the offset the rejected one would have.
    let another = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())], roots: vec![
        Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]), contract_id: ContractId("c1".into()), code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(PartyId("alice".into())), observers: vec![], arguments: fm!{} })
    ] };
    let next = store.commit(&another).await.unwrap();
    assert_eq!(next.offset.0, 3, "the rejected archival consumed no offset");
}

/// The schema alone refuses a second archival: `consumes` is unique on `out`. The guard
/// in `commit` stops one first, so this writes the edges directly, past every guard, to
/// prove the index is not a control that could be deleted without a test noticing.
#[tokio::test]
async fn the_schema_refuses_a_second_consumes_edge_on_one_contract() {
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();
    q(&store, "CREATE created:c; CREATE exercised:['local', 1, 0]; CREATE exercised:['local', 2, 0]; \
        RELATE exercised:['local', 1, 0]->consumes->created:c;").await;
    let mut r = store.db.query("RELATE exercised:['local', 2, 0]->consumes->created:c").await.unwrap();
    let errors = r.take_errors();
    assert!(errors.values().any(|e| e.message().contains("consumes_out")), "{errors:?}");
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
        Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]), contract_id: ContractId("c0".into()), code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(PartyId("alice".into())), observers: vec![], arguments: fm!{} })
    ] };
    let cid = store.commit(&create).await.unwrap().contract_ids[0].clone();
    let archive = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())], roots: vec![
        Action::Exercise(Exercise { target: cid.clone(), choice: "Archive".into(),
            actors: NonEmpty::one(PartyId("alice".into())), choice_observers: vec![], argument: fm!{},
            consuming: true, consequences: vec![], interface: None })
    ] };
    store.commit(&archive).await.unwrap();

    // A non-consuming exercise on the now-archived contract must be rejected by commit().
    let nonconsuming = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())], roots: vec![
        Action::Exercise(Exercise { target: cid.clone(), choice: "Peek".into(),
            actors: NonEmpty::one(PartyId("alice".into())), choice_observers: vec![], argument: fm!{},
            consuming: false, consequences: vec![], interface: None })
    ] };
    assert!(store.commit(&nonconsuming).await.is_err());

    // A fetch on the archived contract must likewise be rejected by commit().
    let fetch = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())], roots: vec![
        Action::Fetch(Fetch { target: cid, actors: NonEmpty::one(PartyId("alice".into())), interface: None })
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
        Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]), contract_id: ContractId("c0".into()), code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(PartyId("alice".into())), observers: vec![], arguments: fm!{} })
    ] };
    let c0 = store.commit(&seed).await.unwrap().contract_ids[0].clone();

    // Root = non-consuming Exercise on c0 with two Create consequences (local 1, local 2).
    // Preorder indices: 0 = Exercise, 1 = create(1), 2 = create(2).
    let child = |local: u32| Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]), contract_id: ContractId(format!("c{local}")),
        code_ref: CodeRef::new("m", "T"), signatories: NonEmpty::one(PartyId("alice".into())),
        observers: vec![], arguments: fm!{} });
    let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())], roots: vec![
        Action::Exercise(Exercise { target: c0, choice: "Do".into(),
            actors: NonEmpty::one(PartyId("alice".into())), choice_observers: vec![], argument: fm!{},
            consuming: false, consequences: vec![child(1), child(2)], interface: None })
    ] };
    let committed = store.commit(&tx).await.unwrap();
    let offset = committed.offset.0;

    // contract_ids follow preorder over Creates: index 0 = child(1), index 1 = child(2),
    // carrying the ids supplied on the input transaction.
    assert_eq!(committed.contract_ids[0].0, "c1");
    assert_eq!(committed.contract_ids[1].0, "c2");

    // The Exercised record (this txn's root) has two CONSEQUENCE edges to the two Created
    // children, ordered by `index` 0,1 and pointing at the preorder-matching contract_ids.
    let got = q(&store, &format!(
        "SELECT index, out.contract_id AS cid FROM consequence \
         WHERE in IN (SELECT VALUE out FROM action WHERE in = transaction:['local', {offset}]) \
         ORDER BY index"
    )).await;
    let got: Vec<(i64, String)> = match got {
        Value::Array(a) => a.iter().map(|r| {
            let Value::Object(o) = r else { panic!("{r:?}") };
            let Some(Value::Number(surrealdb::types::Number::Int(i))) = o.get("index") else { panic!("{o:?}") };
            let Some(Value::String(c)) = o.get("cid") else { panic!("{o:?}") };
            (*i, c.clone())
        }).collect(),
        other => panic!("{other:?}"),
    };
    assert_eq!(got, vec![
        (0, "c1".to_string()),
        (1, "c2".to_string()),
    ]);
}

#[tokio::test]
async fn resolve_contract_reconstructs_the_payload_including_a_timestamp() {
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();
    // `at` is the reason this test names a timestamp. The write path stores it as a
    // SurrealDB datetime, so a read path with no DateTime arm drops the leaf
    // entirely and the round trip loses a field without erroring.
    let args = fm!{
        "amount" => 100i64, "owner" => "alice", "tags" => vec!["x", "y"],
        "at" => altcanton_model::Value::Timestamp(1_700_000_000_000_000),
    };
    let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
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
        roots: vec![Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
            contract_id: ContractId("cid-farfuture".into()), code_ref: CodeRef::new("m", "Iou"),
            signatories: NonEmpty::one(PartyId("alice".into())), observers: vec![],
            arguments: fm!{"at" => altcanton_model::Value::Timestamp(i64::MAX)},
        })] };
    let err = store.commit(&tx).await.unwrap_err();
    assert!(format!("{err:?}").contains("outside the range"), "{err:?}");

    // And nothing was stored under a substituted value.
    assert!(store.resolve_contract(&ContractId("cid-farfuture".into())).await.unwrap().is_none());
}

/// One create whose payload is `args`.
fn create_of(cid: &str, args: altcanton_model::FieldMap) -> Transaction {
    Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
            contract_id: ContractId(cid.into()), code_ref: CodeRef::new("m", "Iou"),
            signatories: NonEmpty::one(PartyId("alice".into())), observers: vec![],
            arguments: args,
        })] }
}

/// Every kind, nested, with the values a lossy projection would confuse: a party beside
/// text of the same string, `Some(None)` beside `None`, a date beside a timestamp of the
/// same instant, a 38-digit numeric `rust_decimal` cannot hold, an empty text-map key.
fn every_kind() -> altcanton_model::FieldMap {
    use altcanton_model::{Numeric, Value as V};
    use std::collections::BTreeMap;
    let text = |s: &str| V::Text(s.into());
    fm!{
        "unit" => V::Unit,
        "flag" => true,
        "n" => -7i64,
        "price" => V::Numeric(Numeric::new(-12_345, 2).unwrap()),
        "huge" => V::Numeric(Numeric::new(99_999_999_999_999_999_999_999_999_999_999_999_999, 10).unwrap()),
        "who" => V::Party("alice".into()),
        "who_text" => text("alice"),
        "cid" => V::ContractId("00ab".into()),
        "at" => V::Timestamp(86_400_000_000),
        "day" => V::Date(1),
        "none" => V::Optional(None),
        "some_none" => V::Optional(Some(Box::new(V::Optional(None)))),
        "tags" => V::TextMap(BTreeMap::from([("".to_string(), text("empty key")), ("a.b".to_string(), V::Unit)])),
        "book" => V::gen_map(vec![(V::Int64(2), text("b")), (V::Party("p".into()), text("a"))]).unwrap(),
        "order" => V::Record(BTreeMap::from([("side".to_string(), V::Enum("Buy".into())),
            ("fill".to_string(), V::Variant("Partial".into(), Box::new(V::List(vec![V::Int64(1), V::Unit]))))])),
    }
}

/// The store keeps a payload's canonical bytes and reads it back through the strict
/// decoder, so every kind returns exactly, including what its projection loses.
#[tokio::test]
async fn every_kind_reads_back_exactly() {
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();
    store.commit(&create_of("cid-every", every_kind())).await.unwrap();
    let row = store.resolve_contract(&ContractId("cid-every".into())).await.unwrap().unwrap();
    assert_eq!(row.arguments, every_kind());
}

/// The projection is canton-event-graph-syncer's `daml_to_value`, row for row, so one query
/// reads both sources.
#[tokio::test]
async fn the_projection_has_the_syncers_shapes() {
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();
    store.commit(&create_of("cid-proj", every_kind())).await.unwrap();
    let got = q(&store, "SELECT VALUE create_arguments FROM ONLY created:⟨cid-proj⟩").await.into_json_value();
    let want = serde_json::json!({
        "unit": {}, "flag": true, "n": -7,
        "price": "-123.45",
        // 38 digits: more than `rust_decimal` holds, so the text, never a rounded decimal.
        "huge": "9999999999999999999999999999.9999999999",
        "who": "alice", "who_text": "alice", "cid": "00ab",
        "at": "1970-01-02T00:00:00Z", "day": "1970-01-02T00:00:00Z",
        "none": null, "some_none": null,
        "tags": { "": "empty key", "a.b": {} },
        "book": [ { "key": 2, "value": "b" }, { "key": "p", "value": "a" } ],
        "order": { "side": "Buy", "fill": { "constructor": "Partial", "value": [1, {}] } },
    });
    assert_eq!(got, want, "{}", serde_json::to_string_pretty(&got).unwrap());
    // A numeric that fits is a decimal, not a string, so SurrealQL can compare and sum it.
    let kind = q(&store, "SELECT VALUE type::of(create_arguments.price) FROM ONLY created:⟨cid-proj⟩").await;
    assert_eq!(kind.into_json_value(), serde_json::json!("decimal"));
}

/// A payload at the depth limit, through each kind of container, a gen map's two levels
/// (`[{ key, value }]`) included. SurrealDB 4.0.1 hangs on a write nested about 97 levels
/// deep, and a hang is a store error, which stops the node, so the projection stops at
/// `PROJECTION_LEVELS` and the bytes keep the rest.
#[tokio::test]
async fn a_payload_at_the_depth_limit_is_stored_and_read_back() {
    use altcanton_model::Value as V;
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();
    for (i, wrap) in [
        (|v| V::GenMap(vec![(V::Unit, v)])) as fn(V) -> V,
        |v| V::Variant("C".into(), Box::new(v)),
        |v| V::Optional(Some(Box::new(v))),
        |v| V::List(vec![v]),
        |v| V::Record(std::collections::BTreeMap::from([("a".to_string(), v)])),
        |v| V::TextMap(std::collections::BTreeMap::from([("a".to_string(), v)])),
    ].into_iter().enumerate() {
        let mut v = V::Int64(1);
        for _ in 1..altcanton_model::value::MAX_DEPTH { v = wrap(v); }
        let args = fm!{"v" => v};
        assert_eq!(args.validate(), Ok(()));
        let cid = format!("cid-deep-{i}");
        store.commit(&create_of(&cid, args.clone())).await.unwrap();
        let row = store.resolve_contract(&ContractId(cid.clone())).await.unwrap().unwrap();
        assert_eq!(row.arguments, args);
        // Every kind but the optional, which projects as its inner value, reaches the cut.
        let cut = q(&store, &format!(
            "RETURN string::contains(<string> (SELECT VALUE create_arguments FROM ONLY created:⟨{cid}⟩), \
             '{}')", altcanton_store::script::PROJECTED_TOO_DEEP)).await;
        assert_eq!(cut, Value::Bool(i != 2), "wrapper {i}");
    }
}

/// An exercise's argument keeps its canonical bytes beside the projection, so the bytes
/// are there for whatever reads an exercise's payload exactly.
#[tokio::test]
async fn a_committed_choice_argument_keeps_its_canonical_bytes() {
    use altcanton_model::transaction::Exercise;
    use altcanton_model::Value as V;
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();
    store.commit(&create_of("cid-ex", fm!{"n" => 1i64})).await.unwrap();
    let arg = fm!{"to" => V::Party("bob".into()), "memo" => V::Optional(None)};
    let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Exercise(Exercise {
            target: ContractId("cid-ex".into()), choice: "Touch".into(),
            actors: NonEmpty::one(PartyId("alice".into())), choice_observers: vec![],
            argument: arg.clone(), consuming: false, consequences: vec![],
            interface: None,
        })] };
    store.commit(&tx).await.unwrap();
    let Value::Array(a) = q(&store, "SELECT VALUE choice_argument_canon FROM exercised").await else { panic!() };
    let [Value::Bytes(b)] = a.as_slice() else { panic!("{a:?}") };
    assert_eq!(altcanton_model::FieldMap::decode(b), Ok(arg));
}

/// A stored payload whose bytes no writer produced fails the read, naming the field, rather
/// than rebuilding a payload that disagrees with the contract id hashed from it.
#[tokio::test]
async fn a_payload_whose_stored_bytes_are_damaged_fails_the_read() {
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();
    store.commit(&create_of("cid-bad", fm!{"n" => 1i64})).await.unwrap();
    q(&store, "UPDATE created:⟨cid-bad⟩ SET create_arguments_canon = <bytes> 'junk'").await;
    let err = store.resolve_contract(&ContractId("cid-bad".into())).await.unwrap_err();
    assert!(format!("{err:?}").contains("create_arguments_canon"), "{err:?}");
    q(&store, "UPDATE created:⟨cid-bad⟩ UNSET create_arguments_canon").await;
    let err = store.resolve_contract(&ContractId("cid-bad".into())).await.unwrap_err();
    assert!(format!("{err:?}").contains("create_arguments_canon: absent"), "{err:?}");
}

/// A payload `validate` refuses is refused at the write, so no contract is stored that the
/// strict read could never resolve. Without the check in `fieldmap_canon`, the commit
/// succeeds and every later read of the contract fails.
#[tokio::test]
async fn a_payload_validate_refuses_is_refused_at_the_write() {
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();
    let err = store.commit(&create_of("cid-unnamed", fm!{"a b" => 1i64})).await.unwrap_err();
    assert!(format!("{err:?}").contains("is not a name"), "{err:?}");
    assert!(store.resolve_contract(&ContractId("cid-unnamed".into())).await.unwrap().is_none());
}

#[tokio::test]
async fn created_record_has_native_typed_arguments() {
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();
    let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
            contract_id: ContractId("cid-native".into()), code_ref: CodeRef::new("m", "Iou"),
            signatories: NonEmpty::one(PartyId("alice".into())), observers: vec![],
            arguments: fm!{"amount" => 100i64, "owner" => "alice", "meta_ref" => "r1"},
        })] };
    store.commit(&tx).await.unwrap();

    // amount comes back as a native integer and meta_ref as a native string, inside
    // the `create_arguments` object, which a SurrealQL reader can query into.
    let row = q(&store,
        "SELECT create_arguments.amount AS amount, create_arguments.meta_ref AS meta_ref, \
                template_module AS module, template_name AS name \
         FROM ONLY created:⟨cid-native⟩"
    ).await;
    let Value::Object(row) = row else { panic!("{row:?}") };
    assert_eq!(row.get("amount"), Some(&Value::Number(surrealdb::types::Number::Int(100))));
    assert_eq!(row.get("meta_ref"), Some(&Value::String("r1".into())));
    // Directional: reading the two fields by name is what pins which one
    // holds which half of the code ref. `resolve_contract` round-trips both, so
    // it passes even if the write and the read swap them.
    assert_eq!(row.get("module"), Some(&Value::String("m".into())));
    assert_eq!(row.get("name"), Some(&Value::String("Iou".into())));
}

#[tokio::test]
async fn create_payload_field_colliding_with_reserved_name_is_rejected() {
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();
    let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
            contract_id: ContractId("cid-reserved".into()), code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(PartyId("alice".into())), observers: vec![],
            arguments: fm!{"offset" => 7i64}, // collides with the structural `offset`
        })] };
    assert!(store.commit(&tx).await.is_err());

    // A second, independent payload. One payload holding both keys would reject
    // on `offset` and prove nothing about `template_module`.
    let tx2 = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
            contract_id: ContractId("cid-reserved-module".into()), code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(PartyId("alice".into())), observers: vec![],
            arguments: fm!{"template_module" => 7i64},
        })] };
    assert!(store.commit(&tx2).await.is_err());
}

#[tokio::test]
async fn create_payload_field_colliding_with_transient_name_is_rejected() {
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();
    let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
            contract_id: ContractId("cid-reserved-tmp".into()), code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(PartyId("alice".into())), observers: vec![],
            arguments: fm!{"tmp_offset" => 7i64}, // collides with the transient `tmp_offset`
        })] };
    assert!(store.commit(&tx).await.is_err());
}

#[tokio::test]
async fn exercised_record_has_native_typed_argument() {
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();
    let create = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
            contract_id: ContractId("cid-exercise-arg".into()), code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(PartyId("alice".into())), observers: vec![], arguments: fm!{} })] };
    let committed = store.commit(&create).await.unwrap();
    let cid = committed.contract_ids[0].clone();

    let exercise = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Exercise(Exercise { target: cid, choice: "Transfer".into(),
            actors: NonEmpty::one(PartyId("alice".into())), choice_observers: vec![],
            argument: fm!{"to" => "bob", "qty" => 3i64}, consuming: false, consequences: vec![], interface: None })] };
    store.commit(&exercise).await.unwrap();

    // to/qty come back as native typed values inside the `choice_argument` object.
    let row = q(&store,
        "SELECT choice_argument.to AS to, choice_argument.qty AS qty FROM ONLY exercised \
         WHERE choice_name = 'Transfer' LIMIT 1"
    ).await;
    let Value::Object(row) = row else { panic!("{row:?}") };
    assert_eq!(row.get("to"), Some(&Value::String("bob".into())));
    assert_eq!(row.get("qty"), Some(&Value::Number(surrealdb::types::Number::Int(3))));
}

/// A `created` record with no `template_module` is a record no writer here produced.
/// The read is loud rather than yielding an empty module, which separates a damaged
/// record from `Ok(None)`, which means no record at all.
#[tokio::test]
async fn resolve_contract_rejects_a_record_with_no_template_module() {
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();
    q(&store,
        "CREATE created:⟨old-shape⟩ SET contract_id = 'old-shape', template_name = 'm#T', offset = 0"
    ).await;
    let got = store.resolve_contract(&ContractId("old-shape".into())).await;
    // Every field read in `resolve_contract` maps its error to `Backend`, so the
    // variant alone would not say which field failed; the message names it.
    let Err(altcanton_validation::StoreError::Backend(msg)) = got else {
        panic!("expected a Backend error, got {got:?}")
    };
    assert!(msg.contains("template_module"), "the error should name the property, got: {msg}");
}

/// A `created` record with no package id names no build. The read is loud, as for a
/// missing module, rather than inventing one.
#[tokio::test]
async fn resolve_contract_rejects_a_record_with_no_package() {
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();
    q(&store,
        "CREATE created:⟨no-package⟩ SET contract_id = 'no-package', template_module = 'm', \
         template_name = 'T', offset = 0, arguments = {}"
    ).await;
    let got = store.resolve_contract(&ContractId("no-package".into())).await;
    let Err(altcanton_validation::StoreError::Backend(msg)) = got else {
        panic!("expected a Backend error, got {got:?}")
    };
    assert!(msg.contains("package"), "the error should name the property, got: {msg}");
}

/// A payload field named `package` would overwrite the package id on the record.
#[tokio::test]
async fn a_payload_field_named_package_is_rejected() {
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();
    let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())], roots: vec![
        Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]), contract_id: ContractId("c0".into()), code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(PartyId("alice".into())), observers: vec![],
            arguments: fm!{"package" => 1i64} })
    ] };
    assert!(store.commit(&tx).await.is_err());
}

/// `_lock` is not a structural field a reader sees, so it is easy to miss. This
/// module sets it on the target of an exercise or a fetch and removes it at the end
/// of the commit. Under Neo4j a payload field of that name was deleted by the first
/// exercise; the payload is its own object now, and the name stays reserved (see
/// `RESERVED_CREATED`).
#[tokio::test]
async fn a_payload_field_named_lock_is_rejected_rather_than_silently_deleted() {
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();
    let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
            contract_id: ContractId("cid-lock".into()), code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(PartyId("alice".into())), observers: vec![],
            arguments: fm!{"_lock" => 7i64, "v" => 1i64} })] };
    let err = store.commit(&tx).await.unwrap_err();
    assert!(format!("{err:?}").contains("_lock"), "{err:?}");
}

/// `tmp_tx` was `altcanton-view`'s transient marker under Neo4j. Nothing writes it
/// now, and the name stays reserved (see `RESERVED_CREATED`).
#[tokio::test]
async fn a_payload_field_named_tmp_tx_is_rejected() {
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();
    let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
            contract_id: ContractId("cid-tmp-tx".into()), code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(PartyId("alice".into())), observers: vec![],
            arguments: fm!{"tmp_tx" => 7i64} })] };
    let err = store.commit(&tx).await.unwrap_err();
    assert!(format!("{err:?}").contains("tmp_tx"), "{err:?}");
}

/// The 3c submission service holds one store and clones it into an `Arc` per request,
/// so a clone must share the connection rather than open a second one. This proves a
/// clone can read what the original committed; it does not by itself prove the
/// connection is shared. The real guarantee is `SurrealStore`'s `#[derive(Clone)]` over
/// `Surreal<Any>`, a handle onto one client, and `Clone` is a sync trait, so no
/// implementation of it could open a connection.
#[tokio::test]
async fn a_cloned_store_reads_what_the_original_wrote() {
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();
    let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())], roots: vec![
        Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]), contract_id: ContractId("c0".into()), code_ref: CodeRef::new("m", "T"),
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

/// A server that stops answering fails the call once the bound passes, rather than leaving it
/// waiting. A killed server refuses at once, so only a frozen one tests the bound: `pause`
/// stops the process, and the kernel keeps its socket open.
#[tokio::test]
async fn a_call_to_a_frozen_store_fails_at_its_bound() {
    let (server, store) = start().await;
    let store = store.with_timeout(std::time::Duration::from_secs(1));
    let _paused = server.pause();
    let started = std::time::Instant::now();
    let err = tokio::time::timeout(std::time::Duration::from_secs(20), store.bootstrap())
        .await
        .expect("the bound must end the call, not the test's own timeout")
        .unwrap_err();
    assert!(format!("{err:?}").contains("no answer from SurrealDB within 1s"), "{err:?}");
    assert!(started.elapsed() >= std::time::Duration::from_secs(1));
}

/// Two connections to one database, as two concurrent Layer 1 writers would hold.
async fn two_writers() -> (TestServer, SurrealStore, SurrealStore) {
    let server = TestServer::start().await;
    let cfg = server.database("ledger").await;
    let a = SurrealStore::connect(&cfg).await.unwrap();
    a.bootstrap().await.unwrap();
    let b = SurrealStore::connect(&cfg).await.unwrap();
    (server, a, b)
}

fn create_tx(name: &str) -> Transaction {
    Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())], roots: vec![
        Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]), contract_id: ContractId(name.into()), code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(PartyId("alice".into())), observers: vec![], arguments: fm!{} })
    ] }
}

/// Two Layer 1 commits sent at once over two connections do not serialize: **one of them
/// fails.** Both take the offset counter, and SurrealDB's transactions do not wait on each
/// other the way Neo4j's locks did, so the later commit fails on the write-write conflict.
/// Measured in CI on 2026-11-25: one commit of every concurrent pair failed, 20 of 40.
///
/// That conflict is also what stops two concurrent archivals of one contract, before
/// `commit`'s own guards run: a sabotage run with the `_lock` update and both archival
/// guards removed, and `consumes` written with `IGNORE`, still let only one archival of
/// each pair land. So no test here can isolate those guards under concurrency;
/// `double_archive_is_rejected_by_uniqueness_constraint` tests them in sequence.
///
/// Whatever lands takes distinct, gap-free offsets, because a failed commit rolls back
/// whole and consumes none.
#[tokio::test]
async fn concurrent_commits_conflict_and_land_on_gap_free_offsets() {
    let (_s, a, b) = two_writers().await;
    let mut offsets = Vec::new();
    let mut failed = 0;
    for round in 0..20 {
        let (ta, tb) = (create_tx(&format!("a{round}")), create_tx(&format!("b{round}")));
        let (ra, rb) = tokio::join!(a.commit(&ta), b.commit(&tb));
        for r in [ra, rb] {
            match r {
                Ok(c) => offsets.push(c.offset.0),
                Err(e) => { failed += 1; eprintln!("round {round}: {e:?}"); }
            }
        }
    }
    offsets.sort();
    let expected: Vec<i64> = (1..=offsets.len() as i64).collect();
    assert_eq!(offsets, expected, "landed offsets must be 1..=n with no repeat and no gap");
    // If this fails, concurrent commits now serialize, and the doc above is stale.
    assert!(failed > 0, "no concurrent commit failed in 20 rounds");
    eprintln!("{failed} of 40 concurrent commits failed on a conflict");
}

/// Issue #292: the bulk write checks every target against the store before any `consumes`
/// edge of its own transaction is written, so a contract an earlier action of the same
/// transaction consumed would read as active to a later one. `commit` catches that case in
/// preorder: an exercise or a fetch after the archival throws the commit back whole. A
/// target the store never held is refused too.
#[tokio::test]
async fn a_contract_consumed_earlier_in_one_commit_cannot_be_used_later_in_it() {
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();
    store.commit(&create_tx("c0")).await.unwrap();
    let alice = || NonEmpty::one(PartyId("alice".into()));
    let ex = |choice: &str, consuming: bool| Action::Exercise(Exercise { target: ContractId("c0".into()),
        choice: choice.into(), actors: alice(), choice_observers: vec![], argument: fm!{}, consuming,
        consequences: vec![], interface: None });
    let tx = |roots| Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())], roots };

    let err = store.commit(&tx(vec![ex("Archive", true), ex("Peek", false)])).await.unwrap_err();
    assert!(format!("{err:?}").contains("target contract c0 is absent or archived"), "{err:?}");
    let err = store.commit(&tx(vec![ex("Archive", true),
        Action::Fetch(Fetch { target: ContractId("c0".into()), actors: alice(), interface: None })])).await.unwrap_err();
    assert!(format!("{err:?}").contains("target contract c0 is absent or archived"), "{err:?}");
    let err = store.commit(&tx(vec![Action::Fetch(Fetch { target: ContractId("zz".into()), actors: alice(), interface: None })]))
        .await.unwrap_err();
    assert!(format!("{err:?}").contains("target contract zz is absent or archived"), "{err:?}");

    // Nothing of the three landed, and the contract is still active and unlocked.
    let info = store.contract_info_async(&ContractId("c0".into())).await.unwrap();
    assert_eq!(info.status, ContractStatus::Active);
    assert_eq!(q(&store, "RETURN created:c0._lock").await, Value::None);
    assert_eq!(store.commit(&create_tx("c1")).await.unwrap().offset.0, 2);
}

/// Issue #292: a commit locks its targets inside the transaction and drops every lock
/// before it commits, and the bulk write keeps every edge of a nested tree.
#[tokio::test]
async fn a_bulk_commit_writes_every_edge_and_leaves_no_lock() {
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();
    store.commit(&create_tx("c0")).await.unwrap();
    let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())], roots: vec![
        Action::Exercise(Exercise { target: ContractId("c0".into()), choice: "Bump".into(),
            actors: NonEmpty::one(PartyId("alice".into())), choice_observers: vec![PartyId("bob".into())],
            argument: fm!{}, consuming: true, consequences: vec![
                Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
                    contract_id: ContractId("c1".into()), code_ref: CodeRef::new("m", "T"),
                    signatories: NonEmpty::one(PartyId("alice".into())), observers: vec![PartyId("carol".into())], arguments: fm!{} }),
                Action::Fetch(Fetch { target: ContractId("c1".into()), actors: NonEmpty::one(PartyId("alice".into())), interface: None }),
            ], interface: None }),
    ] };
    assert_eq!(store.commit(&tx).await.unwrap().offset.0, 2);
    let n = |sql: &str| { let sql = sql.to_string(); let store = &store; async move {
        match q(store, &sql).await { Value::Array(a) => a.len(), other => panic!("{other:?}") } } };
    for (rel, want) in [("signatory", 2), ("observer", 1), ("acted", 2), ("choice_observer", 1), ("target", 2),
        ("consumes", 1), ("action", 2), ("consequence", 2), ("requested", 2)] {
        assert_eq!(n(&format!("SELECT VALUE id FROM {rel}")).await, want, "{rel}");
    }
    assert_eq!(n("SELECT VALUE id FROM created WHERE _lock != NONE").await, 0);
    assert_eq!(q(&store, "SELECT VALUE index FROM ONLY consequence:[exercised:['local', 2, 0], fetched:['local', 2, 2]]").await,
        Value::Number(surrealdb::types::Number::Int(1)));
    assert_eq!(q(&store, "SELECT VALUE offset FROM ONLY fetched:['local', 2, 2]").await,
        Value::Number(surrealdb::types::Number::Int(2)));
}

/// Issue #292: the store-side check sees every record of the write before it reads a
/// target, so `commit` refuses in preorder an action whose target a later action creates,
/// as the per-row write did by order: an exercise of a contract its own consequence creates.
#[tokio::test]
async fn a_contract_created_later_in_one_commit_cannot_be_used_before_it() {
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();
    let alice = || NonEmpty::one(PartyId("alice".into()));
    let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())], roots: vec![
        Action::Fetch(Fetch { target: ContractId("c9".into()), actors: alice(), interface: None }),
        Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
            contract_id: ContractId("c9".into()), code_ref: CodeRef::new("m", "T"),
            signatories: alice(), observers: vec![], arguments: fm!{} }),
    ] };
    let err = store.commit(&tx).await.unwrap_err();
    assert!(format!("{err:?}").contains("target contract c9 is absent or archived"), "{err:?}");
    // The other order commits.
    let mut ok = tx.clone();
    ok.roots.reverse();
    assert_eq!(store.commit(&ok).await.unwrap().offset.0, 1);
}

/// #264 I6: an exercise and a fetch through an interface project the interface's module,
/// name and build beside `choice_name`, in alt-canton's flat shapes; an action by template
/// projects none of the three. The two interfaces and builds differ, so a write that swapped
/// them, or projected the exercise's onto the fetch, would not pass.
#[tokio::test]
async fn an_action_through_an_interface_projects_the_interface_and_its_build() {
    use altcanton_model::transaction::InterfaceRef;
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();
    store.commit(&create_of("cid-if", fm!{})).await.unwrap();
    let alice = || NonEmpty::one(PartyId("alice".into()));
    let iface = |name: &str, b: u8| Some(InterfaceRef { code_ref: CodeRef::new("asset", name),
        package: altcanton_model::PackageId([b; 32]) });
    let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())], roots: vec![
        Action::Exercise(Exercise { target: ContractId("cid-if".into()), choice: "Give".into(), actors: alice(),
            choice_observers: vec![], argument: fm!{}, consuming: false, consequences: vec![
                Action::Fetch(Fetch { target: ContractId("cid-if".into()), actors: alice(),
                    interface: iface("Holding", 0xbb) }),
            ], interface: iface("Asset", 0xaa) }),
        Action::Exercise(Exercise { target: ContractId("cid-if".into()), choice: "Give".into(), actors: alice(),
            choice_observers: vec![], argument: fm!{}, consuming: false, consequences: vec![], interface: None }),
    ] };
    let offset = store.commit(&tx).await.unwrap().offset.0;
    let fields = "interface_module, interface_name, interface_package";
    let ex = q(&store, &format!(
        "SELECT {fields} FROM ONLY exercised:['local', {offset}, 0]")).await.into_json_value();
    assert_eq!(ex, serde_json::json!({ "interface_module": "asset", "interface_name": "Asset",
        "interface_package": "aa".repeat(32) }));
    let fetch = q(&store, &format!(
        "SELECT {fields} FROM ONLY fetched:['local', {offset}, 1]")).await.into_json_value();
    assert_eq!(fetch, serde_json::json!({ "interface_module": "asset", "interface_name": "Holding",
        "interface_package": "bb".repeat(32) }));
    // A template choice of the same name on the same contract stays a different record, and
    // carries none of the three fields: absent, not written as null.
    let plain = q(&store, &format!(
        "SELECT VALUE object::keys($this) FROM ONLY exercised:['local', {offset}, 2]")).await.into_json_value();
    let keys: Vec<String> = serde_json::from_value(plain).unwrap();
    assert!(keys.contains(&"choice_name".to_string()), "{keys:?}");
    assert!(!keys.iter().any(|k| k.starts_with("interface_")), "{keys:?}");
}
