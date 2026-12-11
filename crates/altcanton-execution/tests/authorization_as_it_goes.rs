//! The interpreter checks authorization as it builds the transaction, the way Canton's
//! Speedy does (`PartialTransaction.insertCreate`, `insertFetch`, `beginExercises`), and a
//! fetch needs a stakeholder's authority (`AuthorizationChecker.authorizeFetch`). Design
//! `docs/superpowers/specs/2026-12-04-altcanton-daml-lf-authorization-gaps-design.md`,
//! A1 and A2.
//!
//! Layer 1 still judges the finished transaction. These tests run the interpreter alone,
//! so a rejection here can only come from the check under test.

use altcanton_execution::testing::fixture_package;
use altcanton_execution::interp::{Command, ExErr, Interpreter};
use altcanton_execution::reader::InMemoryContracts;
use altcanton_model::transaction::Action;
use altcanton_model::{fm, CodeRef, PartyId, Seed};
use std::sync::Arc;

fn p(s: &str) -> PartyId { PartyId(s.into()) }

fn interp(reader: InMemoryContracts) -> Interpreter {
    Interpreter::new(vec![
        ("counter".into(), "tests/fixtures/counter.wasm".into()),
        ("iou".into(), "tests/fixtures/iou.wasm".into()),
        ("probes".into(), "tests/fixtures/probes.wasm".into()),
    ]).unwrap().with_reader(Arc::new(reader))
}

fn reject_text(r: Result<altcanton_model::transaction::Transaction, ExErr>) -> String {
    match r {
        Err(ExErr::Reject(m)) => m,
        other => panic!("expected a rejection, got {other:?}"),
    }
}

/// A create command from a party who is not a signatory fails before anything is recorded.
#[tokio::test]
async fn a_create_without_its_signatories_authority_is_rejected() {
    let r = interp(InMemoryContracts::new()).run_commands(vec![p("bob")], Seed::ZERO,
        &[Command::Create { code_ref: CodeRef::new("counter", "Counter"),
            args: fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => 0i64} }]).await;
    let m = reject_text(r);
    assert!(m.contains("Create of counter#Counter is not authorized"), "{m}");
    assert!(m.contains("alice"), "the message names the missing party: {m}");
}

/// The control: the signatory submitting it is accepted.
#[tokio::test]
async fn a_create_by_its_signatory_is_accepted() {
    interp(InMemoryContracts::new()).run_commands(vec![p("alice")], Seed::ZERO,
        &[Command::Create { code_ref: CodeRef::new("counter", "Counter"),
            args: fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => 0i64} }]).await.unwrap();
}

/// A party who does not control the choice never runs its body. `Malformed { which: 0 }`
/// creates a payload with a duplicate leaf, so a body that ran would be rejected for that,
/// naming the leaf. The rejection names authorization instead.
#[tokio::test]
async fn an_exercise_without_its_controllers_authority_never_runs_the_body() {
    let mut own = InMemoryContracts::new();
    own.insert(fixture_package("probes"), "t0", CodeRef::new("probes", "Ticker"),
        fm!{"owner" => altcanton_model::Value::Party("alice".into()), "seq" => 0i64}, &["alice"], &[]);
    let r = interp(own).run_commands(vec![p("bob")], Seed::ZERO, &[Command::Exercise {
        target: "t0".into(), code_ref: None, choice: "Malformed".into(), arg: fm!{"which" => 0i64}, interface: None }]).await;
    let m = reject_text(r);
    assert!(m.contains("Exercise of Malformed on probes#Ticker is not authorized"), "{m}");
    assert!(!m.contains("owner"), "the body's own fault must not surface: {m}");
}

/// The control for the test above: run by the controller, the body runs and fails for
/// its own reason, so the message above really is the body that never ran.
#[tokio::test]
async fn the_same_exercise_by_its_controller_runs_the_body() {
    let mut own = InMemoryContracts::new();
    own.insert(fixture_package("probes"), "t0", CodeRef::new("probes", "Ticker"),
        fm!{"owner" => altcanton_model::Value::Party("alice".into()), "seq" => 0i64}, &["alice"], &[]);
    let r = interp(own).run_commands(vec![p("alice")], Seed::ZERO, &[Command::Exercise {
        target: "t0".into(), code_ref: None, choice: "Malformed".into(), arg: fm!{"which" => 0i64}, interface: None }]).await;
    assert!(r.is_err(), "the duplicate leaf is still rejected");
    let text = format!("{:?}", r.unwrap_err());
    assert!(!text.contains("not authorized"), "{text}");
}

