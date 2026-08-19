use altcanton_model::transaction::{Action, Create, Exercise, Transaction};
use altcanton_model::{CodeRef, ContractId, PartyId, Seed};
use altcanton_testkit::FakeStore;
use altcanton_validation::{check_consistency_tolerant, check_root_authorization};

fn create(cid: &str, sig: &str, submitter: &str) -> Transaction {
    Transaction {
        seed: Seed::ZERO,
        submitters: vec![PartyId(submitter.into())],
        roots: vec![Action::Create(Create {
            contract_id: ContractId(cid.into()),
            code_ref: CodeRef("m#T".into()),
            signatories: vec![PartyId(sig.into())],
            observers: vec![],
            arguments: serde_json::json!({}),
        })],
    }
}

fn exercise_on(cid: &str, actor: &str) -> Transaction {
    Transaction {
        seed: Seed::ZERO,
        submitters: vec![PartyId(actor.into())],
        roots: vec![Action::Exercise(Exercise {
            target: ContractId(cid.into()),
            choice: "Archive".into(),
            actors: vec![PartyId(actor.into())],
            choice_observers: vec![],
            argument: serde_json::json!({}),
            consuming: true,
            consequences: vec![],
        })],
    }
}

#[test]
fn tolerant_consistency_allows_unknown_target() {
    // Exercise on a contract the store does not know -> Unknown -> tolerated.
    let store = FakeStore::new();
    assert!(check_consistency_tolerant(&exercise_on("absent", "alice"), &store).is_ok());
}

#[test]
fn tolerant_consistency_still_rejects_archived_target() {
    let mut store = FakeStore::new();
    store.insert_active("c0", &["alice"], &[]);
    store.archive("c0");
    assert!(check_consistency_tolerant(&exercise_on("c0", "alice"), &store).is_err());
}

#[test]
fn tolerant_consistency_allows_active_target() {
    let mut store = FakeStore::new();
    store.insert_active("c0", &["alice"], &[]);
    assert!(check_consistency_tolerant(&exercise_on("c0", "alice"), &store).is_ok());
}

#[test]
fn root_authorization_rejects_signatory_not_submitter() {
    // create with signatory alice, submitted by bob -> unauthorized.
    assert!(check_root_authorization(&create("c0", "alice", "bob")).is_err());
}

#[test]
fn root_authorization_accepts_signatory_submitter() {
    assert!(check_root_authorization(&create("c0", "alice", "alice")).is_ok());
}
