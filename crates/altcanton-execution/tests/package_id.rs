//! Code identity, C1 and C2: a create records the package its component was
//! loaded from, the contract id is derived under it, and a view that claims
//! another package does not conform.

use altcanton_execution::conformance::{check_view_conformance, ConformanceError};
use altcanton_execution::host::ComponentRegistry;
use altcanton_execution::interp::{Command, Interpreter};
use altcanton_model::fieldmap::canonical_bytes;
use altcanton_model::transaction::Action;
use altcanton_model::{derive_contract_id, derive_node_seed, fm, CodeRef, PackageId, PartyId, Seed};
use altcanton_validation::decompose::decompose;
use altcanton_validation::view::{ContractIndex, CoreKind};

const COUNTER: &str = "tests/fixtures/counter.wasm";

fn counter_package() -> PackageId {
    PackageId::of_bytes(&std::fs::read(COUNTER).unwrap())
}

fn interp() -> Interpreter {
    Interpreter::new(vec![("counter".into(), COUNTER.into())]).unwrap()
}

async fn create_counter() -> altcanton_model::transaction::Transaction {
    interp().run_commands(vec![PartyId("alice".into())], Seed([3u8; 32]), &[Command::Create {
        code_ref: CodeRef::new("counter", "Counter"), args: fm!{"owner" => "alice", "count" => 0i64},
    }]).await.unwrap()
}

#[test]
fn the_registry_names_each_module_by_the_hash_of_its_file() {
    let registry = ComponentRegistry::new(vec![("counter".into(), COUNTER.into())]).unwrap();
    assert_eq!(registry.package_of("counter"), Some(counter_package()));
    assert_eq!(registry.package_of("token"), None);
}

#[tokio::test]
async fn a_create_records_its_components_package_and_its_id_derives_under_it() {
    let tx = create_counter().await;
    let Action::Create(c) = &tx.roots[0] else { panic!("expected a create") };
    assert_eq!(c.package, counter_package());
    let expected = derive_contract_id(&derive_node_seed(&Seed([3u8; 32]), 0), &counter_package(),
        &c.code_ref, &canonical_bytes(&c.arguments), &c.signatories, &c.observers);
    assert_eq!(c.contract_id, expected);
}

/// A recipient whose build of `counter` differs from the submitter's produces a
/// create under its own package, and so a different subtree.
#[tokio::test]
async fn a_view_that_claims_another_package_does_not_conform() {
    let tx = create_counter().await;
    let mut views = decompose(&tx, &ContractIndex::new()).unwrap();
    check_view_conformance(&interp(), &views[0]).await.expect("the honest view conforms");
    let CoreKind::Create(c) = &mut views[0].core[0].kind else { panic!("expected a create") };
    c.package = PackageId([8; 32]);
    let err = check_view_conformance(&interp(), &views[0]).await.unwrap_err();
    assert!(matches!(err, ConformanceError::ViewNonconformant { .. }), "got {err:?}");
}
