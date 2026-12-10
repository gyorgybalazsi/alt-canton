//! §19 point 19: the submitter reads each input contract from its own store.
//!
//! Starts a SurrealDB server, and this crate runs with `-- --test-threads=1`.

use altcanton_model::fm;
use altcanton_model::transaction::{Action, Create, Exercise, Transaction};
use altcanton_model::{CodeRef, ContractId, NonEmpty, PartyId, Seed};
use altcanton_participant::request::{contract_index, IndexError};
use altcanton_validation::decompose;
use altcanton_view::ParticipantStore;
use altcanton_store::testing::TestServer;

/// The domain a node runs when its configuration names none, which is every
/// node these tests start.
fn dom() -> altcanton_model::DomainId { altcanton_model::DomainId::default_domain() }

fn p(s: &str) -> PartyId { PartyId(s.into()) }

async fn start_store() -> (TestServer, ParticipantStore) {
    let server = TestServer::start().await;
    let store = ParticipantStore::connect("p1", &server.database("p1").await).await.unwrap();
    store.bootstrap().await.unwrap();
    (server, store)
}

/// One create, applied, so the store holds the contract the next transaction
/// exercises. `apply_views` is Task 6's; until then a create goes in through
/// `apply_sequenced`, which is the entry point the pilot kept for exactly this.
/// Neither is a value a dropped field reads back as: not 0, and not all zero bytes.
const SALT: altcanton_model::Salt = altcanton_model::Salt([3; 32]);
const CREATED_AT: i64 = 1_764_000_123_456_789;

async fn commit_a_create(store: &ParticipantStore, cid: &str) {
    let tx = Transaction {
        seed: Seed::ZERO,
        submitters: vec![p("alice")],
        roots: vec![Action::Create(Create { salt: SALT, created_at: CREATED_AT, package: altcanton_model::PackageId([7; 32]),
            contract_id: ContractId(cid.into()),
            code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(p("alice")),
            observers: vec![p("bob")],
            arguments: fm! {"amount" => 7i64},
        })],
    };
    altcanton_view::apply_sequenced(store, &dom(), 0, &tx, &[p("alice")]).await.unwrap();
}

fn an_exercise_on(target: &str) -> Transaction {
    Transaction {
        seed: Seed::ZERO,
        submitters: vec![p("alice")],
        roots: vec![Action::Exercise(Exercise {
            target: ContractId(target.into()),
            choice: "Archive".into(),
            actors: NonEmpty::one(p("alice")),
            choice_observers: vec![],
            argument: fm! {},
            consuming: true,
            consequences: vec![],
            interface: None,
        })],
    }
}

/// The index carries the contract's stakeholders, so `decompose` reads them
/// rather than guessing an empty set.
#[tokio::test]
async fn a_transaction_exercising_a_held_contract_decomposes() {
    let (_c, store) = start_store().await;
    commit_a_create(&store, "c0").await;
    let tx = an_exercise_on("c0");

    let index = contract_index(&store.inner, &tx, &Default::default()).await.unwrap();
    assert_eq!(
        index.get(&ContractId("c0".into())).map(|i| i.signatories.clone()),
        Some(vec![p("alice")])
    );
    assert_eq!(
        index.get(&ContractId("c0".into())).map(|i| i.observers.clone()),
        Some(vec![p("bob")])
    );
    // The ledger time design, L3 and L4: the salt and the creation time survive the
    // store, so the view's input copy can be authenticated by its recipients.
    let held = index.get(&ContractId("c0".into())).unwrap();
    assert_eq!((held.salt, held.created_at), (SALT, CREATED_AT));
    let views = decompose(&tx, &index).unwrap();
    assert_eq!(views.len(), 1);
    assert_eq!((views[0].inputs[0].salt, views[0].inputs[0].created_at), (SALT, CREATED_AT));
}

/// **This is the one that matters.** An index built by skipping a missing row
/// decomposes against a contract nobody holds: `ContractIndex`'s `LedgerStore`
/// arm answers `Ok` with empty stakeholders, so the view would address nobody
/// on that contract's behalf and no check anywhere would notice.
#[tokio::test]
async fn a_transaction_exercising_a_contract_the_store_does_not_hold_fails_and_names_it() {
    let (_c, store) = start_store().await;
    let tx = an_exercise_on("missing-one");

    let err = contract_index(&store.inner, &tx, &Default::default()).await.unwrap_err();
    assert!(matches!(&err, IndexError::Missing(id) if id.0 == "missing-one"), "{err:?}");
    assert!(err.to_string().contains("missing-one"), "{err}");
}

/// A transaction's own creates reach `decompose` through the tree, and
/// `require_inputs` skips a locally created target. Reading one from the store
/// would fail, because the store has never heard of it — which is exactly what
/// this store proves, holding nothing at all.
#[tokio::test]
async fn an_exercise_on_a_locally_created_contract_needs_no_store_row() {
    let (_c, store) = start_store().await;
    let tx = Transaction {
        seed: Seed::ZERO,
        submitters: vec![p("alice")],
        roots: vec![Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
            contract_id: ContractId("local".into()),
            code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(p("alice")),
            observers: vec![],
            arguments: fm! {"amount" => 1i64},
        }),
        Action::Exercise(Exercise {
            target: ContractId("local".into()),
            choice: "Archive".into(),
            actors: NonEmpty::one(p("alice")),
            choice_observers: vec![],
            argument: fm! {},
            consuming: true,
            consequences: vec![],
            interface: None,
        })],
    };

    let index = contract_index(&store.inner, &tx, &Default::default()).await.unwrap();
    assert!(index.get(&ContractId("local".into())).is_none());
    assert_eq!(decompose(&tx, &index).unwrap().len(), 2);
}
