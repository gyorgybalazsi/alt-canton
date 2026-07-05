mod common;

use altcanton_ledger::{validate_and_commit, LedgerError};
use altcanton_model::{CodeRef, LocalId, PartyId};
use altcanton_model::transaction::{Action, ContractRef, Create, Exercise, Transaction};
use serde_json::json;

#[tokio::test]
async fn create_then_archive_end_to_end() {
    let (_c, store) = common::start().await;
    let create = Transaction { submitters: vec![PartyId("alice".into())], roots: vec![
        Action::Create(Create { local_id: LocalId(0), code_ref: CodeRef("m#T".into()),
            signatories: vec![PartyId("alice".into())], observers: vec![], arguments: json!({}) })
    ] };
    let committed = validate_and_commit(&store, &create).await.unwrap();
    let cid = committed.contract_ids[0].1.clone();

    let archive = Transaction { submitters: vec![PartyId("alice".into())], roots: vec![
        Action::Exercise(Exercise { target: ContractRef::Existing(cid.clone()), choice: "Archive".into(),
            actors: vec![PartyId("alice".into())], choice_observers: vec![], argument: json!({}),
            consuming: true, consequences: vec![] })
    ] };
    validate_and_commit(&store, &archive).await.unwrap();

    // Re-archiving must now be rejected as inconsistent (contract archived).
    let err = validate_and_commit(&store, &archive).await.unwrap_err();
    assert!(matches!(err, LedgerError::Rejected(_)));
}
