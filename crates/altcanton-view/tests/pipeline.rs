use altcanton_model::fm;
use altcanton_model::transaction::{Action, Create, Exercise, Fetch, Transaction};
use altcanton_model::{CodeRef, ContractId, NonEmpty, PartyId, Seed};
use altcanton_validation::{Hash, ReasonCode};
use altcanton_view::{apply_sequenced, apply_views, record_skipped, ApplyOutcome, ParticipantStore};
use altcanton_store::testing::TestServer;
use altcanton_store::testing::{count, query, strings};

/// The domain a node runs when its configuration names none, which is every
/// node these tests start.
fn dom() -> altcanton_model::DomainId { altcanton_model::DomainId::default_domain() }

/// Captures the JSON a real subscriber writes, so a test can assert on the events
/// under test rather than on a function call. `set_default` is thread-local, so
/// each test's subscriber is its own and these tests still run in parallel.
#[derive(Clone)]
struct Buffer(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for Buffer {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Buffer {
    fn new() -> Self {
        Buffer(std::sync::Arc::new(std::sync::Mutex::new(Vec::new())))
    }

    fn subscriber(&self) -> impl tracing::Subscriber + Send + Sync {
        self.subscriber_at(tracing::Level::DEBUG)
    }

    fn subscriber_at(&self, level: tracing::Level) -> impl tracing::Subscriber + Send + Sync {
        let writer = self.clone();
        tracing_subscriber::fmt()
            .json()
            .with_current_span(true)
            .with_span_list(true)
            .with_max_level(level)
            .with_writer(move || writer.clone())
            .finish()
    }

    /// A subscriber filtered by target, the way an operator watching one crate
    /// writes it. This shape is why the pipeline's events carry their own `node`:
    /// naming a target disables every target it does not name, so the apply loop's
    /// span is gone and an event relying on it arrives anonymous.
    fn subscriber_for(&self, directives: &str) -> impl tracing::Subscriber + Send + Sync {
        let writer = self.clone();
        tracing_subscriber::fmt()
            .json()
            .with_current_span(true)
            .with_span_list(true)
            .with_env_filter(tracing_subscriber::EnvFilter::new(directives))
            .with_writer(move || writer.clone())
            .finish()
    }

    fn with_message(&self, message: &str) -> Vec<serde_json::Value> {
        String::from_utf8(self.0.lock().unwrap().clone())
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .filter(|e| e["fields"]["message"] == message)
            .collect()
    }
}

/// A global subscriber that records nothing and never lets `tracing` cache a callsite as
/// disabled. Without it, a test thread with no subscriber of its own that is first to reach a
/// callsite caches it as `never` for the whole process: while at most one dispatcher is
/// registered, tracing-core 0.1.36 (`callsite.rs`, `rebuild_callsite_interest` under
/// `Rebuilder::JustOne`) asks only the *calling thread's* default. A capturing test on another
/// thread then receives nothing from that callsite. `recording_a_skip_cannot_jump_the_watermark_over_a_gap`
/// reaches the gap event uncaptured, and the gap test's capture came back empty 3 times in 100
/// runs on 2026-12-02. Answering `sometimes` makes every event ask the current thread's
/// subscriber instead.
struct Undecided;

impl tracing::Subscriber for Undecided {
    fn register_callsite(&self, _: &'static tracing::Metadata<'static>) -> tracing::subscriber::Interest {
        tracing::subscriber::Interest::sometimes()
    }
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        false
    }
    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, _: &tracing::Event<'_>) {}
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

async fn start() -> (TestServer, ParticipantStore) {
    static UNDECIDED: std::sync::Once = std::sync::Once::new();
    UNDECIDED.call_once(|| tracing::subscriber::set_global_default(Undecided).unwrap());
    let container = TestServer::start().await;
    let uri = container.database("store").await;
    let store = ParticipantStore::connect("alice-node", &uri).await.unwrap();
    store.bootstrap().await.unwrap();
    (container, store)
}

/// How many `rel` edges the store holds. `rel` is the relation table's name.
async fn count_rel(store: &ParticipantStore, rel: &str) -> usize {
    count(&store.inner, &format!("SELECT VALUE id FROM {rel}")).await
}

fn p(s: &str) -> PartyId { PartyId(s.into()) }

/// One root create, as an `Action` rather than a `Transaction`: `apply_views`
/// takes reassembled subtrees, not a transaction.
fn a_create_action(cid: &str) -> Action {
    Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
        contract_id: ContractId(cid.into()),
        code_ref: CodeRef::new("m", "T"),
        signatories: NonEmpty::one(p("alice")),
        observers: vec![],
        arguments: fm! {"amount" => 1i64},
    })
}

fn create_tx(cid: &str, sig: &str) -> Transaction {
    Transaction {
        seed: Seed::ZERO,
        submitters: vec![PartyId(sig.into())],
        roots: vec![Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
            contract_id: ContractId(cid.into()),
            code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(PartyId(sig.into())),
            observers: vec![],
            arguments: fm!{"v" => 1i64},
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
            actors: NonEmpty::one(PartyId(sig.into())),
            choice_observers: vec![],
            argument: fm!{},
            consuming: true,
            consequences: vec![],
            interface: None,
        })],
    }
}

#[tokio::test]
async fn creates_then_archives_in_sequence() {
    let (_c, store) = start().await;
    let alice = [PartyId("alice".into())];
    // seq 0: create c0 (alice signs) -> stored active
    assert!(matches!(apply_sequenced(&store, &dom(), 0, &create_tx("c0", "alice"), &alice).await.unwrap(), ApplyOutcome::Applied));
    // seq 1: archive c0 -> applied, c0 now archived
    assert!(matches!(apply_sequenced(&store, &dom(), 1, &archive_tx("c0", "alice"), &alice).await.unwrap(), ApplyOutcome::Applied));
    // seq 2: archive c0 again -> rejected (already archived): first-sequenced-wins.
    // The code, not just the variant: §7.2's set has four codes reachable from this
    // function and a matches!(Rejected(_)) cannot tell them apart.
    match apply_sequenced(&store, &dom(), 2, &archive_tx("c0", "alice"), &alice).await.unwrap() {
        ApplyOutcome::Rejected(r) => assert_eq!(r.code, ReasonCode::Consistency),
        other => panic!("expected a rejection, got {other:?}"),
    }
    assert_eq!(store.applied_seq(&dom()).await.unwrap(), 2);
}

#[tokio::test]
async fn non_stakeholder_stores_nothing() {
    let (_c, store) = start().await;
    let bob = [PartyId("bob".into())];
    // alice's contract; bob hosts only bob -> witnesses nothing -> Skipped
    assert!(matches!(apply_sequenced(&store, &dom(), 0, &create_tx("c0", "alice"), &bob).await.unwrap(), ApplyOutcome::Skipped));
}

#[tokio::test]
async fn root_unauthorized_is_rejected() {
    let (_c, store) = start().await;
    let alice = [PartyId("alice".into())];
    // create signed by alice but submitted by bob; alice witnesses (signatory) -> root authz reject
    let mut tx = create_tx("c0", "alice");
    tx.submitters = vec![PartyId("bob".into())];
    assert!(matches!(apply_sequenced(&store, &dom(), 0, &tx, &alice).await.unwrap(), ApplyOutcome::Rejected(_)));
}

