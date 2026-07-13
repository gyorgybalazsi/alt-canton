use altcanton_execution::interp::{Interpreter, ExErr};
use altcanton_model::{PartyId, Seed};
use serde_json::json;

#[test]
fn unknown_module_is_missing_module() {
    // registry has no "counter" component registered
    let interp = Interpreter::new(vec![]).unwrap();
    let err = interp.run_create_command(vec![PartyId("alice".into())], Seed::ZERO,
        "counter#Counter", json!({"owner":"alice","count":0})).unwrap_err();
    assert!(matches!(&err, ExErr::MissingModule(m) if m == "counter"), "got {err:?}");
}
