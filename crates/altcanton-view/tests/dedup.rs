//! The command deduplication table in a participant's own database.

use altcanton_model::fm;
use altcanton_model::transaction::{Action, Create};
use altcanton_model::{CodeRef, ContractId, NonEmpty, PartyId};
use altcanton_store::testing::{query, TestServer};
use altcanton_validation::Hash;
use altcanton_view::dedup::{self, Recorded};
use altcanton_view::{apply_views, ApplyOutcome, ParticipantStore};

fn dom() -> altcanton_model::DomainId { altcanton_model::DomainId::default_domain() }

async fn start() -> (TestServer, ParticipantStore) {
    let server = TestServer::start().await;
    let uri = server.database("store").await;
    let store = ParticipantStore::connect("alice-node", &uri).await.unwrap();
    store.bootstrap().await.unwrap();
    (server, store)
}

fn parties(ps: &[&str]) -> Vec<String> { ps.iter().map(|s| s.to_string()).collect() }

fn a_create_action(cid: &str) -> Action {
    Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
        contract_id: ContractId(cid.into()),
        code_ref: CodeRef::new("m", "T"),
        signatories: NonEmpty::one(PartyId("alice".into())),
        observers: vec![],
        arguments: fm! {"amount" => 1i64},
    })
}

/// **The acceptance is written with the transaction.** The request this node
/// recorded as pending becomes accepted, linked to its transaction, by the very
/// apply that commits it, and a record under another root hash is untouched.
#[tokio::test]
async fn an_applied_request_marks_its_own_record_accepted() {
    let (_s, store) = start().await;
    let alice = parties(&["alice"]);
    let root = Hash([7u8; 32]);
    dedup::record_pending(&store.inner, "c1", &alice, dom().as_str(), &root.0, 1).await.unwrap();
    dedup::record_pending(&store.inner, "c2", &alice, dom().as_str(), &[8u8; 32], 1).await.unwrap();

    let out = apply_views(&store, &dom(), 4, root, altcanton_view::Evidence::request([7; 64]),
        &[PartyId("alice".into())], vec![a_create_action("x0")], 0, None).await.unwrap();
    assert_eq!(out, ApplyOutcome::Applied);

    assert_eq!(dedup::lookup(&store.inner, "c1", &alice, 0).await.unwrap(),
        Some(Recorded::Accepted { domain: "default".into(), offset: 4 }));
    let link = query(&store.inner, "RETURN <string> dedup:['c1', ['alice']].transaction").await;
    assert_eq!(link, surrealdb::types::Value::String("transaction:['default', 4]".into()));
    assert_eq!(dedup::lookup(&store.inner, "c2", &alice, 0).await.unwrap(), Some(Recorded::Pending));
}

/// A record is refused while it was written after the cutoff, and ignored once
/// it was written at or before it, before any prune. The window runs from the
/// acceptance, not from the `pending` write.
#[tokio::test]
async fn a_record_is_forgotten_once_the_window_passes() {
    let (_s, store) = start().await;
    let alice = parties(&["alice"]);
    dedup::record_pending(&store.inner, "c1", &alice, "default", &[1u8; 32], 10).await.unwrap();
    dedup::record_accepted(&store.inner, "c1", &alice, 3, 1000).await.unwrap();
    assert_eq!(dedup::lookup(&store.inner, "c1", &alice, 999).await.unwrap(),
        Some(Recorded::Accepted { domain: "default".into(), offset: 3 }));
    assert_eq!(dedup::lookup(&store.inner, "c1", &alice, 1000).await.unwrap(), None);
    // The prune deletes exactly what the lookup ignores.
    dedup::record_pending(&store.inner, "c2", &alice, "default", &[2u8; 32], 1001).await.unwrap();
    dedup::prune(&store.inner, 1000).await.unwrap();
    let left = query(&store.inner, "RETURN array::len(SELECT VALUE id FROM dedup)").await;
    assert_eq!(left, surrealdb::types::Value::Number(surrealdb::types::Number::Int(1)));
    assert_eq!(dedup::lookup(&store.inner, "c2", &alice, 1000).await.unwrap(), Some(Recorded::Pending));
}

/// The same set of parties in another order names one record; another set, or
/// another command id, names another.
#[tokio::test]
async fn a_change_is_its_command_id_and_its_set_of_parties() {
    let (_s, store) = start().await;
    dedup::record_pending(&store.inner, "c1", &parties(&["bob", "alice"]), "default", &[1u8; 32], 1)
        .await.unwrap();
    assert_eq!(dedup::lookup(&store.inner, "c1", &parties(&["alice", "bob"]), 0).await.unwrap(),
        Some(Recorded::Pending));
    assert_eq!(dedup::lookup(&store.inner, "c1", &parties(&["alice"]), 0).await.unwrap(), None);
    assert_eq!(dedup::lookup(&store.inner, "c2", &parties(&["alice", "bob"]), 0).await.unwrap(), None);
}

/// A request that may have been ordered stays refused as unknown, with or without
/// its sequence. Neither that nor a rejection undoes an acceptance, and a
/// rejection of a pending request frees the change.
#[tokio::test]
async fn an_unanswered_or_rejected_request_ends_as_its_sequence_says() {
    let (_s, store) = start().await;
    let alice = parties(&["alice"]);
    for id in ["seq", "unseq", "acc", "rej"] {
        dedup::record_pending(&store.inner, id, &alice, "default", &[1u8; 32], 1).await.unwrap();
    }
    dedup::record_unknown(&store.inner, "seq", &alice, Some(7)).await.unwrap();
    dedup::record_unknown(&store.inner, "unseq", &alice, None).await.unwrap();
    dedup::record_accepted(&store.inner, "acc", &alice, 2, 5).await.unwrap();
    dedup::record_unknown(&store.inner, "acc", &alice, Some(9)).await.unwrap();
    dedup::record_rejected(&store.inner, "acc", &alice).await.unwrap();
    dedup::record_rejected(&store.inner, "rej", &alice).await.unwrap();

    assert_eq!(dedup::lookup(&store.inner, "seq", &alice, 0).await.unwrap(),
        Some(Recorded::Unknown { sequence: Some(7) }));
    assert_eq!(dedup::lookup(&store.inner, "unseq", &alice, 0).await.unwrap(),
        Some(Recorded::Unknown { sequence: None }));
    assert_eq!(dedup::lookup(&store.inner, "acc", &alice, 0).await.unwrap(),
        Some(Recorded::Accepted { domain: "default".into(), offset: 2 }));
    assert_eq!(dedup::lookup(&store.inner, "rej", &alice, 0).await.unwrap(), None);
}