/// The same rejection as above, asserting the code rather than the variant. §7.2's
/// rule that a code is added in one place is only true if the apply path's rejections
/// key on `ReasonCode`, not a free string a reader has to pattern-match by hand.
#[tokio::test]
async fn a_rejection_names_its_reason_code_and_not_a_free_string() {
    let (_c, store) = start().await;
    let alice = [PartyId("alice".into())];
    let mut tx = create_tx("c0", "alice");
    tx.submitters = vec![PartyId("bob".into())];
    match apply_sequenced(&store, &dom(), 0, &tx, &alice).await.unwrap() {
        ApplyOutcome::Rejected(r) => assert_eq!(r.code, ReasonCode::RootAuthorization),
        other => panic!("expected a rejection, got {other:?}"),
    }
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
            actors: NonEmpty::one(PartyId("dan".into())),
            choice_observers: vec![PartyId("carol".into())], // carol witnesses this exercise
            argument: fm!{},
            consuming: false,
            consequences: vec![Action::Fetch(Fetch {
                target: ContractId("c0".into()),      // carol does not hold c0 (witnessed via divulgence)
                actors: NonEmpty::one(PartyId("dan".into())),
                interface: None,
            })],
            interface: None,
        })],
    };
    assert!(matches!(apply_sequenced(&store, &dom(), 0, &tx, &carol).await.unwrap(), ApplyOutcome::Applied));
    // Both witnessed events stored, but no target/consumes edges (divulged, unheld).
    assert_eq!(count(&store.inner, "SELECT VALUE id FROM exercised, fetched").await, 2);
    assert_eq!(count_rel(&store, "target").await, 0);
    assert_eq!(count_rel(&store, "consumes").await, 0);
    // Both nodes are witnessed, so the tree edge between them survives the
    // projection: the fetch is stored as a consequence of the exercise.
    assert_eq!(count_rel(&store, "consequence").await, 1);
}

fn create_then_consume_tx(cid: &str, sig: &str) -> Transaction {
    Transaction {
        seed: Seed::ZERO,
        submitters: vec![PartyId(sig.into())],
        roots: vec![
            Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
                contract_id: ContractId(cid.into()),
                code_ref: CodeRef::new("m", "T"),
                signatories: NonEmpty::one(PartyId(sig.into())),
                observers: vec![],
                arguments: fm!{"v" => 1i64},
            }),
            Action::Exercise(Exercise {
                target: ContractId(cid.into()),
                choice: "Archive".into(),
                actors: NonEmpty::one(PartyId(sig.into())),
                choice_observers: vec![],
                argument: fm!{},
                consuming: true,
                consequences: vec![],
                interface: None,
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
        apply_sequenced(&store, &dom(), 0, &create_then_consume_tx("c1", "alice"), &alice).await.unwrap(),
        ApplyOutcome::Applied
    ));
    assert_eq!(count_rel(&store, "consumes").await, 1);
    assert_eq!(count_rel(&store, "target").await, 1);

    // The contract is gone, so consuming it again is rejected.
    assert!(matches!(
        apply_sequenced(&store, &dom(), 1, &archive_tx("c1", "alice"), &alice).await.unwrap(),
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
    apply_sequenced(&store, &dom(), 0, &create_tx("c0", "alice"), &alice).await.unwrap();

    let row = store.inner.resolve_contract(&ContractId("c0".into())).await.unwrap().unwrap();
    assert_eq!(row.arguments, fm!{"v" => 1i64});
    assert_eq!(row.code_ref, CodeRef::new("m", "T"));
    assert_eq!(row.package, altcanton_model::PackageId([7; 32]), "the view writes the package the store reads back");
    assert_eq!(row.signatories, vec!["alice".to_string()]);
    assert!(row.active);

    // The view writes the record and the store reads it. Reading the two
    // fields by name is the only cross-crate check that both agree on which
    // half is which; the typed read above round-trips and so cannot fail on a
    // swap.
    assert_eq!(strings(&store.inner, "SELECT VALUE template_module FROM created:c0").await, ["m"]);
    assert_eq!(strings(&store.inner, "SELECT VALUE template_name FROM created:c0").await, ["T"]);
}

/// How many records the table `label` holds.
async fn count_label(store: &ParticipantStore, label: &str) -> usize {
    count(&store.inner, &format!("SELECT VALUE id FROM {label}")).await
}

/// A participant groups its slice under a Transaction node of its own, so events
/// from different transactions are told apart in the graph. The node holds only
/// what this participant witnessed.
#[tokio::test]
async fn each_applied_transaction_gets_its_own_node() {
    let (_c, store) = start().await;
    let alice = [PartyId("alice".into())];
    apply_sequenced(&store, &dom(), 0, &create_tx("c0", "alice"), &alice).await.unwrap();
    apply_sequenced(&store, &dom(), 1, &archive_tx("c0", "alice"), &alice).await.unwrap();

    assert_eq!(count_label(&store, "transaction").await, 2);
    // One ACTION edge per transaction: each has a single witnessed root.
    assert_eq!(count_rel(&store, "action").await, 2);
    // The submitter is recorded, because root authorization is judged against it.
    assert_eq!(count_rel(&store, "requested").await, 2);

    let rows = strings(&store.inner,
        "SELECT VALUE <string> in.offset + ' ' + <string> index + ' ' + record::tb(out) FROM action ORDER BY in.offset"
    ).await;
    assert_eq!(rows, ["0 0 created", "1 0 exercised"]);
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
            actors: NonEmpty::one(PartyId("alice".into())),
            choice_observers: vec![],
            argument: fm!{},
            consuming: false,
            consequences: vec![Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
                contract_id: ContractId("c9".into()),
                code_ref: CodeRef::new("m", "T"),
                signatories: NonEmpty::one(PartyId("bob".into())),
                observers: vec![],
                arguments: fm!{},
            })],
            interface: None,
        })],
    };
    assert!(matches!(apply_sequenced(&store, &dom(), 0, &tx, &bob).await.unwrap(), ApplyOutcome::Applied));

    // Bob stored the create and not the exercise above it.
    assert_eq!(count_label(&store, "created").await, 1);
    assert_eq!(count_label(&store, "exercised").await, 0);
    assert_eq!(count_rel(&store, "consequence").await, 0);

    let rows = strings(&store.inner,
        "SELECT VALUE <string> index + ' ' + out.contract_id FROM action WHERE record::tb(out) = 'created'"
    ).await;
    assert_eq!(rows, ["1 c9"], "the create sat at preorder index 1");
}

fn create_with_payload(cid: &str, sig: &str, args: altcanton_model::FieldMap) -> Transaction {
    Transaction {
        seed: Seed::ZERO,
        submitters: vec![PartyId(sig.into())],
        roots: vec![Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
            contract_id: ContractId(cid.into()),
            code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(PartyId(sig.into())),
            observers: vec![],
            arguments: args,
        })],
    }
}

