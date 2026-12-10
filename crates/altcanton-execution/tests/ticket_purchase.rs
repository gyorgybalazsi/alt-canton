//! The `ticket` package's purchase through the real host: `Accept` runs in the component, fetches
//! the buyer's cash, exercises `Transfer` on it, which archives the cash through its `self_id`, and
//! creates the ticket. The tree it returns is a valid Layer 1 transaction. The guest's own tests run the same logic natively against
//! `MockLedger`; these run the component, so the `Numeric` amounts cross the WIT arena, and the
//! fetch and the nested exercise pass the interpreter's authorization rules, not the mock's.

use altcanton_execution::interp::Interpreter;
use altcanton_execution::reader::InMemoryContracts;
use altcanton_execution::testing::fixture_package;
use altcanton_model::transaction::Action;
use altcanton_model::value::Value;
use altcanton_model::{fm, CodeRef, PartyId, Seed};
use altcanton_validation::validate;
use std::sync::Arc;

fn ticket() -> Vec<(String, std::path::PathBuf)> {
    vec![("ticket".into(), "tests/fixtures/ticket.wasm".into())]
}

fn party(s: &str) -> Value {
    Value::Party(s.into())
}

/// Daml's `Decimal`, `Numeric 10`: `n` whole units.
fn decimal(n: i128) -> Value {
    Value::Numeric(altcanton_model::value::Numeric::new(n * 10i128.pow(10), 10).unwrap())
}

const OFFER: &str = "1#0";
const CASH: &str = "2#0";

/// The ledger after the first two transactions of a purchase: the bank issued alice 10, and the
/// organizer offered her a ticket at `price`.
fn facts(price: i128) -> InMemoryContracts {
    let mut r = InMemoryContracts::new();
    r.insert(fixture_package("ticket"), OFFER, CodeRef::new("ticket", "TicketOffer"),
        fm!{"organizer" => party("wizard"), "buyer" => party("alice"), "price" => decimal(price)},
        &["wizard"], &["alice"]);
    r.insert(fixture_package("ticket"), CASH, CodeRef::new("ticket", "Cash"),
        fm!{"issuer" => party("bank"), "owner" => party("alice"), "amount" => decimal(10)},
        &["bank"], &["alice"]);
    r
}

fn accept() -> altcanton_model::FieldMap {
    fm!{"cash_id" => Value::ContractId(CASH.into())}
}

/// The third transaction. Its tree is the Daml model's: `Transfer` is nonconsuming and archives
/// the cash it runs on in a nested `Archive`, Daml's `archive self` (#284).
#[tokio::test]
async fn accepting_pays_the_organizer_and_creates_the_ticket() {
    let tx = Interpreter::new(ticket()).unwrap()
        .with_reader(Arc::new(facts(10)))
        .run_exercise_command(vec![PartyId("alice".into())], Seed::ZERO, OFFER, "Accept", accept()).await
        .unwrap();

    let Action::Exercise(accepted) = &tx.roots[0] else { panic!("expected an exercise root") };
    assert_eq!((accepted.choice.as_str(), accepted.consuming), ("Accept", true));
    let [Action::Fetch(fetched), Action::Exercise(transfer), Action::Create(ticket)] = accepted.consequences.as_slice() else {
        panic!("expected fetch, Transfer and create under Accept, got {:?}", accepted.consequences)
    };
    assert_eq!(fetched.target.0, CASH);
    assert_eq!((transfer.target.0.as_str(), transfer.choice.as_str(), transfer.consuming), (CASH, "Transfer", false));
    assert_eq!(transfer.actors.to_vec(), vec![PartyId("alice".into())]);

    let [Action::Create(paid), Action::Exercise(archived)] = transfer.consequences.as_slice() else {
        panic!("expected Transfer to create one Cash and archive its own, got {:?}", transfer.consequences)
    };
    assert_eq!((archived.target.0.as_str(), archived.choice.as_str(), archived.consuming), (CASH, "Archive", true),
        "the body archives the cash it was exercised on, its self_id");
    assert_eq!(archived.actors.to_vec(), vec![PartyId("bank".into())], "the cash's signatory controls its Archive");
    assert!(archived.consequences.is_empty());
    assert_eq!(paid.code_ref, CodeRef::new("ticket", "Cash"));
    assert_eq!(paid.arguments.0["owner"], party("wizard"));
    assert_eq!(paid.arguments.0["amount"], decimal(10), "the amount crosses the arena and back unchanged");
    assert_eq!(paid.signatories.to_vec(), vec![PartyId("bank".into())]);

    assert_eq!(ticket.code_ref, CodeRef::new("ticket", "TicketAgreement"));
    // Sorted, as a set is recorded (#382), not in `signatory(organizer, owner)`'s order.
    assert_eq!(ticket.signatories.to_vec(), vec![PartyId("alice".into()), PartyId("wizard".into())]);

    validate(&tx, &facts(10)).expect("the fact store never fails")
        .expect("a purchase must produce a valid Layer 1 transaction");
}

/// Cash of another amount than the price fails the guest's assertion, with its message.
#[tokio::test]
async fn cash_of_another_amount_is_refused() {
    let err = Interpreter::new(ticket()).unwrap()
        .with_reader(Arc::new(facts(15)))
        .run_exercise_command(vec![PartyId("alice".into())], Seed::ZERO, OFFER, "Accept", accept()).await
        .unwrap_err();
    let msg = format!("{err:?}");
    assert!(msg.contains("the cash holds 10.0000000000, but the ticket costs 15.0000000000"), "got: {msg}");
}
