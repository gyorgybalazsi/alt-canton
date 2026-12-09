mod common;

use altcanton_ledger::{validate_and_commit, LedgerError};
use altcanton_model::{CodeRef, ContractId, NonEmpty, PartyId};
use altcanton_model::transaction::{Action, Create, Exercise, Fetch, Transaction};
use altcanton_model::fm;

#[tokio::test]
async fn create_then_archive_end_to_end() {
    let (_c, store) = common::start().await;
    let create = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())], roots: vec![
        Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]), contract_id: ContractId("c0".into()), code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(PartyId("alice".into())), observers: vec![], arguments: fm!{} })
    ] };
    let committed = validate_and_commit(&store, &create).await.unwrap();
    let cid = committed.contract_ids[0].clone();

    let archive = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())], roots: vec![
        Action::Exercise(Exercise { target: cid.clone(), choice: "Archive".into(),
            actors: NonEmpty::one(PartyId("alice".into())), choice_observers: vec![], argument: fm!{},
            consuming: true, consequences: vec![], interface: None })
    ] };
    validate_and_commit(&store, &archive).await.unwrap();

    // Re-archiving must now be rejected as inconsistent (contract archived).
    let err = validate_and_commit(&store, &archive).await.unwrap_err();
    assert!(matches!(err, LedgerError::Rejected(_)));
}

#[tokio::test]
async fn fetch_active_then_archived_end_to_end() {
    let (_c, store) = common::start().await;
    let create = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())], roots: vec![
        Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]), contract_id: ContractId("c0".into()), code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(PartyId("alice".into())), observers: vec![], arguments: fm!{} })
    ] };
    let cid = validate_and_commit(&store, &create).await.unwrap().contract_ids[0].clone();

    // Fetching the active contract succeeds and leaves it active (a fetch never archives).
    let fetch = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())], roots: vec![
        Action::Fetch(Fetch { target: cid.clone(),
            actors: NonEmpty::one(PartyId("alice".into())), interface: None })
    ] };
    validate_and_commit(&store, &fetch).await.unwrap();
    assert_eq!(
        store.contract_info_async(&cid).await.unwrap().status,
        altcanton_validation::ContractStatus::Active
    );

    // Archive it, then a fetch of the now-archived contract is rejected as inconsistent.
    let archive = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())], roots: vec![
        Action::Exercise(Exercise { target: cid.clone(), choice: "Archive".into(),
            actors: NonEmpty::one(PartyId("alice".into())), choice_observers: vec![], argument: fm!{},
            consuming: true, consequences: vec![], interface: None })
    ] };
    validate_and_commit(&store, &archive).await.unwrap();
    let err = validate_and_commit(&store, &fetch).await.unwrap_err();
    assert!(matches!(err, LedgerError::Rejected(_)));
}
