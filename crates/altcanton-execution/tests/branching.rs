use altcanton_model::CodeRef;
use altcanton_execution::testing::fixture_package;
use altcanton_execution::interp::Interpreter;
use altcanton_execution::reader::InMemoryContracts;
use altcanton_model::transaction::Action;
use altcanton_model::PartyId;
use altcanton_model::fm;
use std::sync::Arc;

/// Alice observes bob's Iou, so her `FetchAndFlag` body may read it: a fetch needs a
/// stakeholder's authority (design 2026-12-04 A2).
async fn run(other_id: &str, other_amount: i64) -> altcanton_model::transaction::Transaction {
    let mut r = InMemoryContracts::new();
    r.insert(fixture_package("iou"), "1#0", CodeRef::new("iou", "Iou"), fm!{"owner" => altcanton_model::Value::Party("alice".into()), "amount" => 10i64}, &["alice"], &[]);
    r.insert(fixture_package("iou"), other_id, CodeRef::new("iou", "Iou"), fm!{"owner" => altcanton_model::Value::Party("bob".into()), "amount" => other_amount}, &["bob"], &["alice"]);
    Interpreter::new(vec![("iou".into(), "tests/fixtures/iou.wasm".into())]).unwrap()
        .with_reader(Arc::new(r))
        .run_exercise_command(vec![PartyId("alice".into())], altcanton_model::Seed::ZERO, "1#0", "FetchAndFlag", fm!{"other" => altcanton_model::Value::ContractId(other_id.into())}).await.unwrap()
}

fn created_amount(tx: &altcanton_model::transaction::Transaction) -> i64 {
    match &tx.roots[0] {
        Action::Exercise(ex) => {
            assert!(matches!(ex.consequences[0], Action::Fetch(_)), "fetch recorded first");
            match &ex.consequences[1] { Action::Create(c) => match &c.arguments.0["amount"] { altcanton_model::Value::Int64(i) => *i, other => panic!("{other:?}") }, _ => panic!() }
        }
        _ => panic!("expected exercise"),
    }
}

#[tokio::test]
async fn branches_on_fetched_amount() {
    assert_eq!(created_amount(&run("2#0", 50).await), 999); // other bigger
    assert_eq!(created_amount(&run("3#0", 5).await), 0);     // other smaller
}

/// The party rules the `iou` guest computes, and the code ref it stamps on what it creates.
///
/// `branches_on_fetched_amount` above reads the created `amount` alone, so it was the only cover
/// this guest had: a build whose `signatories` returned an extra party passed the whole suite.
/// Conformance cannot close that, because it re-runs the same guest and compares it against itself.
#[tokio::test]
async fn the_created_iou_carries_its_owner_alone_as_signatory() {
    let tx = run("2#0", 50).await;
    let Action::Exercise(ex) = &tx.roots[0] else { panic!("expected an exercise") };
    let Action::Create(c) = &ex.consequences[1] else { panic!("expected a create") };
    assert_eq!(c.signatories.to_vec(), vec![PartyId("alice".into())]);
    assert!(c.observers.is_empty(), "Iou declares no observer");
    assert_eq!(c.code_ref, CodeRef::new("iou", "Iou"));
}