/// A payload field named like a structural property is the sender's mistake, so
/// it rejects the transaction. Left to the write path it would surface as a
/// store error, and a store error stops the node — one peer could then halt
/// every participant with a single badly named field.
#[tokio::test]
async fn payload_field_colliding_with_a_structural_property_is_rejected() {
    let (_c, store) = start().await;
    let alice = [PartyId("alice".into())];
    // The literal list, not `RESERVED_CREATED` itself. Reading the constant would
    // make the test agree with any list, including a wrong one.
    for key in ["offset", "domain", "contract_id", "template_module", "template_name",
                "tmp_offset", "tmp_idx", "tmp_tx", "_lock"] {
        let tx = create_with_payload("cx", "alice", fm!{key => 1i64});
        let outcome = apply_sequenced(&store, &dom(), 0, &tx, &alice).await;
        assert!(
            matches!(outcome, Ok(ApplyOutcome::Rejected(_))),
            "payload key `{key}` should reject, not error"
        );
        // The store advanced past it and stored nothing.
        assert_eq!(count_label(&store, "created").await, 0);
        query(&store.inner, "UPSERT counter:['applied_seq', 'default'] SET value = 0").await;
    }
}

/// A choice argument is stored as its own `choice_argument` object, so an `offset` inside it
/// cannot collide with anything. The check still tests the **raw** name, because
/// `altcanton-execution` does. Testing the prefixed key here would leave the two
/// paths disagreeing about the same action: rejected when a guest builds it, accepted
/// when a peer sends it.
#[tokio::test]
async fn an_exercise_argument_named_after_a_structural_property_is_rejected() {
    let (_c, store) = start().await;
    let alice = [PartyId("alice".into())];
    apply_sequenced(&store, &dom(), 0, &create_tx("c0", "alice"), &alice).await.unwrap();

    let tx = Transaction {
        seed: Seed::ZERO,
        submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Exercise(Exercise {
            target: ContractId("c0".into()),
            choice: "Touch".into(),
            actors: NonEmpty::one(PartyId("alice".into())),
            choice_observers: vec![],
            argument: fm!{"offset" => 1i64},
            consuming: false,
            consequences: vec![],
            interface: None,
        })],
    };
    let outcome = apply_sequenced(&store, &dom(), 1, &tx, &alice).await;
    assert!(matches!(outcome, Ok(ApplyOutcome::Rejected(_))),
            "a reserved choice-argument name should reject, not error: {outcome:?}");
}

/// `choice_name` was on this module's reserved list and is not on the shared one.
/// It belongs to an `Exercised` node, and no writer sets or removes it on a
/// `Created` node, so a payload may use the name. This is the widening the
/// converged list brought, and it needs its own evidence.
#[tokio::test]
async fn a_payload_field_named_choice_name_applies_and_reads_back() {
    let (_c, store) = start().await;
    let alice = [PartyId("alice".into())];
    let tx = create_with_payload("c0", "alice", fm!{"choice_name" => "Transfer", "v" => 1i64});
    assert!(matches!(apply_sequenced(&store, &dom(), 0, &tx, &alice).await, Ok(ApplyOutcome::Applied)));

    let row = store.inner.resolve_contract(&ContractId("c0".into())).await.unwrap().unwrap();
    assert_eq!(row.arguments, fm!{"choice_name" => "Transfer", "v" => 1i64});
}

/// The stored payload fields carry canton-event-graph-syncer's names, `create_arguments`
/// and `choice_argument`, so one SurrealDB Explorer query reads both sources. Nothing
/// else reads back the exercise payload this crate writes, so without this a writer that
/// drifted back to another name would pass every test.
#[tokio::test]
async fn payload_fields_are_stored_under_the_syncers_names() {
    let (_c, store) = start().await;
    let alice = [PartyId("alice".into())];
    let tx = create_with_payload("c0", "alice", fm!{"v" => 7i64});
    assert!(matches!(apply_sequenced(&store, &dom(), 0, &tx, &alice).await, Ok(ApplyOutcome::Applied)));
    let tx = Transaction {
        seed: Seed::ZERO,
        submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Exercise(Exercise {
            target: ContractId("c0".into()),
            choice: "Touch".into(),
            actors: NonEmpty::one(PartyId("alice".into())),
            choice_observers: vec![],
            argument: fm!{"note" => "hi"},
            consuming: false,
            consequences: vec![],
            interface: None,
        })],
    };
    assert!(matches!(apply_sequenced(&store, &dom(), 1, &tx, &alice).await, Ok(ApplyOutcome::Applied)));

    assert_eq!(strings(&store.inner, "SELECT VALUE <string> create_arguments.v FROM created").await,
               vec!["7".to_string()]);
    assert_eq!(strings(&store.inner, "SELECT VALUE choice_argument.note FROM exercised").await,
               vec!["hi".to_string()]);
}

/// A peer can put any i64 in a timestamp leaf, and chrono cannot represent every one.
/// Left to the write path that is a store error, and a store error stops the node — so one
/// peer could halt every participant with a single far-future timestamp. It rejects the
/// transaction instead, exactly as a reserved field name does.
#[tokio::test]
async fn an_unrepresentable_timestamp_is_rejected_rather_than_stopping_the_node() {
    let (_c, store) = start().await;
    let alice = [PartyId("alice".into())];
    for t in [i64::MAX, i64::MIN] {
        let tx = create_with_payload("cx", "alice",
            fm!{"at" => altcanton_model::value::Value::Timestamp(t)});
        let outcome = apply_sequenced(&store, &dom(), 0, &tx, &alice).await;
        assert!(
            matches!(outcome, Ok(ApplyOutcome::Rejected(_))),
            "timestamp {t} should reject, not error: got {outcome:?}"
        );
        assert_eq!(count_label(&store, "created").await, 0);
        query(&store.inner, "UPSERT counter:['applied_seq', 'default'] SET value = 0").await;
    }
}

/// The same timestamp as an item of a list. the projection converts a list's items, so
/// before this was checked a peer could halt the node by wrapping the value in a list.
#[tokio::test]
async fn an_unrepresentable_timestamp_inside_a_list_is_rejected_rather_than_stopping_the_node() {
    let (_c, store) = start().await;
    let alice = [PartyId("alice".into())];
    use altcanton_model::value::Value;
    for t in [i64::MAX, i64::MIN] {
        let tx = create_with_payload("cx", "alice",
            fm!{"at" => Value::List(vec![Value::Timestamp(0), Value::Timestamp(t)])});
        let outcome = apply_sequenced(&store, &dom(), 0, &tx, &alice).await;
        assert!(
            matches!(outcome, Ok(ApplyOutcome::Rejected(_))),
            "timestamp {t} in a list should reject, not error: got {outcome:?}"
        );
        assert_eq!(count_label(&store, "created").await, 0);
        query(&store.inner, "UPSERT counter:['applied_seq', 'default'] SET value = 0").await;
    }
}

/// The control for the test above: a timestamp chrono *can* represent applies and stores.
/// Without it, a check that rejected every timestamp would read the same.
#[tokio::test]
async fn a_representable_timestamp_still_applies() {
    let (_c, store) = start().await;
    let alice = [PartyId("alice".into())];
    let tx = create_with_payload("cx", "alice",
        fm!{"at" => altcanton_model::value::Value::Timestamp(1_700_000_000_000_000)});
    let outcome = apply_sequenced(&store, &dom(), 0, &tx, &alice).await;
    assert!(matches!(outcome, Ok(ApplyOutcome::Applied)), "got {outcome:?}");
    assert_eq!(count_label(&store, "created").await, 1);
}

