//! A fetch names the type it expects; the contract names what it is. Those are two
//! independent sources, and `l.fetch` (on `dyn Ledger`) compares them.
//!
//! Without that check a fetch across templates succeeds whenever the field names line up.
//! `Iou { owner, amount }` and `Token { issuer, owner, amount }` line up exactly, which is
//! why these two are the pair under test rather than an invented one.

use altcanton_execution::testing::fixture_package;
use altcanton_execution::interp::{Command, ExErr, Interpreter};
use altcanton_execution::reader::InMemoryContracts;
use altcanton_model::transaction::Action;
use altcanton_model::{fm, CodeRef, PartyId, Seed};
use altcanton_validation::validate;
use std::sync::Arc;

fn reader() -> InMemoryContracts {
    let mut r = InMemoryContracts::new();
    r.insert(fixture_package("iou"), "i0", CodeRef::new("iou", "Iou"), fm!{"owner" => altcanton_model::Value::Party("alice".into()), "amount" => 5i64},
             &["alice"], &[]);
    r.insert(fixture_package("iou"), "i1", CodeRef::new("iou", "Iou"), fm!{"owner" => altcanton_model::Value::Party("alice".into()), "amount" => 999i64},
             &["alice"], &[]);
    // A Token, not an Iou. Its payload carries `owner` and `amount` too, so it decodes
    // cleanly as an `Iou` if nothing checks the identity.
    r.insert(fixture_package("token"), "t0", CodeRef::new("token", "Token"),
             fm!{"issuer" => altcanton_model::Value::Party("acme".into()), "owner" => altcanton_model::Value::Party("alice".into()), "amount" => 999i64}, &["acme"], &["alice"]);
    r
}

async fn fetch_from(target: &str) -> Result<altcanton_model::transaction::Transaction, ExErr> {
    let interp = Interpreter::new(vec![
            ("iou".into(), "tests/fixtures/iou.wasm".into()),
            ("token".into(), "tests/fixtures/token.wasm".into()),
        ]).unwrap().with_reader(Arc::new(reader()));
    interp.run_commands(vec![PartyId("alice".into())], Seed::ZERO, &[Command::Exercise {
        target: "i0".into(),
        code_ref: Some(CodeRef::new("iou", "Iou")),
        choice: "FetchAndFlag".into(),
        arg: fm!{"other" => altcanton_model::Value::ContractId(target.into())},
        interface: None,
    }]).await
}

#[tokio::test]
async fn fetching_another_templates_contract_is_rejected_and_names_both() {
    let err = fetch_from("t0").await.unwrap_err();
    let ExErr::Reject(msg) = err else { panic!("expected a rejection, got {err:?}") };
    assert!(msg.contains("token#Token") && msg.contains("iou#Iou"), "{msg}");
}

/// The control. Without it a check that rejected every fetch would read the same.
///
/// It also pins that the fetch still *reads* — `i1` carries `amount: 999`, above `i0`'s 5,
/// so `FetchAndFlag`'s branch takes the 999 arm and creates an `Iou` with `amount: 999`.
/// A check that let the fetch through but returned an empty payload would fail here.
#[tokio::test]
async fn fetching_the_expected_template_still_reads_its_fields() {
    let tx = fetch_from("i1").await.unwrap();
    let Action::Exercise(ex) = &tx.roots[0] else { panic!("expected an exercise root") };
    let Action::Fetch(f) = &ex.consequences[0] else { panic!("expected a fetch first") };
    assert_eq!(f.target.0, "i1");
    let Action::Create(c) = &ex.consequences[1] else { panic!("expected a create second") };
    assert_eq!(c.code_ref, CodeRef::new("iou", "Iou"));
    assert_eq!(c.arguments.0["amount"], altcanton_model::Value::Int64(999));

    // A tree of the right shape is not a tree the ledger accepts. This repo learned that
    // the hard way: four review rounds passed over a flagship example that built an
    // unauthorized transaction, because every test asserted shape and none ran `validate`.
    validate(&tx, &reader()).expect("the reader never fails")
        .expect("the fetch path must produce a transaction Layer 1 accepts");
}
