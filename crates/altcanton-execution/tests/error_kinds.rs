use altcanton_execution::interp::{Command, Interpreter, ExErr};
use altcanton_execution::testing::fixture_package;
use altcanton_execution::reader::InMemoryContracts;
use altcanton_model::{CodeRef, PartyId, Seed};
use altcanton_model::fm;
use std::sync::Arc;

#[tokio::test]
async fn unknown_module_is_missing_module() {
    // registry has no "counter" component registered
    let interp = Interpreter::new(vec![]).unwrap();
    let err = interp.run_create_command(vec![PartyId("alice".into())], Seed::ZERO,
        &CodeRef::new("counter", "Counter"), fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => 0i64}).await.unwrap_err();
    assert!(matches!(&err, ExErr::MissingModule(m) if m == "counter"), "got {err:?}");
}

#[tokio::test]
async fn a_template_computing_no_signatory_is_rejected() {
    // The `Silent` probe's signatories export returns an empty list. The
    // interpreter must reject rather than record an unwitnessed create.
    let interp = Interpreter::new(vec![("probes".into(), "tests/fixtures/probes.wasm".into())]).unwrap();
    let err = interp
        .run_create_command(
            vec![PartyId("alice".into())],
            altcanton_model::Seed::ZERO,
            &CodeRef::new("probes", "Silent"),
            fm!{"owner" => altcanton_model::Value::Party("alice".into())},
        ).await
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

#[tokio::test]
async fn a_guest_omitting_its_controllers_arm_is_rejected() {
    // `Mute` answers exercise_choice but has no arm in the controllers export,
    // so that export falls through to `Ok(vec![])`. This is the shape of bug
    // that motivated #18: the loud arm is the one nobody forgets, and the
    // quiet ones are the rest.
    //
    // The fall-through answers `Ok` deliberately. Every export can report a
    // fault now, so this asserts the host still rejects a guest that declines
    // to, and answers an empty party set instead.
    let mut r = InMemoryContracts::new();
    r.insert(fixture_package("probes"), "t0", CodeRef::new("probes", "Ticker"), fm!{"owner" => altcanton_model::Value::Party("alice".into()), "seq" => 0i64}, &["alice"], &[]);
    let err = Interpreter::new(vec![("probes".into(), "tests/fixtures/probes.wasm".into())])
        .unwrap()
        .with_reader(Arc::new(r))
        .run_exercise_command(
            vec![PartyId("alice".into())],
            altcanton_model::Seed::ZERO,
            "t0",
            "Mute",
            fm!{},
        ).await
        .unwrap_err();
    match err {
        ExErr::Reject(msg) => assert!(
            msg.contains("Controllers"),
            "message should name the export, got: {msg}"
        ),
        other => panic!("expected Reject, got {other:?}"),
    }
}

/// A fetch needs a stakeholder's authority: a submitter who is neither a
/// signatory nor an observer of the target cannot fetch it (design 2026-12-04
/// A2, after Canton's `authorizeFetch`).
#[tokio::test]
async fn a_fetch_by_a_non_stakeholder_is_rejected() {
    // A target the reader can resolve, so the rejection under test is the
    // authorization check, not an unresolvable target.
    let mut r = InMemoryContracts::new();
    r.insert(fixture_package("probes"), "t0", CodeRef::new("probes", "Ticker"), fm!{"owner" => altcanton_model::Value::Party("alice".into()), "seq" => 0i64}, &["alice"], &[]);
    let err = Interpreter::new(vec![])
        .unwrap()
        .with_reader(Arc::new(r))
        .run_commands(
            vec![PartyId("bob".into())],
            altcanton_model::Seed::ZERO,
            &[Command::Fetch { target: "t0".into(), interface: None }],
        ).await
        .unwrap_err();
    match err {
        // The message names the fault and the target it happened on, so a
        // reader can tell which fetch failed without re-running anything.
        ExErr::Reject(msg) => {
            assert!(msg.contains("not authorized"), "message should name the fault, got: {msg}");
            assert!(msg.contains("t0"), "message should name the target, got: {msg}");
        }
        other => panic!("expected Reject, got {other:?}"),
    }
}

/// The host names the export it called and the code ref it called on. The guest
/// names only the cause. These two assert the composed text, because a guest
/// message is a fragment and an in-crate test can see that fragment alone.
#[tokio::test]
async fn an_unknown_template_names_the_export_and_the_code_ref() {
    let interp = Interpreter::new(vec![("counter".into(), "tests/fixtures/counter.wasm".into())]).unwrap();
    let err = interp.run_create_command(vec![PartyId("alice".into())], altcanton_model::Seed::ZERO,
        &CodeRef::new("counter", "Nope"), fm!{"owner" => altcanton_model::Value::Party("alice".into())}).await.unwrap_err();
    match err {
        ExErr::Reject(msg) => assert_eq!(msg, "Precondition on counter#Nope failed: unknown template"),
        other => panic!("expected Reject, got {other:?}"),
    }
}

/// The same wrapper carries an author's own precondition failure. It names the
/// export that was called, so it must not claim a precondition failed above.
#[tokio::test]
async fn an_author_precondition_failure_names_the_export_and_the_code_ref() {
    let interp = Interpreter::new(vec![("counter".into(), "tests/fixtures/counter.wasm".into())]).unwrap();
    let err = interp.run_create_command(vec![PartyId("alice".into())], altcanton_model::Seed::ZERO,
        &CodeRef::new("counter", "Counter"), fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => -1i64}).await.unwrap_err();
    match err {
        ExErr::Reject(msg) => assert_eq!(msg, "Precondition on counter#Counter failed: count must be >= 0"),
        other => panic!("expected Reject, got {other:?}"),
    }
}