/// A peer's canonical bytes can carry any kind at any depth, and each applies: the store
/// keeps the bytes and a projection. Before stage N3 every kind but the flat ones rejected
/// here, because the store could not write one, and a store error stops the node.
#[tokio::test]
async fn every_kind_from_a_peer_applies_and_reads_back() {
    let (_c, store) = start().await;
    let alice = [PartyId("alice".into())];
    use altcanton_model::value::{Numeric, Value};
    let kinds = [
        Value::Unit, Value::Numeric(Numeric::new(1, 0).unwrap()), Value::Date(0),
        Value::Party("alice".into()), Value::ContractId("c0".into()), Value::Optional(None),
        Value::TextMap(Default::default()), Value::GenMap(vec![]), Value::Record(Default::default()),
        Value::Variant("A".into(), Box::new(Value::Unit)), Value::Enum("A".into()),
        Value::List(vec![Value::List(vec![Value::Int64(1)])]),
    ];
    for (seq, v) in kinds.into_iter().enumerate() {
        let cid = format!("cx{seq}");
        let args = fm!{"v" => v.clone()};
        let tx = create_with_payload(&cid, "alice", args.clone());
        let outcome = apply_sequenced(&store, &dom(), seq as u64, &tx, &alice).await;
        assert!(matches!(outcome, Ok(ApplyOutcome::Applied)), "{v:?}: got {outcome:?}");
        let row = store.inner.resolve_contract(&ContractId(cid)).await.unwrap().unwrap();
        assert_eq!(row.arguments, args, "{v:?}");
    }
}

/// An exercise's argument keeps its canonical bytes too, beside the projection.
#[tokio::test]
async fn a_choice_argument_keeps_its_canonical_bytes() {
    let (_c, store) = start().await;
    let alice = [PartyId("alice".into())];
    use altcanton_model::value::Value;
    let arg = fm!{"to" => Value::Party("bob".into()), "note" => Value::Optional(None)};
    apply_sequenced(&store, &dom(), 0, &create_tx("c0", "alice"), &alice).await.unwrap();
    let tx = Transaction {
        seed: Seed::ZERO,
        submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Exercise(Exercise {
            target: ContractId("c0".into()),
            choice: "Touch".into(),
            actors: NonEmpty::one(PartyId("alice".into())),
            choice_observers: vec![],
            argument: arg.clone(),
            consuming: false,
            consequences: vec![],
            interface: None,
        })],
    };
    assert!(matches!(apply_sequenced(&store, &dom(), 1, &tx, &alice).await, Ok(ApplyOutcome::Applied)));
    let mut r = store.inner.db.query("SELECT VALUE choice_argument_canon FROM exercised").await.unwrap();
    let canon: Vec<surrealdb::types::Value> = r.take(0).unwrap();
    let [surrealdb::types::Value::Bytes(b)] = canon.as_slice() else { panic!("{canon:?}") };
    assert_eq!(altcanton_model::FieldMap::decode(b), Ok(arg));
}

/// The codec rejects an empty field name on the way in, so a peer's transaction cannot
/// carry one. `check_payloads` keeps the rule anyway, for a transaction built locally, and
/// this is the test that says that second copy actually fires rather than being decoration.
#[tokio::test]
async fn an_empty_field_name_is_rejected_by_the_view_too() {
    let (_c, store) = start().await;
    let alice = [PartyId("alice".into())];
    let tx = create_with_payload("cx", "alice", fm!{"" => 1i64});
    match apply_sequenced(&store, &dom(), 0, &tx, &alice).await {
        Ok(ApplyOutcome::Rejected(r)) => assert_eq!(r.code, ReasonCode::Payload),
        other => panic!("expected a rejection, got {other:?}"),
    }
    assert_eq!(count_label(&store, "created").await, 0);
}

/// The control for the test above: a flat list is a perfectly good payload value, so a
/// check that rejected every list would read the same as one that rejects only nesting.
#[tokio::test]
async fn a_flat_list_still_applies() {
    let (_c, store) = start().await;
    let alice = [PartyId("alice".into())];
    use altcanton_model::value::Value;
    let flat = Value::List(vec![Value::Text("x".into()), Value::Text("y".into())]);
    let tx = create_with_payload("cx", "alice", fm!{"xs" => flat});
    let outcome = apply_sequenced(&store, &dom(), 0, &tx, &alice).await;
    assert!(matches!(outcome, Ok(ApplyOutcome::Applied)), "got {outcome:?}");
    assert_eq!(count_label(&store, "created").await, 1);
}

/// Contract ids arrive from the wire as arbitrary strings and nothing re-derives
/// them, so a peer can reuse one. That must reject: writing it would violate the
/// uniqueness constraint, and the resulting store error would stop the node.
#[tokio::test]
async fn a_contract_id_this_store_already_holds_is_rejected() {
    let (_c, store) = start().await;
    let alice = [PartyId("alice".into())];
    assert!(matches!(
        apply_sequenced(&store, &dom(), 0, &create_tx("c0", "alice"), &alice).await.unwrap(),
        ApplyOutcome::Applied
    ));
    match apply_sequenced(&store, &dom(), 1, &create_tx("c0", "alice"), &alice).await.unwrap() {
        ApplyOutcome::Rejected(r) => assert_eq!(r.code, ReasonCode::DuplicateContract),
        other => panic!("expected a rejection, got {other:?}"),
    }
    assert_eq!(count_label(&store, "created").await, 1);
}