/// A body has its target's signatories and its controllers, and no more. `Malformed
/// { which: 4 }` creates a well-formed `Ticker` owned by alice from a Ticker bob owns,
/// so the create inside it needs alice, whom the body does not have.
#[tokio::test]
async fn a_create_inside_a_body_without_the_authority_is_rejected() {
    let mut own = InMemoryContracts::new();
    own.insert(fixture_package("probes"), "t0", CodeRef::new("probes", "Ticker"),
        fm!{"owner" => altcanton_model::Value::Party("bob".into()), "seq" => 0i64}, &["bob"], &[]);
    let r = interp(own).run_commands(vec![p("bob")], Seed::ZERO, &[Command::Exercise {
        target: "t0".into(), code_ref: None, choice: "Malformed".into(), arg: fm!{"which" => 4i64}, interface: None }]).await;
    let m = reject_text(r);
    assert!(m.contains("Create of probes#Ticker is not authorized"), "{m}");
}

/// A nested exercise needs its controllers in the body's context too. Alice's counter
/// increments carol's, whose controller is carol.
#[tokio::test]
async fn a_nested_exercise_without_its_controllers_authority_is_rejected() {
    let mut own = InMemoryContracts::new();
    own.insert(fixture_package("counter"), "5#0", CodeRef::new("counter", "Counter"),
        fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => 0i64}, &["alice"], &[]);
    own.insert(fixture_package("counter"), "6#0", CodeRef::new("counter", "Counter"),
        fm!{"owner" => altcanton_model::Value::Party("carol".into()), "count" => 0i64}, &["carol"], &[]);
    let r = interp(own).run_commands(vec![p("alice")], Seed::ZERO, &[Command::Exercise {
        target: "5#0".into(), code_ref: None, choice: "IncrementOther".into(), arg: fm!{"other" => altcanton_model::Value::ContractId("6#0".into())}, interface: None }]).await;
    let m = reject_text(r);
    assert!(m.contains("Exercise of Increment on counter#Counter is not authorized"), "{m}");
}

/// Authority goes down one level and no further. Bob submits beside alice, so bob is in the
/// root context, and bob's counter still cannot be incremented from inside alice's body:
/// that body's context is its target's signatories and its actors, {alice}, and nothing
/// from above it. The same line keeps a grandparent's context from reaching a grandchild,
/// because a nested exercise passes its body's context and never its caller's.
#[tokio::test]
async fn a_submitters_authority_does_not_reach_a_nested_action() {
    let mut own = InMemoryContracts::new();
    own.insert(fixture_package("counter"), "5#0", CodeRef::new("counter", "Counter"),
        fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => 0i64}, &["alice"], &[]);
    own.insert(fixture_package("counter"), "6#0", CodeRef::new("counter", "Counter"),
        fm!{"owner" => altcanton_model::Value::Party("bob".into()), "count" => 0i64}, &["bob"], &[]);
    let r = interp(own).run_commands(vec![p("alice"), p("bob")], Seed::ZERO, &[Command::Exercise {
        target: "5#0".into(), code_ref: None, choice: "IncrementOther".into(), arg: fm!{"other" => altcanton_model::Value::ContractId("6#0".into())}, interface: None }]).await;
    let m = reject_text(r);
    assert!(m.contains("Exercise of Increment on counter#Counter is not authorized"), "{m}");
    assert!(m.contains("bob"), "the message names the missing party: {m}");
}

fn ious(other_owner: &str, other_observer: Option<&str>) -> InMemoryContracts {
    let mut own = InMemoryContracts::new();
    own.insert(fixture_package("iou"), "i0", CodeRef::new("iou", "Iou"),
        fm!{"owner" => altcanton_model::Value::Party("alice".into()), "amount" => 5i64}, &["alice"], &[]);
    let observers: Vec<&str> = other_observer.into_iter().collect();
    own.insert(fixture_package("iou"), "i1", CodeRef::new("iou", "Iou"),
        fm!{"owner" => altcanton_model::Value::Party(other_owner.into()), "amount" => 9i64}, &[other_owner], &observers);
    own
}

async fn fetch_and_flag(own: InMemoryContracts) -> Result<altcanton_model::transaction::Transaction, ExErr> {
    interp(own).run_commands(vec![p("alice")], Seed::ZERO, &[Command::Exercise {
        target: "i0".into(), code_ref: Some(CodeRef::new("iou", "Iou")),
        choice: "FetchAndFlag".into(), arg: fm!{"other" => altcanton_model::Value::ContractId("i1".into())}, interface: None }]).await
}

/// A body cannot read a contract none of whose stakeholders is in its context.
#[tokio::test]
async fn a_fetch_without_a_stakeholders_authority_is_rejected() {
    let m = reject_text(fetch_and_flag(ious("carol", None)).await);
    assert!(m.contains("Fetch of i1 is not authorized"), "{m}");
}

