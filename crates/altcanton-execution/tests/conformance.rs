use altcanton_execution::interp::{Command, Interpreter};
use altcanton_model::{PartyId, Seed};
use serde_json::json;

fn counter_interp() -> Interpreter {
    Interpreter::new(vec![("counter".into(), "tests/fixtures/counter.wasm".into())]).unwrap()
}

#[test]
fn run_commands_multi_root_shares_create_index() {
    // Two root creates in ONE session get distinct content-addressed ids
    // (create_index 0 and 1) — not two id-0 creates.
    let tx = counter_interp().run_commands(vec![PartyId("alice".into())], Seed::ZERO, &[
        Command::Create { code_ref: "counter#Counter".into(), args: json!({"owner":"alice","count":0}) },
        Command::Create { code_ref: "counter#Counter".into(), args: json!({"owner":"alice","count":0}) },
    ]).unwrap();
    assert_eq!(tx.roots.len(), 2);
    let ids: Vec<String> = tx.roots.iter().map(|a| match a {
        altcanton_model::transaction::Action::Create(c) => c.contract_id.0.clone(),
        _ => panic!("expected create"),
    }).collect();
    assert_ne!(ids[0], ids[1], "identical creates in one tx must get distinct ids via create_index");
}

#[test]
fn reinterpret_reproduces_a_faithful_tx() {
    let interp = counter_interp();
    let tx = interp.run_create_command(vec![PartyId("alice".into())], Seed::ZERO,
        "counter#Counter", json!({"owner":"alice","count":0})).unwrap();
    let again = interp.reinterpret(&tx).unwrap();
    assert_eq!(again, tx, "re-interpreting a faithful tx reproduces it byte-identically");
}