/// Delivery is live-only with no catch-up, so a hole in the sequence is
/// unrecoverable. Advancing the watermark over it would claim progress the
/// participant never made and skip everything before the hole for good.
#[tokio::test]
async fn a_gap_in_the_sequence_is_an_error_not_silent_progress() {
    let (_c, store) = start().await;
    let alice = [PartyId("alice".into())];
    apply_sequenced(&store, &dom(), 0, &create_tx("c0", "alice"), &alice).await.unwrap();

    // Captured, because the apply loop reports every `StoreError` under one label,
    // `store error`. An operator who reads only that label goes to the database for a
    // delivery problem, so the gap has to name itself here.
    let buffer = Buffer::new();
    let err = {
        let _default = tracing::subscriber::set_default(buffer.subscriber());
        apply_sequenced(&store, &dom(), 5, &create_tx("c5", "alice"), &alice).await.unwrap_err()
    };
    assert!(format!("{err:?}").contains("sequence gap"), "got: {err:?}");
    assert_eq!(store.applied_seq(&dom()).await.unwrap(), 0, "the watermark must not move");

    let gap = buffer.with_message("sequence gap: this store applied nothing for these sequences and cannot recover them");
    assert_eq!(gap.len(), 1, "the one fatal path that does not name itself is unreadable");
    assert_eq!(gap[0]["level"], "ERROR");
    assert_eq!(gap[0]["fields"]["missing_from"], 1);
    assert_eq!(gap[0]["fields"]["missing_to"], 4);

    // `apply_sequenced` takes no node, so this event names one only through the
    // apply loop's span. That span is `error_span!` precisely so it survives here:
    // the demo runs two participants in one process, and a reader asking for errors
    // alone still has to learn which of them lost the messages. A WARN-level span
    // would be filtered out by this subscriber and the event would arrive anonymous.
    let strict = Buffer::new();
    {
        use tracing::Instrument as _;
        let _default = tracing::subscriber::set_default(strict.subscriber_at(tracing::Level::ERROR));
        // `.instrument`, not `span.enter()`. This runtime is current-thread, so a
        // guard held across the await below would still be entered while the runtime
        // polls other tasks on this thread, and their events would be attributed to
        // alice. `submission.rs` documents the same rule.
        apply_sequenced(&store, &dom(), 9, &create_tx("c9", "alice"), &alice)
            .instrument(tracing::error_span!("participant", node = "alice-node"))
            .await
            .unwrap_err();
    }
    let gap = strict.with_message("sequence gap: this store applied nothing for these sequences and cannot recover them");
    assert_eq!(gap.len(), 1, "an error-only reader still sees the gap");
    assert_eq!(
        gap[0]["span"]["node"], "alice-node",
        "and still learns whose it was, which is the invariant CLAUDE.md states"
    );

    // The case an error-only reader does not cover: a filter that names a target
    // disables every other target, so the apply loop's span is not recorded at all.
    // `RUST_LOG=altcanton_view=debug` is how an operator watches the reject gates,
    // and the demo runs two participants in one process.
    let scoped = Buffer::new();
    {
        use tracing::Instrument as _;
        let _default =
            tracing::subscriber::set_default(scoped.subscriber_for("altcanton_view=debug"));
        apply_sequenced(&store, &dom(), 11, &create_tx("c11", "alice"), &alice)
            .instrument(tracing::error_span!("participant", node = "alice-node"))
            .await
            .unwrap_err();
    }
    let gap = scoped.with_message("sequence gap: this store applied nothing for these sequences and cannot recover them");
    assert_eq!(gap.len(), 1);
    assert!(
        gap[0]["span"].is_null(),
        "the premise: a target-named filter drops the span, so a span-only identity is gone"
    );
    assert_eq!(
        gap[0]["fields"]["node"], "alice-node",
        "the event carries its own node, which is why it is still readable"
    );
}

/// `record_skipped` moves the watermark for a payload the apply loop could not
/// decode. It must not move it over sequences this store never saw.
///
/// The scenario: a participant restarts against its own persisted store while the
/// network has run on. If the first message it receives after resubscribing
/// happens not to decode, an unconditional write would jump the watermark past
/// everything in between and the node would carry on serving a store that had
/// silently lost it. The gap guard exists to stop that, and `record_skipped` once
/// went round it.
#[tokio::test]
async fn recording_a_skip_cannot_jump_the_watermark_over_a_gap() {
    let (_c, store) = start().await;
    let alice = [PartyId("alice".into())];
    apply_sequenced(&store, &dom(), 0, &create_tx("c0", "alice"), &alice).await.unwrap();
    assert_eq!(store.applied_seq(&dom()).await.unwrap(), 0);

    let err = record_skipped(&store, &dom(), 7, None, None).await.unwrap_err();
    assert!(format!("{err:?}").contains("sequence gap"), "got: {err:?}");
    assert_eq!(store.applied_seq(&dom()).await.unwrap(), 0, "the watermark must not move");

    // The next one in order still works, which is what the apply loop needs.
    record_skipped(&store, &dom(), 1, None, None).await.unwrap();
    assert_eq!(store.applied_seq(&dom()).await.unwrap(), 1);

    // And replaying one already accounted for is a no-op rather than a rewind.
    record_skipped(&store, &dom(), 0, None, None).await.unwrap();
    assert_eq!(store.applied_seq(&dom()).await.unwrap(), 1, "the watermark must not go backwards");
}

/// A participant that subscribes to a running network starts part-way through.
/// That is a known limitation, not a gap it could have avoided.
#[tokio::test]
async fn a_fresh_store_may_start_part_way_through_the_stream() {
    let (_c, store) = start().await;
    let alice = [PartyId("alice".into())];
    assert!(matches!(
        apply_sequenced(&store, &dom(), 7, &create_tx("c7", "alice"), &alice).await.unwrap(),
        ApplyOutcome::Applied
    ));
    assert_eq!(store.applied_seq(&dom()).await.unwrap(), 7);
}

/// Four gates can reject a transaction and the apply loop reports only that one
/// did. Without the `gate` field, finding out which one means reading the reason
/// string, and a reason string is prose that changes. 3d aggregates these
/// verdicts across participants, so which gate fired is the question.
///
/// `set_default` rather than `set_global_default`: it is thread-local, so this
/// test does not disturb the others in this file, which run in parallel.
#[tokio::test]
async fn a_rejection_names_the_gate_that_fired() {
    let (_c, store) = start().await;
    let alice = [PartyId("alice".into())];
    // Signed by alice, submitted by bob, witnessed by alice as a signatory. This
    // is `root_unauthorized_is_rejected`'s transaction, driven for its event.
    let mut tx = create_tx("c0", "alice");
    tx.submitters = vec![PartyId("bob".into())];

    let buffer = Buffer::new();
    let outcome = {
        let _default = tracing::subscriber::set_default(buffer.subscriber());
        apply_sequenced(&store, &dom(), 0, &tx, &alice).await.unwrap()
    };
    assert!(matches!(outcome, ApplyOutcome::Rejected(_)));

    let rejecting = buffer.with_message("rejecting");
    assert_eq!(rejecting.len(), 1, "one gate fires, and it says so once");
    assert_eq!(rejecting[0]["fields"]["gate"], "root_authorization");
    assert_eq!(rejecting[0]["fields"]["seq"], 0);
    assert_eq!(rejecting[0]["fields"]["node"], "alice-node");

    // The other three gates. Each literal is what 3d aggregates on, so a mistyped
    // one loses a gate from the aggregation with nothing to catch it.
    let gate_of = |b: &Buffer| -> String {
        let rows = b.with_message("rejecting");
        assert_eq!(rows.len(), 1, "one gate fires per transaction");
        rows[0]["fields"]["gate"].as_str().unwrap().to_string()
    };

    // consistency: archive a contract this store has already seen archived.
    apply_sequenced(&store, &dom(), 1, &create_tx("c1", "alice"), &alice).await.unwrap();
    apply_sequenced(&store, &dom(), 2, &archive_tx("c1", "alice"), &alice).await.unwrap();
    let consistency = Buffer::new();
    {
        let _d = tracing::subscriber::set_default(consistency.subscriber());
        apply_sequenced(&store, &dom(), 3, &archive_tx("c1", "alice"), &alice).await.unwrap();
    }
    assert_eq!(gate_of(&consistency), "consistency");

    // payload: a field named after a structural property.
    let payload = Buffer::new();
    {
        let _d = tracing::subscriber::set_default(payload.subscriber());
        let mut tx = create_tx("c4", "alice");
        if let Action::Create(c) = &mut tx.roots[0] {
            c.arguments = fm! {"contract_id" => "stolen"};
        }
        apply_sequenced(&store, &dom(), 4, &tx, &alice).await.unwrap();
    }
    assert_eq!(gate_of(&payload), "payload");

    // duplicate_contract: an id this store already holds.
    let duplicate = Buffer::new();
    {
        let _d = tracing::subscriber::set_default(duplicate.subscriber());
        apply_sequenced(&store, &dom(), 5, &create_tx("c1", "alice"), &alice).await.unwrap();
    }
    assert_eq!(gate_of(&duplicate), "duplicate_contract");
}