/// An observer's authority is enough, and the fetch records exactly the context's
/// stakeholders as its actors.
#[tokio::test]
async fn a_fetch_records_the_contexts_stakeholders_as_its_actors() {
    let tx = fetch_and_flag(ious("carol", Some("alice"))).await.unwrap();
    let Action::Exercise(ex) = &tx.roots[0] else { panic!("expected the exercise") };
    let Action::Fetch(f) = &ex.consequences[0] else { panic!("expected the fetch first") };
    assert_eq!(f.actors.to_vec(), vec![p("alice")]);
}

/// A root fetch's actors are the submitters who are stakeholders, whoever else submits.
#[tokio::test]
async fn a_root_fetch_records_only_the_submitters_who_are_stakeholders() {
    let tx = interp(ious("carol", None)).run_commands(vec![p("bob"), p("carol"), p("alice")], Seed::ZERO,
        &[Command::Fetch { target: "i1".into(), interface: None }]).await.unwrap();
    let Action::Fetch(f) = &tx.roots[0] else { panic!("expected the fetch") };
    assert_eq!(f.actors.to_vec(), vec![p("carol")]);
}

/// Several actors come out sorted, whatever order the context holds them in. Conformance
/// compares recorded and produced actors in order, and a store answers parties in the order
/// of its own edges, so one canonical order is what lets every participant agree.
#[tokio::test]
async fn a_fetchs_actors_are_sorted_whatever_the_contexts_order() {
    let tx = interp(ious("carol", Some("alice"))).run_commands(vec![p("carol"), p("bob"), p("alice")],
        Seed::ZERO, &[Command::Fetch { target: "i1".into(), interface: None }]).await.unwrap();
    let Action::Fetch(f) = &tx.roots[0] else { panic!("expected the fetch") };
    assert_eq!(f.actors.to_vec(), vec![p("alice"), p("carol")]);
}

/// Alice's `Ticker`, alice's counter `5#0` and carol's counter `6#0`, which `Swallow` fetches,
/// and alice's ticker `7#0` and carol's `8#0`, on which it exercises `Tick`.
fn swallow_ledger() -> InMemoryContracts {
    let mut own = InMemoryContracts::new();
    own.insert(fixture_package("probes"), "t0", CodeRef::new("probes", "Ticker"),
        fm!{"owner" => altcanton_model::Value::Party("alice".into()), "seq" => 0i64}, &["alice"], &[]);
    own.insert(fixture_package("counter"), "5#0", CodeRef::new("counter", "Counter"),
        fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => 0i64}, &["alice"], &[]);
    own.insert(fixture_package("counter"), "6#0", CodeRef::new("counter", "Counter"),
        fm!{"owner" => altcanton_model::Value::Party("carol".into()), "count" => 0i64}, &["carol"], &[]);
    for (id, owner) in [("7#0", "alice"), ("8#0", "carol")] {
        own.insert(fixture_package("probes"), id, CodeRef::new("probes", "Ticker"),
            fm!{"owner" => altcanton_model::Value::Party(owner.into()), "seq" => 0i64}, &[owner], &[]);
    }
    own
}

async fn swallow(other: &str, how: i64) -> Result<altcanton_model::transaction::Transaction, ExErr> {
    interp(swallow_ledger()).run_commands(vec![p("alice")], Seed::ZERO, &[Command::Exercise {
        target: "t0".into(), code_ref: None, choice: "Swallow".into(),
        arg: fm!{"other" => altcanton_model::Value::ContractId(other.into()), "how" => how}, interface: None }]).await
}

/// `Swallow` ignores what its `fetch` answers. An unauthorized fetch still aborts the
/// transaction, as Speedy's `FailedAuthorization` does, because the host traps rather than
/// handing the body an error it could step past.
#[tokio::test]
async fn a_body_cannot_swallow_an_unauthorized_fetch() {
    let m = reject_text(swallow("6#0", 0).await);
    assert!(m.contains("Fetch of 6#0 is not authorized"), "{m}");
}

/// The same for a nested exercise: carol's ticker needs carol to tick it.
#[tokio::test]
async fn a_body_cannot_swallow_an_unauthorized_exercise() {
    let m = reject_text(swallow("8#0", 1).await);
    assert!(m.contains("Exercise of Tick on probes#Ticker is not authorized"), "{m}");
}

/// The control for both: on alice's own counter and ticker each call is authorized, so
/// `Swallow` commits, with the fetch or the exercise in its consequences.
#[tokio::test]
async fn the_same_calls_with_the_authority_commit() {
    for (other, how) in [("5#0", 0), ("7#0", 1)] {
        let tx = swallow(other, how).await.unwrap_or_else(|e| panic!("how {how}: {e:?}"));
        let Action::Exercise(e) = &tx.roots[0] else { panic!("expected an exercise") };
        assert_eq!(e.consequences.len(), 1, "how {how}");
    }
}
