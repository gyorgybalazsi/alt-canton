use altcanton_model::transaction::{Action, Create, Exercise, Transaction};
use altcanton_model::{CodeRef, ContractId, NonEmpty, PartyId, Seed};
use altcanton_testkit::FakeStore;
use altcanton_validation::{check_consistency_tolerant, check_root_authorization};

fn create(cid: &str, sig: &str, submitter: &str) -> Transaction {
    Transaction {
        seed: Seed::ZERO,
        submitters: vec![PartyId(submitter.into())],
        roots: vec![Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
            contract_id: ContractId(cid.into()),
            code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(PartyId(sig.into())),
            observers: vec![],
            arguments: altcanton_model::fm!{},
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
            actors: NonEmpty::one(PartyId(actor.into())),
            choice_observers: vec![],
            argument: altcanton_model::fm!{},
            consuming: true,
            consequences: vec![],
            interface: None,
        })],
    }
}

#[test]
fn tolerant_consistency_allows_unknown_target() {
    // Exercise on a contract the store does not know -> Unknown -> tolerated.
    let store = FakeStore::new();
    assert!(check_consistency_tolerant(&exercise_on("absent", "alice"), &store)
        .expect("FakeStore never fails").is_ok());
}

#[test]
fn tolerant_consistency_still_rejects_archived_target() {
    let mut store = FakeStore::new();
    store.insert_active("c0", &["alice"], &[]);
    store.archive("c0");
    assert!(check_consistency_tolerant(&exercise_on("c0", "alice"), &store)
        .expect("FakeStore never fails").is_err());
}

#[test]
fn tolerant_consistency_allows_active_target() {
    let mut store = FakeStore::new();
    store.insert_active("c0", &["alice"], &[]);
    assert!(check_consistency_tolerant(&exercise_on("c0", "alice"), &store)
        .expect("FakeStore never fails").is_ok());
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

#[test]
fn every_create_has_at_least_one_informee() {
    // The premise of the covering argument in
    // docs/theory/ledger-model-foundations.md §1: every contract has >=1
    // signatory, so every create is witnessed by somebody.
    // The file already imports Action, Create, Transaction, CodeRef,
    // ContractId, PartyId and Seed. Add NonEmpty to that top-level import
    // rather than shadowing it here.

    let tx = Transaction {
        seed: Seed::ZERO,
        submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
            contract_id: ContractId("c0".into()),
            code_ref: CodeRef::new("mod", "Iou"),
            signatories: NonEmpty::one(PartyId("alice".into())),
            observers: vec![],   // no observer: signatories alone must carry it
            arguments: altcanton_model::fm!{},
        })],
    };
    let store = FakeStore::new();   // knows no contracts, so it answers Unknown
    for projected in altcanton_validation::projection::informees(&tx, &store).unwrap() {
        assert!(
            !projected.informees.is_empty(),
            "action {} has no informee",
            projected.preorder_index
        );
    }
}

#[test]
fn an_exercise_on_an_unknown_target_still_has_an_informee() {
    // A participant that has never witnessed the target answers Unknown with
    // empty party sets. That is legitimate, and it is why
    // ContractInfo.signatories stays a plain Vec. The exercise is still
    // witnessed, because its own actors cannot be empty.

    let tx = Transaction {
        seed: Seed::ZERO,
        submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Exercise(Exercise {
            target: ContractId("never-seen".into()),
            choice: "Do".into(),
            actors: NonEmpty::one(PartyId("alice".into())),
            choice_observers: vec![],
            argument: altcanton_model::fm!{},
            consuming: false,
            consequences: vec![],
            interface: None,
        })],
    };
    let store = FakeStore::new();   // answers Unknown with empty party sets
    let projected = altcanton_validation::projection::informees(&tx, &store).unwrap();
    assert_eq!(projected.len(), 1);
    assert_eq!(projected[0].informees, vec![PartyId("alice".into())]);
}

#[test]
fn a_fetch_on_an_unknown_target_still_has_an_informee() {
    // Same reasoning as the exercise case: the guarantee comes from the
    // action's own actors, not from what the store knows about the target.
    use altcanton_model::transaction::Fetch;

    let tx = Transaction {
        seed: Seed::ZERO,
        submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Fetch(Fetch {
            target: ContractId("never-seen".into()),
            actors: NonEmpty::one(PartyId("alice".into())),
            interface: None,
        })],
    };
    let store = FakeStore::new();
    let projected = altcanton_validation::projection::informees(&tx, &store).unwrap();
    assert_eq!(projected[0].informees, vec![PartyId("alice".into())]);
}