/// §19 point 10. The participant's node carries the root hash and the request
/// signature, and it carries no seed: a ViewEnvelope holds one node seed per core action and no
/// transaction seed, so this path could only ever write a lie there.
#[tokio::test]
async fn apply_views_writes_the_root_hash_the_request_signature_and_no_seed() {
    let (_c, store) = start().await;
    let root = Hash([7u8; 32]);
    // Two party signatures with distinct values, because a repeated field is not self-defending.
    let sig = |b: u8| altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([b; 32]), [b; 64]);
    let evidence = altcanton_view::Evidence { request_signature: sig(7),
        party_signatures: vec![(p("carol"), sig(8)), (p("dave"), sig(9))] };
    let out = apply_views(&store, &dom(), 0, root, evidence, &[p("alice")], vec![a_create_action("c0")], 0, None, None)
        .await
        .unwrap();
    assert_eq!(out, ApplyOutcome::Applied);

    let row = query(&store.inner, "SELECT * FROM ONLY transaction:['default', 0]").await;
    let row = altcanton_store::script::Row::of(&row).unwrap();
    assert_eq!(row.bytes("root_hash").unwrap(), root.0.to_vec());
    // Piece 5-2, K14: the submitting participant's signature, as evidence, in its
    // canonical, scheme-tagged form (#285 A1).
    assert_eq!(row.bytes("request_signature").unwrap(), sig(7).canonical());
    // Piece 5-3, K4 and K14: each external submitter's own signature, in step with its signer.
    assert_eq!(row.strs("party_signers").unwrap(), vec!["carol".to_string(), "dave".to_string()]);
    let stored = row.bytes("party_signatures").unwrap();
    assert_eq!(stored, [sig(8).canonical(), sig(9).canonical()].concat());
    assert_eq!(altcanton_model::Signature::read_all(&stored), Ok(vec![sig(8), sig(9)]));
    assert!(row.get("seed").is_none(), "the participant's record carries no seed");
}

/// §11: a transaction this participant applied in part is neither applied
/// whole nor skipped, and the outcome names that case.
#[tokio::test]
async fn a_partly_applied_transaction_reports_how_many_views_went() {
    let (_c, store) = start().await;
    let out = apply_views(&store, &dom(), 0, Hash([1u8; 32]), altcanton_view::Evidence::request(altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([7; 32]), [7; 64])), &[p("alice")],
        vec![a_create_action("kept")], 2, None, None).await.unwrap();
    assert_eq!(out, ApplyOutcome::PartiallyApplied { discarded: 2 });

    assert_eq!(count_label(&store, "created").await, 1, "only the subtree that passed is written");
}

/// A participant whose every view failed writes nothing and still moves its
/// watermark. Left behind, the next sequence reads as a hole and the node
/// stops for a delivery that was never missed.
#[tokio::test]
async fn every_view_discarded_writes_nothing_and_still_advances_the_watermark() {
    let (_c, store) = start().await;
    let out = apply_views(&store, &dom(), 0, Hash([2u8; 32]), altcanton_view::Evidence::request(altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([7; 32]), [7; 64])), &[p("alice")], vec![], 3, None, None).await.unwrap();
    assert_eq!(out, ApplyOutcome::PartiallyApplied { discarded: 3 });
    assert_eq!(count_label(&store, "created").await, 0);
    assert_eq!(count_label(&store, "transaction").await, 0);
    assert_eq!(store.applied_seq(&dom()).await.unwrap(), 0);
}

/// `apply_sequenced` keeps today's node shape. The pilot kept that entry point
/// as a test-only one, and this is the assertion that says the two shapes are
/// deliberate rather than accidental.
#[tokio::test]
async fn apply_sequenced_still_writes_a_seed_and_no_root_hash() {
    let (_c, store) = start().await;
    apply_sequenced(&store, &dom(), 0, &create_tx("c0", "alice"), &[p("alice")]).await.unwrap();
    let row = query(&store.inner, "SELECT * FROM ONLY transaction:['default', 0]").await;
    let row = altcanton_store::script::Row::of(&row).unwrap();
    assert!(row.bytes("seed").is_ok());
    assert!(row.get("root_hash").is_none());
}

/// The Solana ordering design's reader resumes from the signature stored beside
/// the watermark. Each path through `apply_views` that moves the watermark gets a
/// test of its own below, because each writes it at a different line.
async fn cursor(store: &ParticipantStore) -> Option<String> {
    store.last_signature(&dom()).await.unwrap()
}

#[tokio::test]
async fn an_applied_view_writes_its_cursor_beside_the_watermark() {
    let (_c, store) = start().await;
    assert_eq!(cursor(&store).await, None, "a fresh store holds no cursor");
    let out = apply_views(&store, &dom(), 0, Hash([3u8; 32]), altcanton_view::Evidence::request(altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([7; 32]), [7; 64])), &[p("alice")], vec![a_create_action("c0")], 0,
        Some("sig-0"), None).await.unwrap();
    assert_eq!(out, ApplyOutcome::Applied);
    assert_eq!(store.applied_seq(&dom()).await.unwrap(), 0);
    assert_eq!(cursor(&store).await.as_deref(), Some("sig-0"));
    // The same write with no cursor removes the one before it, which ordered another sequence.
    apply_views(&store, &dom(), 1, Hash([8u8; 32]), altcanton_view::Evidence::request(altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([7; 32]), [7; 64])), &[p("alice")], vec![a_create_action("c1")], 0, None, None).await.unwrap();
    assert_eq!(store.applied_seq(&dom()).await.unwrap(), 1);
    assert_eq!(cursor(&store).await, None);
}

#[tokio::test]
async fn a_view_with_nothing_left_to_apply_writes_its_cursor() {
    let (_c, store) = start().await;
    apply_views(&store, &dom(), 0, Hash([4u8; 32]), altcanton_view::Evidence::request(altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([7; 32]), [7; 64])), &[p("alice")], vec![], 2, Some("sig-0"), None).await.unwrap();
    assert_eq!(cursor(&store).await.as_deref(), Some("sig-0"));
}

#[tokio::test]
async fn a_view_rejected_for_its_payload_writes_its_cursor() {
    let (_c, store) = start().await;
    let mut action = a_create_action("c0");
    if let Action::Create(c) = &mut action {
        c.arguments = fm! {"contract_id" => "stolen"};
    }
    let out = apply_views(&store, &dom(), 0, Hash([5u8; 32]), altcanton_view::Evidence::request(altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([7; 32]), [7; 64])), &[p("alice")], vec![action], 0, Some("sig-0"), None)
        .await.unwrap();
    assert!(matches!(out, ApplyOutcome::Rejected(ref r) if r.code == ReasonCode::Payload), "got {out:?}");
    assert_eq!(cursor(&store).await.as_deref(), Some("sig-0"));
}

