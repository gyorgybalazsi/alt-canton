use altcanton_execution::conformance::{check_conformance, ConformanceError};
use altcanton_execution::testing::fixture_package;
use altcanton_execution::interp::{Command, Interpreter};
use altcanton_execution::reader::InMemoryContracts;
use altcanton_model::transaction::{Action, Create, Exercise, Fetch, Transaction};
use altcanton_model::{CodeRef, ContractId, NonEmpty, PartyId, Seed};
use altcanton_model::fm;
use std::sync::Arc;

fn counter_interp() -> Interpreter {
    Interpreter::new(vec![("counter".into(), "tests/fixtures/counter.wasm".into())]).unwrap()
}

fn counter_interp_with(reader: InMemoryContracts) -> Interpreter {
    counter_interp().with_reader(Arc::new(reader))
}

#[tokio::test]
async fn run_commands_multi_root_gives_each_create_its_own_node_seed() {
    // Two root creates in ONE session get distinct content-addressed ids, because
    // they sit at positions 0 and 1 of the root frame — not two id-0 creates.
    let tx = counter_interp().run_commands(vec![PartyId("alice".into())], Seed::ZERO, &[
        Command::Create { code_ref: CodeRef::new("counter", "Counter"), args: fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => 0i64} },
        Command::Create { code_ref: CodeRef::new("counter", "Counter"), args: fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => 0i64} },
    ]).await.unwrap();
    assert_eq!(tx.roots.len(), 2);
    let ids: Vec<String> = tx.roots.iter().map(|a| match a {
        altcanton_model::transaction::Action::Create(c) => c.contract_id.0.clone(),
        _ => panic!("expected create"),
    }).collect();
    assert_ne!(ids[0], ids[1], "identical creates in one tx must get distinct ids via their node seeds");
}

#[tokio::test]
async fn reinterpret_reproduces_a_faithful_tx() {
    let interp = counter_interp();
    let tx = interp.run_create_command(vec![PartyId("alice".into())], Seed::ZERO,
        &CodeRef::new("counter", "Counter"), fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => 0i64}).await.unwrap();
    let again = interp.reinterpret(&tx).await.unwrap();
    assert_eq!(again, tx, "re-interpreting a faithful tx reproduces it byte-identically");
}

#[tokio::test]
async fn faithful_create_is_conformant() {
    let interp = counter_interp();
    let tx = interp.run_create_command(vec![PartyId("alice".into())], Seed::ZERO,
        &CodeRef::new("counter", "Counter"), fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => 0i64}).await.unwrap();
    assert!(check_conformance(&interp, &tx).await.is_ok());
}

#[tokio::test]
async fn tampered_create_field_is_nonconformant() {
    let interp = counter_interp();
    let mut tx = interp.run_create_command(vec![PartyId("alice".into())], Seed::ZERO,
        &CodeRef::new("counter", "Counter"), fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => 0i64}).await.unwrap();
    // Mutate the recorded create's argument; the recorded id no longer matches re-derivation.
    if let altcanton_model::transaction::Action::Create(c) = &mut tx.roots[0] {
        c.arguments = fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => 999i64};
    }
    assert!(matches!(check_conformance(&interp, &tx).await, Err(ConformanceError::Nonconformant { .. })));
}

#[tokio::test]
async fn tampered_signatory_is_nonconformant() {
    let interp = counter_interp();
    let mut tx = interp.run_create_command(vec![PartyId("alice".into())], Seed::ZERO,
        &CodeRef::new("counter", "Counter"), fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => 0i64}).await.unwrap();
    if let altcanton_model::transaction::Action::Create(c) = &mut tx.roots[0] {
        c.signatories = NonEmpty::one(PartyId("bob".into())); // code computes [alice]
    }
    assert!(matches!(check_conformance(&interp, &tx).await, Err(ConformanceError::Nonconformant { .. })));
}

#[tokio::test]
async fn wrong_contract_id_is_nonconformant() {
    let interp = counter_interp();
    let mut tx = interp.run_create_command(vec![PartyId("alice".into())], Seed::ZERO,
        &CodeRef::new("counter", "Counter"), fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => 0i64}).await.unwrap();
    if let altcanton_model::transaction::Action::Create(c) = &mut tx.roots[0] {
        c.contract_id = altcanton_model::ContractId("deadbeef".into());
    }
    assert!(matches!(check_conformance(&interp, &tx).await, Err(ConformanceError::Nonconformant { .. })));
}

#[tokio::test]
async fn multi_root_tampered_subtree_is_nonconformant() {
    let interp = counter_interp();
    let mut tx = interp.run_commands(vec![PartyId("alice".into())], Seed::ZERO, &[
        Command::Create { code_ref: CodeRef::new("counter", "Counter"), args: fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => 0i64} },
        Command::Create { code_ref: CodeRef::new("counter", "Counter"), args: fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => 1i64} },
    ]).await.unwrap();
    assert!(check_conformance(&interp, &tx).await.is_ok()); // faithful multi-root passes
    if let altcanton_model::transaction::Action::Create(c) = &mut tx.roots[1] {
        c.arguments = fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => 7i64};
    }
    assert!(matches!(check_conformance(&interp, &tx).await, Err(ConformanceError::Nonconformant { .. })));
}

