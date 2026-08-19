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

#[test]
fn a_template_computing_no_signatory_is_rejected() {
    // The `Silent` probe's signatories export returns an empty list. The
    // interpreter must reject rather than record an unwitnessed create.
    let interp = Interpreter::new(vec![("probes".into(), "tests/fixtures/probes.wasm".into())]).unwrap();
    let err = interp
        .run_create_command(
            vec![PartyId("alice".into())],
            altcanton_model::Seed::ZERO,
            "probes#Silent",
            json!({"owner": "alice"}),
        )
        .unwrap_err();
    match err {
        ExErr::Reject(msg) => {
            // `{which:?}` prints the variant name, so the case matters here.
            assert!(msg.contains("Signatories"), "message should name the export, got: {msg}");
            assert!(msg.contains("Silent"), "message should name the template, got: {msg}");
        }
        other => panic!("expected Reject, got {other:?}"),
    }
}