/// The second sequence carries its own signature, so a write that kept the first
/// one's would read `sig-0` here.
#[tokio::test]
async fn a_view_rejected_as_a_duplicate_writes_its_cursor() {
    let (_c, store) = start().await;
    apply_views(&store, &dom(), 0, Hash([6u8; 32]), altcanton_view::Evidence::request(altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([7; 32]), [7; 64])), &[p("alice")], vec![a_create_action("c0")], 0, Some("sig-0"), None)
        .await.unwrap();
    let out = apply_views(&store, &dom(), 1, Hash([7u8; 32]), altcanton_view::Evidence::request(altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([7; 32]), [7; 64])), &[p("alice")], vec![a_create_action("c0")], 0,
        Some("sig-1"), None).await.unwrap();
    assert!(matches!(out, ApplyOutcome::Rejected(ref r) if r.code == ReasonCode::DuplicateContract),
        "got {out:?}");
    assert_eq!(cursor(&store).await.as_deref(), Some("sig-1"));
}

/// A skip moves the cursor with the watermark. A sequence already passed moves
/// neither, and a skip with no cursor removes the one before it, because that
/// signature ordered another sequence.
#[tokio::test]
async fn a_skip_writes_its_cursor_and_a_passed_sequence_writes_none() {
    let (_c, store) = start().await;
    record_skipped(&store, &dom(), 0, Some("sig-0"), None).await.unwrap();
    assert_eq!(cursor(&store).await.as_deref(), Some("sig-0"));
    record_skipped(&store, &dom(), 0, Some("sig-late"), None).await.unwrap();
    assert_eq!(cursor(&store).await.as_deref(), Some("sig-0"), "a passed sequence writes nothing");
    record_skipped(&store, &dom(), 1, None, None).await.unwrap();
    assert_eq!(store.applied_seq(&dom()).await.unwrap(), 1);
    assert_eq!(cursor(&store).await, None);
}

// ---- Piece 2a: one store, several ordering authorities ----------------------

fn named(d: &str) -> altcanton_model::DomainId { altcanton_model::DomainId::new(d).unwrap() }

/// Every ordering authority numbers its sequences from 0, so a participant
/// reading two meets the same integer on both at once. Before piece 2a the
/// store's `tx_offset_unique` constraint refused the second `Transaction` node
/// inside the apply transaction, a store error that stops the node. A
/// `transaction` record's id is `[domain, offset]` now, so the two cannot meet.
#[tokio::test]
async fn sequence_zero_applies_on_two_domains() {
    let (_c, store) = start().await;
    let (a, b) = (named("domain-a"), named("domain-b"));
    let on_a = apply_views(&store, &a, 0, Hash([1u8; 32]), altcanton_view::Evidence::request(altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([7; 32]), [7; 64])), &[p("alice")], vec![a_create_action("ca")], 0, None, None)
        .await.unwrap();
    let on_b = apply_views(&store, &b, 0, Hash([2u8; 32]), altcanton_view::Evidence::request(altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([7; 32]), [7; 64])), &[p("alice")], vec![a_create_action("cb")], 0, None, None)
        .await.unwrap();
    assert_eq!((on_a, on_b), (ApplyOutcome::Applied, ApplyOutcome::Applied));
    let domains = strings(&store.inner,
        "SELECT VALUE domain FROM transaction WHERE offset = 0 ORDER BY domain").await;
    assert_eq!(domains, vec!["domain-a", "domain-b"]);
}

/// A gap is a fault of one authority's delivery, and the other authority's
/// watermark does not move with it. Before piece 2a both shared one counter,
/// so B's sequence 0 would have read as already applied once A had applied it.
#[tokio::test]
async fn a_gap_on_one_domain_leaves_the_other_applying() {
    let (_c, store) = start().await;
    let (a, b) = (named("domain-a"), named("domain-b"));
    record_skipped(&store, &a, 0, None, None).await.unwrap();
    record_skipped(&store, &a, 1, None, None).await.unwrap();
    record_skipped(&store, &b, 0, None, None).await.unwrap();
    let gap = record_skipped(&store, &a, 3, None, None).await.unwrap_err();
    assert!(format!("{gap:?}").contains("domain-a"), "the gap names its domain: {gap:?}");
    record_skipped(&store, &b, 1, None, None).await.unwrap();
    assert_eq!(store.applied_seq(&a).await.unwrap(), 1);
    assert_eq!(store.applied_seq(&b).await.unwrap(), 1);
}

/// Two different cursors, so a read that ignored the domain would return the
/// other domain's rather than an equal one.
#[tokio::test]
async fn each_domain_keeps_its_own_cursor() {
    let (_c, store) = start().await;
    let (a, b) = (named("domain-a"), named("domain-b"));
    record_skipped(&store, &a, 0, Some("sig-a0"), None).await.unwrap();
    record_skipped(&store, &b, 0, Some("sig-b0"), None).await.unwrap();
    record_skipped(&store, &b, 1, Some("sig-b1"), None).await.unwrap();
    assert_eq!(store.last_signature(&a).await.unwrap().as_deref(), Some("sig-a0"));
    assert_eq!(store.last_signature(&b).await.unwrap().as_deref(), Some("sig-b1"));
    assert_eq!(store.applied_seq(&named("domain-c")).await.unwrap(), -1, "an unread domain applied nothing");
}

/// The domain check reads where a contract was created, and this is where it
/// is written and read back. **Not `default` and not `local`**, so a read that
/// dropped the property and a write that fell back to either name cannot agree.
#[tokio::test]
async fn a_create_records_the_domain_that_ordered_it() {
    use altcanton_validation::LedgerStore;
    let (_c, store) = start().await;
    apply_views(&store, &named("domain-b"), 0, Hash([9u8; 32]), altcanton_view::Evidence::request(altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([7; 32]), [7; 64])), &[p("alice")], vec![a_create_action("c0")], 0,
        None, None).await.unwrap();
    let info = store.snapshot_for(&[ContractId("c0".into())]).await.unwrap()
        .contract_info(&ContractId("c0".into())).unwrap();
    assert_eq!(info.domain, Some(named("domain-b")));
    let absent = store.snapshot_for(&[ContractId("nope".into())]).await.unwrap()
        .contract_info(&ContractId("nope".into())).unwrap();
    assert_eq!(absent.domain, None, "an unknown contract has no domain");
}

fn ev() -> altcanton_view::Evidence {
    altcanton_view::Evidence::request(altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([7; 32]), [7; 64]))
}

fn exercise(cid: &str, choice: &str, consuming: bool) -> Action {
    Action::Exercise(Exercise { target: ContractId(cid.into()), choice: choice.into(),
        actors: NonEmpty::one(p("alice")), choice_observers: vec![p("bob")], argument: fm!{},
        consuming, consequences: vec![], interface: None })
}