/// The defect the error channel exists to fix. `run_exercise` calls `consuming`
/// first, and before the channel that export answered `false` for an unknown
/// choice. `controllers` then returned an empty list, and the host rejected with
/// "Controllers on counter#Counter returned no parties" — correct, and naming
/// the wrong cause. `consuming` now reports the unknown choice itself.
#[tokio::test]
async fn an_unknown_choice_names_its_own_cause_rather_than_an_empty_party_set() {
    let mut r = InMemoryContracts::new();
    r.insert(fixture_package("counter"), "t0", CodeRef::new("counter", "Counter"), fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => 0i64}, &["alice"], &[]);
    let err = Interpreter::new(vec![("counter".into(), "tests/fixtures/counter.wasm".into())])
        .unwrap()
        .with_reader(Arc::new(r))
        .run_exercise_command(vec![PartyId("alice".into())], altcanton_model::Seed::ZERO,
            "t0", "Ghost", fm!{}).await
        .unwrap_err();
    match err {
        ExErr::Reject(msg) => assert_eq!(msg, "Consuming on counter#Counter failed: no choice Ghost"),
        other => panic!("expected Reject, got {other:?}"),
    }
}

/// The second fault that used to produce the same misleading rejection. The
/// choice is real and its argument does not decode, so `choice_controllers`
/// swallowed the decode error and answered an empty list. `run_choice` would
/// have reported it, and `controllers` rejects first, so no submitter saw it.
#[tokio::test]
async fn an_undecodable_choice_argument_names_the_decode_fault() {
    let mut r = InMemoryContracts::new();
    r.insert(fixture_package("counter"), "t0", CodeRef::new("counter", "Counter"), fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => 0i64}, &["alice"], &[]);
    let err = Interpreter::new(vec![("counter".into(), "tests/fixtures/counter.wasm".into())])
        .unwrap()
        .with_reader(Arc::new(r))
        .run_exercise_command(vec![PartyId("alice".into())], altcanton_model::Seed::ZERO,
            // No leaves at all, so the fault is the missing field. A misnamed one
            // is refused earlier, as an unknown field.
            "t0", "IncrementOther", fm!{}).await
        .unwrap_err();
    match err {
        ExErr::Reject(msg) => {
            // The prefix is the host's, and the cause after it is the guest's.
            assert!(msg.starts_with("Controllers on counter#Counter failed: "),
                "message should name the export and the code ref, got: {msg}");
            assert!(msg.contains("missing field"),
                "message should carry the decode fault, got: {msg}");
        }
        other => panic!("expected Reject, got {other:?}"),
    }
}

