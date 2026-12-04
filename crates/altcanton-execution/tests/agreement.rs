//! A template's optional agreement text: evaluated at create time, recomputed on demand, and
//! never recorded.
use altcanton_execution::host::ComponentRegistry;
use altcanton_execution::interp::{ExErr, Interpreter};
use altcanton_model::transaction::Action;
use altcanton_model::{fm, CodeRef, PackageId, PartyId, Seed};

fn fixtures() -> Vec<(String, std::path::PathBuf)> {
    vec![
        ("iou".into(), "tests/fixtures/iou.wasm".into()),
        ("counter".into(), "tests/fixtures/counter.wasm".into()),
        ("probes".into(), "tests/fixtures/probes.wasm".into()),
    ]
}

fn interp() -> Interpreter { Interpreter::new(fixtures()).unwrap() }

/// The package a stored contract would carry: the hash of its module's bytes.
fn pkg(module: &str) -> PackageId { ComponentRegistry::new(fixtures()).unwrap().package_of(module).unwrap() }

#[tokio::test]
async fn a_template_declaring_an_agreement_answers_with_its_text() {
    let text = interp()
        .agreement(&pkg("iou"), &CodeRef::new("iou", "Iou"), &fm!{"owner" => altcanton_model::Value::Party("alice".into()), "amount" => 42i64})
        .await.unwrap();
    assert_eq!(text.as_deref(), Some("alice holds an IOU for 42"));
}

/// The text follows the argument. A fixture whose two contracts gave one text would pass a
/// guest that ignored its argument.
#[tokio::test]
async fn the_text_is_computed_from_the_contract_argument() {
    let i = interp();
    let a = i.agreement(&pkg("iou"), &CodeRef::new("iou", "Iou"), &fm!{"owner" => altcanton_model::Value::Party("bob".into()), "amount" => 7i64}).await.unwrap();
    let b = i.agreement(&pkg("iou"), &CodeRef::new("iou", "Iou"), &fm!{"owner" => altcanton_model::Value::Party("carol".into()), "amount" => 9i64}).await.unwrap();
    assert_eq!((a.as_deref(), b.as_deref()), (Some("bob holds an IOU for 7"), Some("carol holds an IOU for 9")));
}

/// Optional: a template that declares no agreement answers `None`, and its creates are unchanged.
#[tokio::test]
async fn a_template_declaring_no_agreement_answers_none() {
    let i = interp();
    let args = fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => 0i64};
    assert_eq!(i.agreement(&pkg("counter"), &CodeRef::new("counter", "Counter"), &args).await.unwrap(), None);
    let tx = i.run_create_command(vec![PartyId("alice".into())], Seed::ZERO,
        &CodeRef::new("counter", "Counter"), args).await.unwrap();
    assert_eq!(tx.roots.len(), 1);
}

/// The create records exactly what it recorded before: the text is not an argument and not a
/// node property, so a template gaining an agreement moves no contract id.
#[tokio::test]
async fn a_create_does_not_record_the_text() {
    let args = fm!{"owner" => altcanton_model::Value::Party("alice".into()), "amount" => 42i64};
    let tx = interp().run_create_command(vec![PartyId("alice".into())], Seed::ZERO,
        &CodeRef::new("iou", "Iou"), args.clone()).await.unwrap();
    match &tx.roots[..] {
        [Action::Create(c)] => assert_eq!(c.arguments, args),
        other => panic!("expected one create, got {other:?}"),
    }
}

/// An agreement that fails rejects the create, before signatories run.
#[tokio::test]
async fn a_failing_agreement_rejects_the_create() {
    let err = interp().run_create_command(vec![PartyId("alice".into())], Seed::ZERO,
        &CodeRef::new("probes", "Disagrees"), fm!{"owner" => altcanton_model::Value::Party("alice".into())}).await.unwrap_err();
    match err {
        ExErr::Reject(msg) => assert_eq!(
            msg, "Agreement on probes#Disagrees failed: this guest will not state an agreement"),
        other => panic!("expected Reject, got {other:?}"),
    }
}

/// The export is pure: a ledger effect from it traps, as from any metadata export.
#[tokio::test]
async fn an_impure_agreement_traps() {
    let r = interp().agreement(&pkg("probes"), &CodeRef::new("probes", "Naughty"), &fm!{"owner" => altcanton_model::Value::Party("alice".into()), "seq" => 0i64}).await;
    assert!(matches!(r, Err(ExErr::Trap(_))), "impure agreement must trap, got {r:?}");
}