/// Issue #292: the bulk write keeps the store's own guard on `consumes`. `apply_views`
/// runs no consistency check, so only the store stands between a second archival and a
/// contract archived twice: across two transactions and inside one, the write fails, and
/// fails whole, leaving the watermark and every table as they were.
#[tokio::test]
async fn a_second_archival_still_fails_at_the_store() {
    let (_c, store) = start().await;
    let alice = [p("alice")];
    apply_views(&store, &dom(), 0, Hash([1; 32]), ev(), &alice, vec![a_create_action("c0"), a_create_action("c1")],
        0, None, None).await.unwrap();
    apply_views(&store, &dom(), 1, Hash([2; 32]), ev(), &alice, vec![exercise("c0", "Archive", true)],
        0, None, None).await.unwrap();
    assert_eq!(count_rel(&store, "consumes").await, 1);

    // Across transactions.
    let again = apply_views(&store, &dom(), 2, Hash([3; 32]), ev(), &alice,
        vec![exercise("c0", "Archive", true)], 0, None, None).await;
    assert!(again.is_err(), "a second archival across transactions landed: {again:?}");
    // Inside one transaction, of a contract held and active.
    let twice = apply_views(&store, &dom(), 2, Hash([4; 32]), ev(), &alice,
        vec![exercise("c1", "Archive", true), exercise("c1", "Spend", true)], 0, None, None).await;
    assert!(twice.is_err(), "a double archival in one transaction landed: {twice:?}");

    assert_eq!(count_rel(&store, "consumes").await, 1);
    assert_eq!(count(&store.inner, "SELECT VALUE id FROM exercised").await, 1);
    assert_eq!(count(&store.inner, "SELECT VALUE id FROM transaction").await, 2);
    assert_eq!(store.applied_seq(&dom()).await.unwrap(), 1);
}

/// Issue #292: every row the bulk write builds carries what the per-row write did. An
/// exercise and a fetch of a contract stored by an earlier transaction, with no template
/// known to the write, read the target's package and template from the store; each event
/// carries its participant offset; and every edge table is written.
#[tokio::test]
async fn the_bulk_write_stores_every_field_and_edge() {
    let (_c, store) = start().await;
    let alice = [p("alice")];
    let mut create = a_create_action("c0");
    if let Action::Create(c) = &mut create { c.observers = vec![p("carol")]; }
    apply_views(&store, &dom(), 0, Hash([1; 32]), ev(), &alice, vec![create], 0, None, None).await.unwrap();
    let mut ex = exercise("c0", "Bump", false);
    if let Action::Exercise(e) = &mut ex {
        e.consequences = vec![Action::Fetch(Fetch { target: ContractId("c0".into()), actors: NonEmpty::one(p("alice")), interface: None })];
    }
    apply_views(&store, &dom(), 1, Hash([2; 32]), ev(), &alice, vec![ex], 0, None, None).await.unwrap();

    let row = query(&store.inner, "SELECT * FROM ONLY exercised:['default', 1, 0]").await;
    let row = altcanton_store::script::Row::of(&row).unwrap();
    assert_eq!(row.str("template_module").unwrap(), "m");
    assert_eq!(row.str("template_name").unwrap(), "T");
    assert_eq!(row.str("package").unwrap(), altcanton_model::PackageId([7; 32]).to_hex());
    assert_eq!(row.str("contract_id").unwrap(), "c0");
    assert_eq!(row.i64("ledger_offset").unwrap(), 2);
    assert_eq!(row.i64("last_descendant_node_id").unwrap(), 1);
    assert!(!row.bool("consuming").unwrap());
    let created = query(&store.inner, "SELECT * FROM ONLY created:c0").await;
    let created = altcanton_store::script::Row::of(&created).unwrap();
    assert_eq!(created.i64("ledger_offset").unwrap(), 1);
    assert_eq!(created.i64("amount").ok(), None, "the payload stays in create_arguments");
    let fetched = query(&store.inner, "SELECT VALUE ledger_offset FROM ONLY fetched:['default', 1, 1]").await;
    assert_eq!(fetched, surrealdb::types::Value::Number(surrealdb::types::Number::Int(2)));

    for (rel, n) in [("signatory", 1), ("observer", 1), ("acted", 2), ("choice_observer", 1), ("target", 2),
        ("consumes", 0), ("action", 2), ("consequence", 1), ("requested", 2)] {
        assert_eq!(count_rel(&store, rel).await, n, "{rel}");
    }
    let edge = query(&store.inner, "SELECT VALUE index FROM ONLY consequence:[exercised:['default', 1, 0], fetched:['default', 1, 1]]").await;
    assert_eq!(edge, surrealdb::types::Value::Number(surrealdb::types::Number::Int(0)));
    assert_eq!(count(&store.inner, "SELECT VALUE id FROM party").await, 3);
}

/// #264 I6: the participant's own writer projects an action's interface as the store's does,
/// on the exercise and on the fetch, each with its own interface and build.
#[tokio::test]
async fn an_action_through_an_interface_projects_the_interface_and_its_build() {
    use altcanton_model::transaction::InterfaceRef;
    let (_c, store) = start().await;
    let alice = [PartyId("alice".into())];
    apply_sequenced(&store, &dom(), 0, &create_tx("c0", "alice"), &alice).await.unwrap();
    let iface = |name: &str, b: u8| Some(InterfaceRef { code_ref: CodeRef::new("asset", name),
        package: altcanton_model::PackageId([b; 32]) });
    let tx = Transaction {
        seed: Seed::ZERO,
        submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Exercise(Exercise {
            target: ContractId("c0".into()), choice: "Give".into(), actors: NonEmpty::one(p("alice")),
            choice_observers: vec![], argument: fm!{}, consuming: false,
            consequences: vec![Action::Fetch(Fetch { target: ContractId("c0".into()),
                actors: NonEmpty::one(p("alice")), interface: iface("Holding", 0xbb) })],
            interface: iface("Asset", 0xaa),
        }), Action::Exercise(Exercise {
            // A template choice of the same name: it projects no interface field at all.
            target: ContractId("c0".into()), choice: "Give".into(), actors: NonEmpty::one(p("alice")),
            choice_observers: vec![], argument: fm!{}, consuming: false, consequences: vec![],
            interface: None,
        })],
    };
    assert!(matches!(apply_sequenced(&store, &dom(), 1, &tx, &alice).await, Ok(ApplyOutcome::Applied)));
    let fields = "interface_module, interface_name, interface_package";
    for (table, name, pkg) in [("exercised", "Asset", "aa"), ("fetched", "Holding", "bb")] {
        let mut r = store.inner.db.query(format!(
            "SELECT {fields} FROM {table} WHERE interface_name != NONE")).await.unwrap();
        let got: Vec<surrealdb::types::Value> = r.take(0).unwrap();
        let got: Vec<serde_json::Value> = got.into_iter().map(|v| v.into_json_value()).collect();
        assert_eq!(got, vec![serde_json::json!({ "interface_module": "asset", "interface_name": name,
            "interface_package": pkg.repeat(32) })], "{table}");
    }
    let keys = strings(&store.inner,
        "RETURN array::flatten((SELECT VALUE object::keys($this) FROM exercised WHERE interface_name = NONE))").await;
    assert!(keys.contains(&"choice_name".to_string()), "{keys:?}");
    assert!(!keys.iter().any(|k| k.starts_with("interface_")), "{keys:?}");
}