#[tokio::test]
async fn faithful_exercise_conformant_but_tampered_consequence_not() {
    use altcanton_model::transaction::Action;
    // An existing committed counter, exposed via the in-memory reader.
    let mut reader = InMemoryContracts::new();
    reader.insert(fixture_package("counter"), "existing", CodeRef::new("counter", "Counter"), fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => 5i64}, &["alice"], &[]);
    let interp = counter_interp_with(reader);
    // Increment is consuming and creates a successor Counter{count+1} as its consequence.
    let mut tx = interp.run_exercise_command(vec![PartyId("alice".into())], Seed::ZERO,
        "existing", "Increment", fm!{}).await.unwrap();
    assert!(check_conformance(&interp, &tx).await.is_ok(), "faithful exercise re-interprets identically");
    // Tamper the consequence create's arguments; re-running Increment yields count 6, not 999.
    if let Action::Exercise(ex) = &mut tx.roots[0]
        && let Action::Create(c) = &mut ex.consequences[0] {
        c.arguments = fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => 999i64};
    }
    assert!(matches!(check_conformance(&interp, &tx).await, Err(ConformanceError::Nonconformant { .. })),
        "a mutated consequence subtree must be nonconformant");
}

#[tokio::test]
async fn missing_code_is_missing_code() {
    let empty = Interpreter::new(vec![]).unwrap(); // no components registered
    // Build a tx with a create referencing an unregistered module (hand-built; ids irrelevant).
    let tx = Transaction {
        seed: Seed::ZERO, submitters: vec![PartyId("alice".into())],
        roots: vec![altcanton_model::transaction::Action::Create(altcanton_model::transaction::Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
            contract_id: altcanton_model::ContractId("x".into()),
            code_ref: altcanton_model::CodeRef::new("counter", "Counter"),
            signatories: NonEmpty::one(PartyId("alice".into())), observers: vec![],
            arguments: fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => 0i64},
        })],
    };
    assert!(matches!(check_conformance(&empty, &tx).await, Err(ConformanceError::MissingCode(_))));
}

// NonconformantReject: a hand-built create with count:-1 bypasses the builder's precond;
// on re-interpretation the counter precond ("count must be >= 0") rejects, which is a
// nonconformance (the code would not produce this tx).
#[tokio::test]
async fn precond_failing_reinterpret_is_nonconformant_reject() {
    let interp = counter_interp();
    let tx = Transaction {
        seed: Seed::ZERO, submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
            contract_id: ContractId("x".into()),
            code_ref: CodeRef::new("counter", "Counter"),
            signatories: NonEmpty::one(PartyId("alice".into())), observers: vec![],
            arguments: fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => -1i64},
        })],
    };
    assert!(matches!(check_conformance(&interp, &tx).await, Err(ConformanceError::NonconformantReject(_))));
}

// Interp (operational, NOT a verdict): an exercise whose target is not resolvable by the
// reader (default NoContracts) fails re-interpretation with NotFound -> ConformanceError::Interp.
#[tokio::test]
async fn unresolvable_target_is_interp_error() {
    let interp = counter_interp();
    let tx = Transaction {
        seed: Seed::ZERO, submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Exercise(Exercise {
            target: ContractId("ghost".into()), choice: "Increment".into(),
            actors: NonEmpty::one(PartyId("alice".into())), choice_observers: vec![],
            argument: fm!{}, consuming: true, consequences: vec![],
            interface: None,
        })],
    };
    // Assert the text, not only the variant. `interp::resolve` builds this message and
    // this file used to add its own "unresolvable target: " prefix on top. The two are
    // one decision, so a test that reads only the variant lets either half regress alone.
    match check_conformance(&interp, &tx).await {
        Err(ConformanceError::Interp(msg)) => assert_eq!(msg, "contract ghost not found"),
        other => panic!("expected Interp, got {other:?}"),
    }
}

// Root Fetch reinterpret path: a faithful fetch of a committed contract (via the reader)
// re-interprets identically and is conformant.
#[tokio::test]
async fn faithful_fetch_root_is_conformant() {
    let mut reader = InMemoryContracts::new();
    reader.insert(fixture_package("counter"), "fc", CodeRef::new("counter", "Counter"), fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => 3i64}, &["alice"], &[]);
    let interp = counter_interp_with(reader);
    let tx = Transaction {
        seed: Seed::ZERO, submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Fetch(Fetch {
            target: ContractId("fc".into()), actors: NonEmpty::one(PartyId("alice".into())),
            interface: None,
        })],
    };
    assert!(check_conformance(&interp, &tx).await.is_ok(), "faithful fetch re-interprets identically");
}

/// #382: a peer that records a guest's party lists as returned, repeats included, and derives
/// a self-consistent id over them (what this host did before the fix) is refused by an honest
/// recipient, whose interpreter records the sets. The view hash keeps a list's count, and
/// so does the id, so the repeat cannot pass as the set.
#[tokio::test]
async fn a_create_recording_a_repeated_party_is_nonconformant() {
    use altcanton_model::Value;
    let interp = Interpreter::new(vec![("disclosure".into(), "tests/fixtures/disclosure.wasm".into())]).unwrap();
    let mut tx = interp.run_create_command(vec![PartyId("alice".into())], Seed::ZERO,
        &CodeRef::new("disclosure", "Joint"), fm!{"issuer" => Value::Party("alice".into()),
            "owner" => Value::Party("alice".into()), "watchers" => Value::List(vec![Value::Party("bob".into())]),
            "amount" => 1i64}).await.unwrap();
    assert!(check_conformance(&interp, &tx).await.is_ok(), "the control: the honest form conforms");
    if let Action::Create(c) = &mut tx.roots[0] {
        c.signatories = NonEmpty::new(vec![PartyId("alice".into()), PartyId("alice".into())]).unwrap();
        let canon = altcanton_model::fieldmap::canonical_bytes(&c.arguments);
        c.contract_id = altcanton_model::derive_contract_id(&c.salt, c.created_at, &c.package, &c.code_ref,
            &canon, &c.signatories, &c.observers);
    }
    assert!(matches!(check_conformance(&interp, &tx).await, Err(ConformanceError::Nonconformant { .. })));
}