/// The `Exercise on … failed:` prefix accumulates once per nesting level. The
/// host hands an inner rejection back to the guest as a plain string
/// (`host.rs`), the guest propagates it with `?`, and the outer
/// `run_choice_body` wraps it again. So the composed message is the call chain,
/// innermost cause last, and its depth is bounded by `MAX_DEPTH`.
///
/// `IncrementOther` exercises `Increment` on the contract id it carries. Point it at a
/// `disclosure` contract and the inner call rejects.
///
/// **The inner cause changed with the typed payload, and it is now the earlier one.**
/// A guest's nested exercise sends a payload naming the choice's own template, so the
/// host compares `counter#Counter` against the `disclosure#Shared` it resolved for
/// `t1` and rejects before instantiating any component. It used to route into the
/// wrong package first and fail there, on `Consuming`. Same prefix depth, earlier
/// cause — this is issue #40's check on the nested path.
#[tokio::test]
async fn a_nested_exercise_composes_one_prefix_per_level() {
    let mut r = InMemoryContracts::new();
    r.insert(fixture_package("counter"), "t0", CodeRef::new("counter", "Counter"), fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => 0i64}, &["alice"], &[]);
    r.insert(fixture_package("disclosure"), "t1", CodeRef::new("disclosure", "Shared"),
        fm!{"amount" => 100i64, "owner" => altcanton_model::Value::Party("alice".into()), "watcher" => altcanton_model::Value::Party("bob".into())}, &["alice"], &["bob"]);
    let err = Interpreter::new(vec![
            ("counter".into(), "tests/fixtures/counter.wasm".into()),
            ("disclosure".into(), "tests/fixtures/disclosure.wasm".into()),
        ])
        .unwrap()
        .with_reader(Arc::new(r))
        .run_exercise_command(vec![PartyId("alice".into())], altcanton_model::Seed::ZERO,
            "t0", "IncrementOther", fm!{"other" => altcanton_model::Value::ContractId("t1".into())}).await
        .unwrap_err();
    match err {
        ExErr::Reject(msg) => assert_eq!(msg,
            "Exercise on counter#Counter failed: \
             choice Increment belongs to counter#Counter, but the target is a disclosure#Shared"),
        other => panic!("expected Reject, got {other:?}"),
    }
}

/// An unresolvable target reaches the guest as a sentence, not a bare id.
/// `interp::resolve` owns that wording and `conformance.rs` asserts the same
/// text on its own path, so neither half can regress alone.
#[tokio::test]
async fn an_unresolvable_nested_target_reads_as_a_sentence() {
    let mut r = InMemoryContracts::new();
    r.insert(fixture_package("counter"), "t0", CodeRef::new("counter", "Counter"), fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => 0i64}, &["alice"], &[]);
    let err = Interpreter::new(vec![("counter".into(), "tests/fixtures/counter.wasm".into())])
        .unwrap()
        .with_reader(Arc::new(r))
        .run_exercise_command(vec![PartyId("alice".into())], altcanton_model::Seed::ZERO,
            "t0", "IncrementOther", fm!{"other" => altcanton_model::Value::ContractId("ghost".into())}).await
        .unwrap_err();
    match err {
        ExErr::Reject(msg) => assert_eq!(msg,
            "Exercise on counter#Counter failed: contract ghost not found"),
        other => panic!("expected Reject, got {other:?}"),
    }
}

/// The `Signatories on … failed:` wording, on the only path that can produce it.
/// A generated table cannot: `do_create` calls `precond` first, on the same code
/// ref and the same bytes, so a key `signatories` would reject fails there first.
/// Only a hand-written table can accept in one export and refuse in the other,
/// which is what `probes#Refuses` does.
#[tokio::test]
async fn a_guest_refusing_to_compute_signatories_names_the_export() {
    let err = Interpreter::new(vec![("probes".into(), "tests/fixtures/probes.wasm".into())])
        .unwrap()
        .run_create_command(vec![PartyId("alice".into())], altcanton_model::Seed::ZERO,
            &CodeRef::new("probes", "Refuses"), fm!{"owner" => altcanton_model::Value::Party("alice".into())}).await
        .unwrap_err();
    match err {
        ExErr::Reject(msg) => assert_eq!(msg,
            "Signatories on probes#Refuses failed: this guest declines to answer"),
        other => panic!("expected Reject, got {other:?}"),
    }
}
