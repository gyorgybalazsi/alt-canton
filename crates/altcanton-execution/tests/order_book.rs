//! `market`'s order book through the real host: a nested payload crosses the WIT arena both ways.
//!
//! The book's payload is a list of `Order` records, each holding an enum (`Side`) and a variant
//! (`Price`). The guest's own tests run its logic natively against `MockLedger`; these run the
//! component, so the nesting crosses as an arena, is checked by `validate`, and comes back.
//!
//! The values below are written as the host sees them. Rust's derive writes a unit-only enum as
//! `Value::Enum` and a variant as `Value::Variant`, and a constructor that carries nothing carries
//! `Value::Unit`.

use altcanton_execution::interp::Interpreter;
use altcanton_execution::reader::InMemoryContracts;
use altcanton_execution::testing::fixture_package;
use altcanton_model::transaction::Action;
use altcanton_model::value::Value;
use altcanton_model::{fm, CodeRef, PartyId, Seed};
use altcanton_validation::validate;
use std::collections::BTreeMap;
use std::sync::Arc;

fn market() -> Vec<(String, std::path::PathBuf)> {
    vec![("market".into(), "tests/fixtures/market.wasm".into())]
}

fn olga() -> Vec<PartyId> {
    vec![PartyId("olga".into())]
}

fn limit(p: i64) -> Value {
    Value::Variant("Limit".into(), Box::new(Value::Int64(p)))
}

fn market_price() -> Value {
    Value::Variant("Market".into(), Box::new(Value::Unit))
}

fn order(trader: &str, side: &str, price: Value, quantity: i64) -> Value {
    Value::Record(BTreeMap::from([
        ("trader".to_string(), Value::Party(trader.into())),
        ("side".to_string(), Value::Enum(side.into())),
        ("price".to_string(), price),
        ("quantity".to_string(), Value::Int64(quantity)),
    ]))
}

fn book_code_ref() -> CodeRef {
    CodeRef::new("market", "OrderBook")
}

/// A book already on the ledger, with one bid resting on it.
fn facts() -> InMemoryContracts {
    let mut r = InMemoryContracts::new();
    r.insert(
        fixture_package("market"), "1#0", book_code_ref(),
        fm!{"operator" => Value::Party("olga".into()), "orders" => Value::List(vec![order("ann", "Buy", limit(99), 5)])},
        &["olga"], &[],
    );
    r
}

/// A client creates a book whose payload nests three levels. The host records the client's value
/// as given, so what this proves is that the guest decoded it: the create needs the guest's
/// precondition and its signatories, and both read the nested orders.
#[tokio::test]
async fn a_client_creates_a_book_of_nested_orders() {
    let orders = Value::List(vec![order("ann", "Buy", limit(99), 5), order("cat", "Sell", market_price(), 9)]);
    let tx = Interpreter::new(market()).unwrap()
        .run_create_command(olga(), Seed::ZERO, &book_code_ref(),
            fm!{"operator" => Value::Party("olga".into()), "orders" => orders.clone()}).await
        .unwrap();

    let Action::Create(book) = &tx.roots[0] else { panic!("expected a create root") };
    assert_eq!(book.code_ref, book_code_ref());
    assert_eq!(book.arguments.0["orders"], orders);
    assert_eq!(book.signatories.to_vec(), olga());
}

/// `Place` reads the stored book's nested orders, appends one, and recreates the book. The new
/// book's payload is the old list plus the placed order, which the guest decoded from the choice
/// argument's own nested record.
#[tokio::test]
async fn placing_an_order_recreates_the_book_with_it() {
    let placed = order("eve", "Sell", limit(103), 4);
    let tx = Interpreter::new(market()).unwrap()
        .with_reader(Arc::new(facts()))
        .run_exercise_command(olga(), Seed::ZERO, "1#0", "Place", fm!{"order" => placed.clone()}).await
        .unwrap();

    let Action::Exercise(place) = &tx.roots[0] else { panic!("expected an exercise root") };
    assert!(place.consuming);
    // The new book is the guest's own create, built from the stored book and the decoded order.
    let [Action::Create(book)] = place.consequences.as_slice() else {
        panic!("expected Place to create one book, got {:?}", place.consequences)
    };
    assert_eq!(book.arguments.0["orders"], Value::List(vec![order("ann", "Buy", limit(99), 5), placed]));

    validate(&tx, &facts()).expect("the fact store never fails")
        .expect("placing an order must produce a valid Layer 1 transaction");
}

/// The precondition reads a field two records down. A nested order of no quantity rejects the
/// create, with the guest's own message.
#[tokio::test]
async fn the_precondition_reaches_into_a_nested_order() {
    let err = Interpreter::new(market()).unwrap()
        .with_reader(Arc::new(facts()))
        .run_exercise_command(olga(), Seed::ZERO, "1#0", "Place",
            fm!{"order" => order("fay", "Buy", market_price(), 0)}).await
        .unwrap_err();
    let msg = format!("{err:?}");
    assert!(msg.contains("every order needs a positive quantity"), "got: {msg}");
}

/// A variant constructor the type does not declare is refused by the guest's strict decoder,
/// naming it, rather than read as some other price.
#[tokio::test]
async fn an_unknown_price_constructor_is_refused() {
    let bad = order("gil", "Buy", Value::Variant("Stop".into(), Box::new(Value::Int64(1))), 1);
    let err = Interpreter::new(market()).unwrap()
        .with_reader(Arc::new(facts()))
        .run_exercise_command(olga(), Seed::ZERO, "1#0", "Place", fm!{"order" => bad}).await
        .unwrap_err();
    let msg = format!("{err:?}");
    assert!(msg.contains("unknown constructor `Stop`"), "got: {msg}");
}

/// `Best` is nonconsuming and answers an optional record, so its result crosses back as a nested
/// value. The tree records no result, so this asserts the call completes and creates nothing.
#[tokio::test]
async fn best_answers_without_touching_the_book() {
    let tx = Interpreter::new(market()).unwrap()
        .with_reader(Arc::new(facts()))
        .run_exercise_command(olga(), Seed::ZERO, "1#0", "Best", fm!{"side" => Value::Enum("Buy".into())}).await
        .unwrap();
    let Action::Exercise(best) = &tx.roots[0] else { panic!("expected an exercise root") };
    assert!(!best.consuming);
    assert!(best.consequences.is_empty());
}
