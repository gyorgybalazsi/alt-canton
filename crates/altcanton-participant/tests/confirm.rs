//! §9's eight checks over one delivered envelope, and the order they run in.
//!
//! Needs the WASM fixtures (`just build-contracts`): check 3 re-interprets every
//! view against the real `counter` guest, so a hand-built view could never pass
//! this file. It needs **no** SurrealDB server — the store here is a fake — but
//! the crate still runs at one thread, because `apply_loop.rs` starts one per
//! test.
//!
//! **Every fixture carries a subview.** A flat envelope cannot show whether the
//! verdict list matches what the mediator awaits, and cannot reach check 7's
//! per-view recomputation.

use altcanton_execution::testing::{fixture_package, fixture_source};
use altcanton_execution::interp::{Command, Interpreter};
use altcanton_execution::reader::InMemoryContracts;
use altcanton_model::{fm, CodeRef, ContractId, FieldMap, PartyId, Seed};
use altcanton_participant::confirm::{validate_envelope, Ordered};
use altcanton_testkit::FakeStore;
use altcanton_validation::testing::authentic;
use altcanton_validation::store::{ContractInfo, LedgerStore, StoreError};
use altcanton_validation::view::{Anchor, ContractIndex, CoreKind, Informee, InputContract, Role,
    View};
use altcanton_validation::{check_inclusion, decompose, envelope_for, informee_tree, root_hash, view_hash,
    view_hash_from_parts, AncestorStep, FieldHashes, Hash, LockRegistry, ReasonCode, TopView, ViewEnvelope};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::collections::BTreeSet;
use std::sync::Arc;

/// The domain a node runs when its configuration names none, which is every
/// node these tests start.
fn dom() -> altcanton_model::DomainId { altcanton_model::DomainId::default_domain() }

/// Anchored to the manifest rather than the working directory, as
/// `submission_events.rs` is and for the same reason: a bare relative path
/// breaks when the binary runs straight from `target/debug/deps/`.
const COUNTER_WASM: &str =
    concat!(env!("CARGO_MANIFEST_DIR"), "/../altcanton-execution/tests/fixtures/counter.wasm");

fn p(s: &str) -> PartyId { PartyId(s.into()) }
fn hosted(names: &[&str]) -> BTreeSet<PartyId> { names.iter().map(|n| p(n)).collect() }
fn counter_args(owner: &str, count: i64) -> FieldMap { fm!{"owner" => altcanton_model::Value::Party(owner.into()), "count" => count} }

fn interp() -> Interpreter {
    Interpreter::new(vec![("counter".into(), COUNTER_WASM.into())]).unwrap().with_ledger_time(LT)
}

fn input(owner: &str, count: i64) -> InputContract {
    input_signed(owner, count, &[owner])
}

/// A counter, under the id its own salt, creation time and fields derive (the ledger
/// time design, L4), so a recipient's input check accepts it.
fn input_signed(owner: &str, count: i64, sigs: &[&str]) -> InputContract {
    authentic(InputContract { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: fixture_package("counter"),
        contract_id: ContractId(String::new()),
        code_ref: CodeRef::new("counter", "Counter"),
        signatories: sigs.iter().map(|s| p(s)).collect(), observers: vec![],
        arguments: counter_args(owner, count),
    })
}

/// alice's counter 5#0, signed by `sigs`. Its id follows its signatories, so the
/// authorized fixture's 5#0 and the unauthorized one's are two contracts.
fn c5(sigs: &[&str]) -> String { input_signed("alice", 0, sigs).contract_id.0 }
/// bob's counter 6#0, which the inner exercise consumes.
fn c6() -> String { input("bob", 40).contract_id.0 }

/// Who signs alice's counter 5#0 in the authorized fixture: alice, and bob.
///
/// **Bob's signature is what authorizes the inner exercise.** Under Canton's
/// one-level rule (3d §19, point 20) the inner `Increment` on bob's counter
/// needs bob, and its context is 5#0's signatories plus the outer actor. With
/// alice alone that context is {alice}, and the transaction is unauthorized
/// whichever rule applies. Until 2026-11-30 this fixture used alice alone and
/// passed only because check 6 conceded a party the participant did not host.
///
/// `Counter`'s own `signatories` names the owner alone, so no create could
/// produce this 5#0. Nothing re-derives an exercise target's signatories, so
/// the fixture states them directly, the way a contract made by a
/// propose-accept workflow would carry them.
const SIGNS_5: &[&str] = &["alice", "bob"];

/// alice's counter 5#0 carries `IncrementOther` at bob's counter 6#0. The outer
/// exercise informs 5#0's signatories, alice and bob (see `SIGNS_5`); the inner
/// one and its create inform bob alone. The role maps differ, so the
/// transaction splits into one root view with one subview below it — two views,
/// produced by the interpreter rather than by hand, which is what lets check 3
/// pass on both of them.
///
/// Lifted from `altcanton-execution/tests/view_conformance.rs`, whose
/// `an_outer_view_conforms_and_reaches_its_subviews_inputs` and
/// `a_nested_core_reinterprets_with_no_ancestor` are what say check 3 accepts
/// each of the two.
async fn two_views() -> Vec<View> { two_views_signed(SIGNS_5).await }

/// The same transaction with 5#0 signed by alice alone, so the inner exercise
/// is **not** authorized. Check 6 is what rejects it.
async fn two_views_unauthorized() -> Vec<View> { two_views_signed(&["alice"]).await }

async fn two_views_signed(sigs_5: &[&str]) -> Vec<View> { two_views_signed_at(sigs_5, LT).await }

/// [`two_views_signed`], interpreted at `ledger_time`, so its creates are stamped with it.
async fn two_views_signed_at(sigs_5: &[&str], ledger_time: i64) -> Vec<View> {
    // The submitter's interpreter checks authorization as it goes (design 2026-12-04 A1),
    // so it would refuse to build the unauthorized fixture. It reads 5#0 signed by
    // SIGNS_5, and only the views declare `sigs_5`: an exercise node records no target
    // signatories, so the tree is the same either way.
    // No real create makes 5#0 signed by SIGNS_5: a counter's signatories export answers
    // its owner alone. A check that recomputes them would refuse this fixture.
    let mut own = InMemoryContracts::new();
    // Under the id the declared copy derives, so the views are authentic whichever
    // signatories they declare.
    let five = c5(sigs_5);
    own.insert(fixture_package("counter"), &five, CodeRef::new("counter", "Counter"), counter_args("alice", 0), SIGNS_5, &[]);
    own.insert(fixture_package("counter"), &c6(), CodeRef::new("counter", "Counter"), counter_args("bob", 40), &["bob"], &[]);
    let tx = interp().with_ledger_time(ledger_time).with_reader(Arc::new(own))
        .run_exercise_command(vec![p("alice")], Seed([7u8; 32]), &five, "IncrementOther",
            fm!{"other" => altcanton_model::Value::ContractId(c6())}).await.unwrap();
    let mut ix = ContractIndex::new();
    ix.insert(input_signed("alice", 0, sigs_5));
    ix.insert(input("bob", 40));
    decompose(&tx, &ix).unwrap()
}

/// Both input contracts, active. Check 8 needs them: `consumed_and_held` keeps
/// only what this participant holds, so a store that has never heard of 6#0
/// locks nothing and check 8 becomes vacuous.
fn sound_store() -> FakeStore {
    let mut s = FakeStore::new();
    s.insert_active(&c5(SIGNS_5), SIGNS_5, &[]);
    s.insert_active(&c6(), &["bob"], &[]);
    s
}

/// The envelope alice's participant receives. The outer view informs alice, so
/// `collect_tops` selects it whole — one top, an empty spine, and the subview
/// inside it.
async fn a_two_view_envelope() -> (ViewEnvelope, Interpreter, FakeStore) {
    let env = envelope_for(&two_views().await, &[p("alice")], LT, &hosted(&["alice"]));
    (env, interp(), sound_store())
}

/// The contract the inner view's exercise consumes.
fn the_consumed_contract() -> ContractId { ContractId(c6()) }

/// The only create in the fixture sits in the inner view's core, folded under
/// the exercise that produced it. A `panic` rather than a silent no-op, so a
/// change to the fixture's shape shows up here instead of as a test that stopped
/// testing anything.
fn corrupt_first_create_id(views: &mut [View]) {
    match &mut views[0].subviews[0].view.core[1].kind {
        CoreKind::Create(c) => c.contract_id = ContractId("not-derived-from-any-seed".into()),
        other => panic!("the fixture's inner core holds a create at index 1, not {other:?}"),
    }
}

/// A store that fails every lookup, from the first.
struct FailingStore;

impl LedgerStore for FailingStore {
    fn contract_info(&self, _id: &ContractId) -> Result<ContractInfo, StoreError> {
        Err(StoreError::Backend("the store is broken".into()))
    }
}

/// A store that answers `remaining` lookups and fails every one after that —
/// the store connection dropping partway through one envelope.
///
/// **It exists to break the store at a chosen depth rather than at the first
/// lookup.** Check 4 reads the store first, so `FailingStore` above can only
/// ever pin check 4; this one answers a measured number of lookups and fails
/// deeper in.
///
/// **The count chooses the lookup, and nothing else here does.** Before piece
/// 2a, measured over `a_two_view_envelope()` with a recording store, the five
/// reads were `5#0`, `6#0`, `6#0`, `5#0`, `6#0`: per-view check 4 once per top,
/// check 8 once, and the envelope-wide consistency check twice after the
/// per-top loop. **Piece 2a's domain check adds two reads**, and measured the
/// same way on 2026-09-26 the seven are `5#0`, `6#0`, `5#0`, `6#0`, `6#0`,
/// `5#0`, `6#0`. The last two are still the envelope-wide check. **D9's
/// inactive-input check (#364) adds an eighth**, `5#0`, the outer view's input whose
/// signatory alice is the confirming party hosted here; the inner view informs bob
/// alone, so it reads nothing for 6#0.
///
/// **Since issue #78 closed, no arm's assertion names a check.** All three of
/// those checks now answer with the same `StoreError::Backend`, so `new(2)` and
/// `new(6)` assert an identical value and neither one distinguishes a check.
/// What the arms still pin is that a failure at each depth stops the node, and
/// `new(7)` pins the total.
struct StoreThatBreaksAfter { remaining: AtomicUsize, sound: FakeStore }

impl StoreThatBreaksAfter {
    fn new(lookups: usize) -> Self {
        StoreThatBreaksAfter { remaining: AtomicUsize::new(lookups), sound: sound_store() }
    }
}

impl LedgerStore for StoreThatBreaksAfter {
    fn contract_info(&self, id: &ContractId) -> Result<ContractInfo, StoreError> {
        match self.remaining.load(Ordering::Relaxed) {
            0 => Err(StoreError::Backend("the store broke mid-envelope".into())),
            n => { self.remaining.store(n - 1, Ordering::Relaxed); self.sound.contract_info(id) }
        }
    }
}

fn code_of(v: &altcanton_participant::confirm::ViewVerdict) -> ReasonCode {
    v.outcome.as_ref().unwrap_err().code
}

// ---- the verdict list ----

/// Builds its tree from `env.tops` — the recipient's own tops — not from a
/// submitter-side transaction's roots. So this only checks that this crate's
/// walk (`views_in_order`) and `informee_tree`'s own walk (`push_view`) agree
/// with each other; it cannot catch a disagreement between a real submitter's
/// tree and a recipient holding a strict subset of it. PR B2 needs a test that
/// builds the tree from the transaction roots for a partial holder.
#[tokio::test]
async fn a_verdict_comes_back_for_every_view_the_informee_tree_names() {
    let (env, interp, store) = a_two_view_envelope().await;
    let tops: Vec<View> = env.tops.iter().map(|t| t.view.clone()).collect();
    let tree = informee_tree(&tops, &env.submitters, LT);
    let out = validate_envelope(&env, &dom(), &interp, &InMemoryContracts::new(), &hosted(&["alice"]), &LockRegistry::new(), &store, None, None).await
        .expect("the store is sound");
    let answered: Vec<Hash> = out.iter().map(|v| v.view_hash).collect();
    let awaited: Vec<Hash> = tree.views.iter().map(|v| v.view_hash).collect();
    assert_eq!(answered, awaited, "a view the mediator awaits has no verdict");
    // Without this the assertion above holds for a flat envelope too, and the
    // subview the whole decision turns on would go untested.
    assert_eq!(answered.len(), 2, "the fixture carries a subview");
}

/// A check 1 failure answers every view as well, and not one entry per top. The
/// mediator awaits a confirmation for each subview hash whichever way the
/// envelope goes, so a short list leaves those unanswered and settles the
/// transaction as a timeout.
#[tokio::test]
async fn a_check_one_failure_still_answers_every_view_the_mediator_awaits() {
    let (mut env, interp, store) = a_two_view_envelope().await;
    env.tops[0].view.threshold += 1;
    let out = validate_envelope(&env, &dom(), &interp, &InMemoryContracts::new(), &hosted(&["alice"]), &LockRegistry::new(), &store, None, None).await
        .expect("the store is sound");
    assert_eq!(out.len(), 2);
    assert!(out.iter().all(|v| v.outcome.as_ref().unwrap_err().code == ReasonCode::ViewHash));
}

// ---- one test per check ----

/// Check 1. The threshold is inside `informee_hash`, so raising it after the
/// envelope was built moves the view hash away from the root hash the envelope
/// declares.
///
/// **Check 7 would reject this view too**, because the raised threshold no
/// longer equals the confirmer count — measured by disabling check 1, which
/// leaves the envelope reporting `informees`. So the assertion says which of the
/// two answers first, not that check 1 is the only one that could.
#[tokio::test]
async fn a_tampered_view_fails_check_one_before_any_other() {
    let (mut env, interp, store) = a_two_view_envelope().await;
    env.tops[0].view.threshold += 1;
    let out = validate_envelope(&env, &dom(), &interp, &InMemoryContracts::new(), &hosted(&["alice"]), &LockRegistry::new(), &store, None, None).await
        .expect("the store is sound");
    assert_eq!(code_of(&out[0]), ReasonCode::ViewHash);
}

/// Check 2. The corruption happens before `envelope_for`, so every hash in the
/// envelope commits to it and check 1 passes. Check 3 would reject it too — the
/// point of the assertion is that check 2 answers first.
#[tokio::test]
async fn a_bad_contract_id_reports_contract_id() {
    let mut views = two_views().await;
    corrupt_first_create_id(&mut views);
    let env = envelope_for(&views, &[p("alice")], LT, &hosted(&["alice"]));
    let out = validate_envelope(&env, &dom(), &interp(), &InMemoryContracts::new(), &hosted(&["alice"]), &LockRegistry::new(),
        &sound_store(), None, None).await.expect("the store is sound");
    assert_eq!(code_of(&out[0]), ReasonCode::ContractId);
}

/// Check 3. The inner exercise is recorded as non-consuming; re-interpreting the
/// outer core runs the whole subtree and produces the consuming one it really
/// is. Check 2 never looks at an exercise, so this reaches conformance.
#[tokio::test]
async fn a_core_that_does_not_reinterpret_reports_conformance() {
    let mut views = two_views().await;
    match &mut views[0].subviews[0].view.core[0].kind {
        CoreKind::Exercise(ex) => ex.consuming = false,
        other => panic!("the fixture's inner core opens with an exercise, not {other:?}"),
    }
    let env = envelope_for(&views, &[p("alice")], LT, &hosted(&["alice"]));
    let out = validate_envelope(&env, &dom(), &interp(), &InMemoryContracts::new(), &hosted(&["alice"]), &LockRegistry::new(),
        &sound_store(), None, None).await.expect("the store is sound");
    assert_eq!(code_of(&out[0]), ReasonCode::Conformance);
}

/// This participant's own copies of both input contracts, as its store recorded them.
/// Issue #71's input check compares each declared input against these.
fn held_copies() -> InMemoryContracts {
    let mut own = InMemoryContracts::new();
    own.insert(fixture_package("counter"), &c5(SIGNS_5), CodeRef::new("counter", "Counter"),
        counter_args("alice", 0), SIGNS_5, &[]);
    own.insert(fixture_package("counter"), &c6(), CodeRef::new("counter", "Counter"),
        counter_args("bob", 40), &["bob"], &[]);
    own
}

/// The outer view's declared copy of 5#0, changed by `tamper`, at a participant holding
/// the real one. The change happens before `envelope_for`, so check 1 passes.
async fn verdict_on_a_tampered_input(tamper: impl Fn(&mut InputContract)) -> ReasonCode {
    let mut views = two_views().await;
    let declared = views[0].inputs.iter_mut().find(|c| c.contract_id.0 == c5(SIGNS_5))
        .expect("the outer view declares 5#0, the contract it exercises");
    tamper(declared);
    verdict_with_held(&views, &held_copies()).await
}

/// The outer view's verdict at a participant whose own copies are `held`.
async fn verdict_with_held(views: &[View], held: &InMemoryContracts) -> ReasonCode {
    let env = envelope_for(views, &[p("alice")], LT, &hosted(&["alice"]));
    let out = validate_envelope(&env, &dom(), &interp(), held,
        &hosted(&["alice"]), &LockRegistry::new(), &sound_store(), None, None).await
        .expect("the store is sound");
    code_of(&out[0])
}

/// Issue #71's attack, since T3: a view declaring 5#0 under another build, or with any
/// other field changed, declares a copy whose id no longer derives from its fields (the
/// ledger time design, L4). Every recipient refuses it as `contract_id`, whether or not
/// it holds 5#0, before #71's comparison runs. False signatories are the attack #71
/// names: every recipient recomputing informees from the declared copy would agree.
#[tokio::test]
async fn an_input_declaring_any_field_other_than_its_id_derives_reports_contract_id() {
    type Tamper = fn(&mut InputContract);
    let tamperings: [(&str, Tamper); 7] = [
        ("package", |c| c.package = altcanton_model::PackageId([8; 32])),
        ("code ref", |c| c.code_ref = CodeRef::new("counter", "Other")),
        ("arguments", |c| c.arguments = counter_args("alice", 1)),
        ("signatories", |c| c.signatories = vec![p("alice")]),
        ("observers", |c| c.observers = vec![p("carol")]),
        ("salt", |c| c.salt = altcanton_model::Salt([1; 32])),
        ("creation time", |c| c.created_at -= 1),
    ];
    for (field, tamper) in tamperings {
        let code = verdict_on_a_tampered_input(tamper).await;
        assert_eq!(code, ReasonCode::ContractId, "a false {field} was not refused");
        let mut views = two_views().await;
        tamper(views[0].inputs.iter_mut().find(|c| c.contract_id.0 == c5(SIGNS_5)).unwrap());
        assert_eq!(verdict_with_held(&views, &InMemoryContracts::new()).await, ReasonCode::ContractId,
            "a false {field} was not refused by a participant that does not hold 5#0");
    }
}

/// Issue #71's comparison still runs, after the id check: a participant whose own record
/// of 5#0 disagrees with an authentic declared copy refuses the view as `input_contract`
/// rather than trust the copy over its record. An honest store never reaches this, because
/// both copies derive the same id; a record written wrong, or a hash collision, would.
#[tokio::test]
async fn a_held_copy_that_disagrees_with_an_authentic_declared_one_reports_input_contract() {
    type Held = fn(&mut InMemoryContracts, &str);
    let disagreements: [(&str, Held); 7] = [
        ("package", |own, id| own.insert(altcanton_model::PackageId([8; 32]), id,
            CodeRef::new("counter", "Counter"), counter_args("alice", 0), SIGNS_5, &[])),
        ("code ref", |own, id| own.insert(fixture_package("counter"), id,
            CodeRef::new("counter", "Other"), counter_args("alice", 0), SIGNS_5, &[])),
        ("arguments", |own, id| own.insert(fixture_package("counter"), id,
            CodeRef::new("counter", "Counter"), counter_args("alice", 1), SIGNS_5, &[])),
        ("signatories", |own, id| own.insert(fixture_package("counter"), id,
            CodeRef::new("counter", "Counter"), counter_args("alice", 0), &["alice"], &[])),
        ("observers", |own, id| own.insert(fixture_package("counter"), id,
            CodeRef::new("counter", "Counter"), counter_args("alice", 0), SIGNS_5, &["carol"])),
        ("salt", |own, id| own.set_creation(id, altcanton_model::Salt([1; 32]), 0)),
        ("creation time", |own, id| own.set_creation(id, altcanton_model::Salt([0; 32]), 1)),
    ];
    for (field, disagree) in disagreements {
        let mut own = held_copies();
        disagree(&mut own, &c5(SIGNS_5));
        assert_eq!(verdict_with_held(&two_views().await, &own).await, ReasonCode::InputContract,
            "a held record with another {field} was not noticed");
    }
}

/// The honest envelope passes at a participant that holds both inputs, so the check
/// compares what the store recorded with what the submitter declared and finds them
/// equal. Without this the two tests above pass for a check that refuses everything.
#[tokio::test]
async fn inputs_matching_the_held_copies_pass() {
    let env = envelope_for(&two_views().await, &[p("alice")], LT, &hosted(&["alice"]));
    let out = validate_envelope(&env, &dom(), &interp(), &held_copies(),
        &hosted(&["alice"]), &LockRegistry::new(), &sound_store(), None, None).await
        .expect("the store is sound");
    assert!(out.iter().all(|v| v.outcome.is_ok()), "{out:?}");
}

/// An honest copy in the parent does not shadow a false one in a subview. The outer view
/// carries an honest copy of 6#0; the subview's own copy of 6#0 drops bob's signature for
/// carol's under the same id, so its declared informees leave bob out. Checks 6 and 7 read
/// the subview's own copy, so the input checks must too: the id check reads every copy,
/// duplicates included. Found by review of #229, for #71's comparison.
#[tokio::test]
async fn a_false_subview_copy_behind_an_honest_parent_copy_reports_contract_id() {
    let mut views = two_views().await;
    views[0].inputs.push(input("bob", 40));
    let sub = &mut views[0].subviews[0].view;
    let false_copy = sub.inputs.iter_mut().find(|c| c.contract_id.0 == c6())
        .expect("the subview declares 6#0, the contract it consumes");
    false_copy.signatories = vec![p("carol")];
    let env = envelope_for(&views, &[p("alice")], LT, &hosted(&["alice"]));
    let out = validate_envelope(&env, &dom(), &interp(), &held_copies(), &hosted(&["alice"]),
        &LockRegistry::new(), &sound_store(), None, None).await.expect("the store is sound");
    assert_eq!(code_of(&out[0]), ReasonCode::ContractId);
    assert_eq!(code_of(&out[1]), ReasonCode::ContractId);
}

/// L5's input check, end to end: both inputs were created at 0, so a request at ledger
/// time -1 reads contracts from its future, and every view of it is refused as
/// `input_from_the_future`. The control, at ledger time 0, passes: the time is what
/// decides, and a contract created at the request's own time is not from its future.
#[tokio::test]
async fn a_view_whose_inputs_were_created_after_its_ledger_time_is_refused() {
    for (lt, expected) in [(-1, Some(ReasonCode::InputFromTheFuture)), (0, None)] {
        let env = envelope_for(&two_views_signed_at(SIGNS_5, lt).await, &[p("alice")], lt, &hosted(&["alice"]));
        let out = validate_envelope(&env, &dom(), &interp().with_ledger_time(lt), &held_copies(),
            &hosted(&["alice"]), &LockRegistry::new(), &sound_store(), None, None).await
            .expect("the store is sound");
        let codes: Vec<_> = out.iter().map(|v| v.outcome.as_ref().err().map(|r| r.code)).collect();
        assert_eq!(codes, vec![expected; 2], "ledger time {lt}");
    }
}

/// A reader over this participant's store that fails every lookup.
struct FailingOwn;

#[async_trait::async_trait]
impl altcanton_execution::reader::ContractReader for FailingOwn {
    async fn resolve(&self, _: &ContractId)
        -> Result<altcanton_execution::reader::ResolvedContract, altcanton_execution::reader::ReadError>
    {
        Err(altcanton_execution::reader::ReadError::Backend("own copies unreachable".into()))
    }
}

/// A store failure under the input check is no verdict on the view, so it stops the node
/// (§19 point 18) rather than rejecting a view that may be valid.
#[tokio::test]
async fn a_store_failure_under_the_input_check_stops_the_node() {
    let env = envelope_for(&two_views().await, &[p("alice")], LT, &hosted(&["alice"]));
    let r = validate_envelope(&env, &dom(), &interp(), &FailingOwn, &hosted(&["alice"]),
        &LockRegistry::new(), &sound_store(), None, None).await;
    assert!(matches!(&r, Err(StoreError::Backend(m)) if m.contains("own copies unreachable")), "{r:?}");
}

/// A store returns a contract's parties in its own edge order, so the input check
/// compares party sets. A held copy listing 5#0's signatories the other way round is
/// the same contract.
#[tokio::test]
async fn an_input_whose_parties_the_store_lists_in_another_order_passes() {
    let mut own = held_copies();
    own.insert(fixture_package("counter"), &c5(SIGNS_5), CodeRef::new("counter", "Counter"),
        counter_args("alice", 0), &["bob", "alice"], &[]);
    let env = envelope_for(&two_views().await, &[p("alice")], LT, &hosted(&["alice"]));
    let out = validate_envelope(&env, &dom(), &interp(), &own,
        &hosted(&["alice"]), &LockRegistry::new(), &sound_store(), None, None).await
        .expect("the store is sound");
    assert!(out.iter().all(|v| v.outcome.is_ok()), "{out:?}");
}

/// Check 4, against this participant's own store: 6#0 is one it holds, and holds
/// archived. Lifted from `view_checks.rs`'s
/// `a_view_consuming_an_archived_contract_is_rejected_by_check_four`.
#[tokio::test]
async fn a_view_consuming_an_archived_contract_reports_consistency() {
    let (env, interp, mut store) = a_two_view_envelope().await;
    store.archive(&c6());
    let out = validate_envelope(&env, &dom(), &interp, &InMemoryContracts::new(), &hosted(&["alice"]), &LockRegistry::new(), &store, None, None).await
        .expect("the store is sound");
    assert_eq!(code_of(&out[0]), ReasonCode::Consistency);
}

/// Check 5, at a root view. The root exercise's actor is alice and the envelope
/// declares mallory as its only submitter, so the base case fails. Lifted from
/// `view_checks.rs`'s
/// `a_root_action_whose_actor_is_not_a_submitter_is_rejected_by_check_five`.
///
/// Only check 5 rejects this envelope. Check 6 judges the edges inside the
/// subtree, and alice's exercise of her own counter is internally authorized,
/// so the root's own action against the submitters is check 5's alone.
#[tokio::test]
async fn a_root_action_whose_actor_is_not_a_submitter_reports_root_authorization() {
    let env = envelope_for(&two_views().await, &[p("mallory")], LT, &hosted(&["alice"]));
    let out = validate_envelope(&env, &dom(), &interp(), &InMemoryContracts::new(), &hosted(&["alice"]), &LockRegistry::new(),
        &sound_store(), None, None).await.expect("the store is sound");
    assert_eq!(code_of(&out[0]), ReasonCode::RootAuthorization);
    assert!(out.iter().all(|v| !v.blocking), "check 5 alone does not block (H9)");
}

/// #260, R3: a top that fails only check 5 may still be written (H9), so it keeps the
/// results its check 3 produced, which the write stores on its exercises.
#[tokio::test]
async fn a_top_rejected_only_at_check_five_keeps_its_exercise_results() {
    let env = envelope_for(&two_views().await, &[p("mallory")], LT, &hosted(&["alice"]));
    let (out, results) = altcanton_participant::confirm::validate_envelope_with_results(&env, &dom(), &interp(),
        &InMemoryContracts::new(), &hosted(&["alice"]), &LockRegistry::new(), &sound_store(), None, None).await
        .expect("the store is sound");
    assert_eq!(code_of(&out[0]), ReasonCode::RootAuthorization);
    assert!(results[0].first().is_some_and(Option::is_some), "the root exercise's result: {results:?}");
}

/// The other side of check 5's guard. Addressed to bob, the inner view is the
/// top and its spine is not empty, so §9's base case does not apply to it: its
/// actor bob is not a submitter, and check 5 would reject it if it ran.
///
/// What answers instead is check 6's gap rule. Over the unauthorized fixture
/// bob is not in the outer exercise's context, so bob confirms nothing above the
/// inner view and bob's participant receives it as a top below the root. It
/// hosts bob, a required authorizer of that top's action, so the authorization
/// chain has a gap. (Over the authorized fixture bob signs 5#0 and receives the
/// root view instead.)
#[tokio::test]
async fn a_non_root_top_view_skips_check_five() {
    let env = envelope_for(&two_views_unauthorized().await, &[p("alice")], LT, &hosted(&["bob"]));
    assert!(!env.tops[0].spine.is_empty(), "the inner view is addressed with a spine");
    let out = validate_envelope(&env, &dom(), &interp(), &InMemoryContracts::new(), &hosted(&["bob"]), &LockRegistry::new(),
        &sound_store(), None, None).await.expect("the store is sound");
    assert_eq!(code_of(&out[0]), ReasonCode::Grounding);
}

/// Issue #92: a submitter that fabricates a parent above a real root view switches check 5
/// off, and check 6's gap rule is what still rejects the action at its authorizer's host.
///
/// mallory submits alice's `IncrementOther` on 5#0, which needs alice, its actor. Sent
/// honestly, the exercise is a root view, so check 5 rejects it at every recipient: at
/// alice's host and at bob's, who signs 5#0 and so is an informee, but who is not
/// required to authorize the exercise.
///
/// mallory then wraps the root view in one invented ancestor step. The step's four field
/// hashes are mallory's choice, and its one subview hash is the real view's. (End to end,
/// the mediator recomputes the step's informees hash, so mallory would make it a real one
/// over her own party. No recipient can tell, which is why the test leaves it arbitrary.) The root view
/// hashes and the root hash are recomputed from it, so check 1 passes: every value it
/// compares is mallory's. The real view now arrives with a non-empty spine, which tells
/// every recipient that it is not a root, and check 5 does not run on it anywhere.
///
/// - **bob's host approves.** It hosts no required authorizer of the top's action, so
///   the gap rule passes, and nothing else it can see is wrong.
/// - **alice's host rejects with `Grounding`.** It hosts alice, whom the action needs,
///   and was not sent the parent that would authorize her.
///
/// alice is a confirming party of the view, which the test asserts, so her host's
/// rejection fails the transaction unless enough of her hosts approve (piece 6's
/// threshold, under which check 6 is overrulable). This is Canton's position: `TransactionViewTree.isTopLevel` reads the
/// view's position in the tree the submitter built, and `AuthorizationValidator` covers
/// a view that is not top-level with `checkAuthorizersAreNotHosted` alone. §18.3 records
/// it, and §19's point 21 records the choice.
#[tokio::test]
async fn a_fabricated_parent_switches_check_five_off_and_check_six_rejects_at_the_authorizers_host() {
    let views = two_views().await;
    let real_root = views[0].clone();
    let mallory = [p("mallory")];
    assert!(real_root.informees.iter().any(|i| i.party == p("alice") && i.role == Role::Confirming),
        "alice confirms the root view, so her host's answer counts");
    assert!(real_root.informees.iter().any(|i| i.party == p("bob")),
        "bob is an informee of the root view, so his host is sent it");

    // The control: the same view sent honestly as a root, which check 5 rejects at
    // both hosts. Without it the assertions below could pass for another reason.
    for host in ["alice", "bob"] {
        let env = envelope_for(&views, &mallory, LT, &hosted(&[host]));
        assert!(env.tops[0].spine.is_empty(), "sent honestly to {host}, the view is a root");
        let out = validate_envelope(&env, &dom(), &interp(), &InMemoryContracts::new(), &hosted(&[host]),
            &LockRegistry::new(), &sound_store(), None, None).await.expect("the store is sound");
        assert_eq!(code_of(&out[0]), ReasonCode::RootAuthorization, "honest root at {host}'s host");
    }

    let fake = AncestorStep {
        fields: FieldHashes { core: Hash([0xc0; 32]), inputs: Hash([0x11; 32]),
            informees: Hash([0x1f; 32]), anchors: Hash([0xa0; 32]) },
        subview_hashes: vec![view_hash(&real_root)],
    };
    let fake_root = view_hash_from_parts(&fake.fields, &fake.subview_hashes);
    let fabricated = ViewEnvelope {
        root_hash: root_hash(&[fake_root], &mallory, LT),
        submitters: mallory.to_vec(),
        root_view_hashes: vec![fake_root],
        ledger_time: LT,
        tops: vec![TopView { spine: vec![fake], view: real_root }],
        request_signature: altcanton_model::Signature::unsigned(),
        party_signatures: vec![],
    };
    check_inclusion(&fabricated).expect("check 1 compares only values mallory chose");

    let at = |host: &'static str| {
        let env = fabricated.clone();
        async move {
            validate_envelope(&env, &dom(), &interp(), &InMemoryContracts::new(), &hosted(&[host]),
                &LockRegistry::new(), &sound_store(), None, None).await.expect("the store is sound")
        }
    };

    let bob = at("bob").await;
    assert_eq!(bob.len(), 2, "the root view and its subview");
    assert!(bob.iter().all(|v| v.outcome.is_ok()),
        "with check 5 switched off, bob's host finds nothing wrong: {bob:?}");

    let alice = at("alice").await;
    assert_eq!(alice.len(), 2, "the root view and its subview");
    for v in &alice {
        assert_eq!(code_of(v), ReasonCode::Grounding, "check 6's gap rule, at the host of the actor");
    }
}

/// An internally unauthorized subtree fails conformance before check 6 reads it.
/// Over the unauthorized fixture bob actors the inner exercise, and the outer
/// exercise's context is {alice}. Alice's participant holds both views, so it
/// re-runs the outer core with its recorded actors as the root context, and the
/// interpreter refuses the inner exercise as it goes, as Canton's
/// `ModelConformanceChecker.reInterpret` does through Speedy's
/// `beginExercises` (design 2026-12-04 A1). Before that design check 6's
/// internal half answered here with `Grounding`. That half is gone, so these
/// two cases are its cases, judged by conformance alone:
///
/// - **hosting alice and bob**, the participant of both parties;
/// - **hosting alice alone**: the edge is wrong for bob, whom this participant
///   does not host, and it still rejects, because it holds both views.
///
/// Conformance never reads the envelope's submitters: a top re-runs under its
/// own recorded authorizers. So no case here varies them, and the guard that a
/// submitter's authority stops at the root actions is
/// `authorization_as_it_goes.rs`'s `a_submitters_authority_does_not_reach_a_nested_action`.
#[tokio::test]
async fn an_internally_unauthorized_subtree_fails_conformance() {
    let store = unauthorized_store();
    let cases: [&[&str]; 2] = [&["alice", "bob"], &["alice"]];
    for parties in cases {
        let env = envelope_for(&two_views_unauthorized().await, &[p("alice")], LT, &hosted(&["alice"]));
        let out = validate_envelope(&env, &dom(), &interp(), &InMemoryContracts::new(), &hosted(parties), &LockRegistry::new(),
            &store, None, None).await.expect("the store is sound");
        assert_eq!(code_of(&out[0]), ReasonCode::Conformance, "hosting {parties:?}");
        // Piece 6, H9: a conformance failure blocks, so an outvoted host never
        // writes a top it could not re-run.
        assert!(out[0].blocking, "hosting {parties:?}");
    }
}

/// `sound_store`, with 5#0 signed by alice alone, to match the unauthorized
/// fixture's input contract.
fn unauthorized_store() -> FakeStore {
    let mut s = FakeStore::new();
    s.insert_active(&c5(&["alice"]), &["alice"], &[]);
    s.insert_active(&c6(), &["bob"], &[]);
    s
}

/// Check 7, and deliberately on a *subview*: that is the call the per-view walk
/// adds, since `check_view_informees` does not recurse. The extra informee goes
/// in before `envelope_for`, so the envelope's hashes commit to it and check 1
/// passes.
#[tokio::test]
async fn a_subview_declaring_a_wrong_informee_set_fails_that_subview_alone() {
    let mut views = two_views().await;
    views[0].subviews[0].view.informees.push(
        Informee { party: p("mallory"), role: Role::Confirming });
    let env = envelope_for(&views, &[p("alice")], LT, &hosted(&["alice"]));
    let out = validate_envelope(&env, &dom(), &interp(), &InMemoryContracts::new(), &hosted(&["alice"]), &LockRegistry::new(),
        &sound_store(), None, None).await.expect("the store is sound");
    assert_eq!(code_of(&out[1]), ReasonCode::Informees);
    assert!(out[0].outcome.is_ok(), "the parent view is not at fault");
}

/// Check 8, and not check 4: the store holds 6#0 active, so consistency passes
/// on the very view the lock registry rejects.
#[tokio::test]
async fn a_locked_contract_reports_conflict_and_not_consistency() {
    let (env, interp, store) = a_two_view_envelope().await;
    let mut locks = LockRegistry::new();
    locks.take(Hash([9; 32]), &dom(), vec![the_consumed_contract()]).expect("a fresh registry");
    let out = validate_envelope(&env, &dom(), &interp, &InMemoryContracts::new(), &hosted(&["alice"]), &locks, &store, None, None).await
        .expect("the store is sound");
    assert_eq!(code_of(&out[0]), ReasonCode::Conflict);
}

/// Piece 4, N7. The ordered item declared no nullifier for the held contract the
/// view consumes, so the order-time lock set never saw the consume.
#[tokio::test]
async fn an_undeclared_consume_reports_undeclared_consumption() {
    let (env, interp, store) = a_two_view_envelope().await;
    let out = validate_envelope(&env, &dom(), &interp, &InMemoryContracts::new(), &hosted(&["alice"]), &LockRegistry::new(),
        &store, Some(&[Hash([1; 32])]), None).await.expect("the store is sound");
    assert_eq!(code_of(&out[0]), ReasonCode::UndeclaredConsumption);
}

/// The same envelope, with the consume declared, passes. Without this the test
/// above would hold for a check that rejected every list.
#[tokio::test]
async fn a_declared_consume_passes_the_coverage_check() {
    let (env, interp, store) = a_two_view_envelope().await;
    let declared = [altcanton_validation::nullifier(&dom(), &the_consumed_contract(), 0)];
    let out = validate_envelope(&env, &dom(), &interp, &InMemoryContracts::new(), &hosted(&["alice"]), &LockRegistry::new(),
        &store, Some(&declared), None).await.expect("the store is sound");
    assert!(out.iter().all(|v| v.outcome.is_ok()), "{out:?}");
}

/// §19 point 12's own code, at the only site that reaches it. A core action
/// anchored to itself makes `View::subtree` fail, and `whole_subtree_checks`
/// runs that reassembly before check 2, so the answer is `reassembly` and not
/// `contract_id` or `conformance` — neither of which ran.
///
/// The anchor goes in before `envelope_for`, so every hash commits to it and
/// check 1 passes. `grounding.rs`'s own tests already assert `Reassembly` at
/// check 6's arm; this file's site had nothing: swapping it to `Conformance`
/// left every other test here green.
#[tokio::test]
async fn a_view_that_does_not_reassemble_reports_reassembly() {
    let mut views = two_views().await;
    views[0].core[0].parent = Some(Anchor { core_index: 0, position: 0 });
    let env = envelope_for(&views, &[p("alice")], LT, &hosted(&["alice"]));
    let out = validate_envelope(&env, &dom(), &interp(), &InMemoryContracts::new(), &hosted(&["alice"]), &LockRegistry::new(),
        &sound_store(), None, None).await.expect("the store is sound");
    assert_eq!(code_of(&out[0]), ReasonCode::Reassembly);
}

// ---- the whole envelope, and the order ----

#[tokio::test]
async fn a_whole_valid_envelope_passes_every_check() {
    let (env, interp, store) = a_two_view_envelope().await;
    let out = validate_envelope(&env, &dom(), &interp, &InMemoryContracts::new(), &hosted(&["alice"]), &LockRegistry::new(), &store, None, None).await
        .expect("the store is sound");
    assert!(out.iter().all(|v| v.outcome.is_ok()), "{out:?}");
}

/// **The gate on check 6.** A top that fails check 7 is not judged by check 6.
/// Addressed to bob over the unauthorized fixture, the inner view is a top below
/// the root, and check 6's gap rule rejects it, as
/// `a_non_root_top_view_skips_check_five` shows. Declaring an informee its content
/// never produces makes the same top fail check 7 as well, and check 7 answers.
///
/// Until 2026-12-04 this test rode on check 6's internal half, over alice's
/// envelope. The interpreter now refuses that subtree at conformance first
/// (`an_internally_unauthorized_subtree_fails_conformance`), so the gap rule is
/// the half of check 6 that still meets the gate.
///
/// **What the gate costs, stated rather than hidden.** The top really is
/// ungrounded, and this envelope reports only its informee fault. One rejection
/// settles a verdict, so the loss is diagnosis.
///
/// **This top has one view, so the test no longer isolates the gate.** Delete
/// `passing &&` in `confirm.rs` and it stays green: check 6 runs, and the
/// `is_ok()` guard beside it keeps check 7's answer. The old fixture failed
/// that way because its top held a passing parent beside a failing child.
/// Isolating the gate again needs a top of two views below the root, where
/// the gap rule rejects the top and only the child fails check 7, and no
/// fixture builds three levels yet. A named accept, recorded in the PR that
/// moved this test.
#[tokio::test]
async fn a_top_failing_check_seven_does_not_run_check_six() {
    let mut views = two_views_unauthorized().await;
    views[0].subviews[0].view.informees.push(
        Informee { party: p("mallory"), role: Role::Confirming });
    let env = envelope_for(&views, &[p("alice")], LT, &hosted(&["bob"]));
    assert!(!env.tops[0].spine.is_empty(), "the inner view is addressed with a spine");
    let out = validate_envelope(&env, &dom(), &interp(), &InMemoryContracts::new(), &hosted(&["bob"]), &LockRegistry::new(),
        &sound_store(), None, None).await.expect("the store is sound");
    assert_eq!(code_of(&out[0]), ReasonCode::Informees);

    // The control. The same participant, the same fixture, with the informee
    // list left alone: check 7 passes, the gate opens, and check 6 answers.
    // Without this the assertion above holds for a check 6 that never fires at
    // all, and the gate would be indistinguishable from deleting the check.
    let sound = envelope_for(&two_views_unauthorized().await, &[p("alice")], LT, &hosted(&["bob"]));
    let out = validate_envelope(&sound, &dom(), &interp(), &InMemoryContracts::new(), &hosted(&["bob"]),
        &LockRegistry::new(), &sound_store(), None, None).await.expect("the store is sound");
    assert_eq!(code_of(&out[0]), ReasonCode::Grounding);
}

/// **Two tops of one envelope, and the same contract consumed by both.** alice
/// owns 5#0 and this transaction exercises the consuming `Increment` on it
/// twice, as two root actions. `decompose` gives two root views, alice informs
/// both, so `collect_tops` selects two tops with empty spines.
///
/// **Every per-view check passes on it.** Check 4 judges one top's subtree at a
/// time and this participant's store says 5#0 is active for each. Check 5 passes
/// because alice actors both roots and submits. Check 8 exempts the envelope's
/// own root hash. Only the envelope-wide reading of check 4 sees 5#0 consumed
/// twice.
///
/// The control below is the same shape over two different contracts. Without it
/// this test passes for a check that rejects every two-top envelope, which is
/// the opposite of what it is for.
#[tokio::test]
async fn two_tops_consuming_one_contract_report_consistency() {
    let (env, store) = two_tops_consuming(&["5#0", "5#0"]).await;
    let out = validate_envelope(&env, &dom(), &interp(), &InMemoryContracts::new(), &hosted(&["alice"]), &LockRegistry::new(), &store, None, None).await
        .expect("the store is sound");
    assert_eq!(out.len(), 2, "the fixture carries two tops");
    assert!(out.iter().all(|v| code_of(v) == ReasonCode::Consistency), "{out:?}");

    let (env, store) = two_tops_consuming(&["5#0", "6#0"]).await;
    let out = validate_envelope(&env, &dom(), &interp(), &InMemoryContracts::new(), &hosted(&["alice"]), &LockRegistry::new(), &store, None, None).await
        .expect("the store is sound");
    assert_eq!(out.len(), 2, "the control carries two tops too");
    assert!(out.iter().all(|v| v.outcome.is_ok()), "{out:?}");
}

/// One transaction whose roots are a consuming `Increment` on each named
/// contract. Both are alice's, so both root views inform her and both arrive as
/// tops.
async fn two_tops_consuming(targets: &[&str]) -> (ViewEnvelope, FakeStore) {
    // alice's two counters, 5#0 at 0 and 6#0 at 7, named by their fixture names.
    let (five, six) = (input("alice", 0).contract_id.0, input("alice", 7).contract_id.0);
    let id_of = |t: &str| match t { "5#0" => five.clone(), "6#0" => six.clone(), other => panic!("no counter {other}") };
    let mut own = InMemoryContracts::new();
    own.insert(fixture_package("counter"), &five, CodeRef::new("counter", "Counter"), counter_args("alice", 0), &["alice"], &[]);
    own.insert(fixture_package("counter"), &six, CodeRef::new("counter", "Counter"), counter_args("alice", 7), &["alice"], &[]);
    let commands: Vec<Command> = targets.iter().map(|t| Command::Exercise {
        target: id_of(t), code_ref: None, choice: "Increment".into(), arg: fm!{},
        interface: None,
    }).collect();
    let tx = interp().with_reader(Arc::new(own))
        .run_commands(vec![p("alice")], Seed([11u8; 32]), &commands).await.unwrap();
    let mut ix = ContractIndex::new();
    ix.insert(input("alice", 0));
    ix.insert(input("alice", 7));
    let views = decompose(&tx, &ix).unwrap();
    let env = envelope_for(&views, &[p("alice")], LT, &hosted(&["alice"]));
    let mut store = FakeStore::new();
    store.insert_active(&five, &["alice"], &[]);
    store.insert_active(&six, &["alice"], &[]);
    (env, store)
}

// ---- a broken store ----

/// §19's eighth point, on the path where it holds. Check 4 reads 5#0 and 6#0 and
/// check 8 reads 6#0 again, so a store that answers two lookups and then breaks
/// fails inside check 8, which propagates.
///
/// The control is the second half: eight lookups is exactly what the whole
/// envelope needs, so the same store answers every one of them and no view is
/// rejected. Without it the `2` is a magic number, and a change in how often a
/// check reads the store would move this test to a different check in silence.
///
/// **Both numbers were measured, not reasoned.** The count rose from three to
/// five when the envelope-wide consistency check landed, and from five to seven
/// when piece 2a's domain check did, and from seven to eight when D9's inactive-input
/// check did (#364): it reads 5#0 once, for alice, the one confirming party this
/// participant hosts. This test caught all three. Breaking after seven lands inside
/// that last check, which stops the node like every other check — the third arm
/// below pins it.
#[tokio::test]
async fn a_store_failure_after_check_four_leaves_as_a_store_error_and_settles_no_view() {
    let (env, interp, _) = a_two_view_envelope().await;
    let err = validate_envelope(&env, &dom(), &interp, &InMemoryContracts::new(), &hosted(&["alice"]), &LockRegistry::new(),
        &StoreThatBreaksAfter::new(2), None, None).await.expect_err("a broken store stops the node");
    assert!(matches!(err, StoreError::Backend(ref m) if m == "the store broke mid-envelope"),
        "got {err:?}");

    let out = validate_envelope(&env, &dom(), &interp, &InMemoryContracts::new(), &hosted(&["alice"]), &LockRegistry::new(),
        &StoreThatBreaksAfter::new(8), None, None).await.expect("eight lookups is the whole envelope");
    assert!(out.iter().all(|v| v.outcome.is_ok()), "{out:?}");

    // Seven is one short, and it pins the eight above: without this, deleting a
    // whole check would leave `new(8)` passing and the control would measure
    // nothing. It fails on the eighth read, which is D9's read of 5#0, per the
    // read order measured on `StoreThatBreaksAfter`. Per-view check 4 is pinned
    // by `FailingStore` in the test below, not here.
    let err = validate_envelope(&env, &dom(), &interp, &InMemoryContracts::new(), &hosted(&["alice"]), &LockRegistry::new(),
        &StoreThatBreaksAfter::new(7), None, None).await.expect_err("the inactive-input check stops the node too");
    assert!(matches!(err, StoreError::Backend(ref m) if m == "the store broke mid-envelope"),
        "got {err:?}");
}

/// **The last quarter of §19's eighth point, closed by issue #78.** Check 4 runs
/// first and reads the raw store, so a store broken from the very first lookup
/// is the likeliest failure of all — and it used to answer `consistency` for
/// every view. Nothing about the transaction is wrong; the node cannot do its
/// job, and an operator reading that verdict hunts a conflict that never
/// happened.
///
/// This is the case `LayeredStore` cannot mask: checks 6 and 7 often read a
/// view's own declared inputs and never reach the store at all, which is why the
/// first-lookup failure is the one worth pinning.
#[tokio::test]
async fn a_store_that_fails_from_the_first_lookup_stops_the_node() {
    let (env, interp, _) = a_two_view_envelope().await;
    let err = validate_envelope(&env, &dom(), &interp, &InMemoryContracts::new(), &hosted(&["alice"]), &LockRegistry::new(),
        &FailingStore, None, None).await.expect_err("a broken store stops the node");
    assert!(matches!(err, StoreError::Backend(ref m) if m == "the store is broken"), "got {err:?}");
}

/// Code identity C5's topology: alice on p1 and bob on p2, each vetting the modules named.
fn vetting_topology(p1: &[&str], p2: &[&str]) -> altcanton_model::Topology {
    let mut t = altcanton_model::Topology::from_pairs([(p("alice"), "p1".to_string()), (p("bob"), "p2".to_string())]);
    for (node, modules) in [("p1", p1), ("p2", p2)] {
        for m in modules { t = t.with_vetting(node, m, fixture_package(m), altcanton_execution::testing::fixture_version(m), fixture_source(m)); }
    }
    t
}

/// Every view's rejection code on the two-view envelope, `None` for an approval, judged
/// against `topology` at sequence 3.
async fn verdicts_under(topology: &altcanton_model::Topology, interp: &Interpreter) -> Vec<Option<ReasonCode>> {
    let env = envelope_for(&two_views().await, &[p("alice")], LT, &hosted(&["alice"]));
    let out = validate_envelope(&env, &dom(), interp, &InMemoryContracts::new(), &hosted(&["alice"]),
        &LockRegistry::new(), &sound_store(), None, Some(Ordered { topology, sequence: 3, record_time: LT })).await.expect("the store is sound");
    assert_eq!(out.len(), 2, "two views, two verdicts");
    out.iter().map(|v| v.outcome.as_ref().err().map(|r| r.code)).collect()
}

/// Code identity C5. When both informees' hosts vet the counter, the vetting check
/// passes and every view is approved, as without it.
#[tokio::test]
async fn a_view_every_informee_host_vetted_passes_the_vetting_check() {
    assert_eq!(verdicts_under(&vetting_topology(&["counter"], &["counter"]), &interp()).await, vec![None; 2]);
}

/// Bob is an informee of both views, and his host p2 vets no build of the counter, so
/// every view of the top is rejected as `unvetted_package`, naming p2 and bob.
#[tokio::test]
async fn a_package_an_informees_host_never_vetted_reports_unvetted_package() {
    let t = vetting_topology(&["counter"], &["token"]);
    assert_eq!(verdicts_under(&t, &interp()).await, vec![Some(ReasonCode::UnvettedPackage); 2]);
    let env = envelope_for(&two_views().await, &[p("alice")], LT, &hosted(&["alice"]));
    let out = validate_envelope(&env, &dom(), &interp(), &InMemoryContracts::new(), &hosted(&["alice"]),
        &LockRegistry::new(), &sound_store(), None, Some(Ordered { topology: &t, sequence: 3, record_time: LT })).await.unwrap();
    let detail = &out[0].outcome.as_ref().unwrap_err().detail;
    assert!(detail.contains("participant p2") && detail.contains("informee bob")
        && detail.contains(&fixture_package("counter").to_hex()), "{detail}");
    // Alice's host alone unvetted rejects too: she is the outer view's informee.
    let t = vetting_topology(&[], &["counter"]);
    assert_eq!(verdicts_under(&t, &interp()).await, vec![Some(ReasonCode::UnvettedPackage); 2]);
}

/// Piece 6: every host of a multi-host informee receives the view, an observer included,
/// so each must vet the package. Bob on p2 and p3 with only p2 vetting the counter is
/// rejected, naming p3; with p3's vetting added, every view passes.
#[tokio::test]
async fn every_host_of_a_multi_host_informee_must_vet_the_package() {
    use altcanton_model::topology::{Mapping, Permission};
    let bob_on = |hosts: &[(&str, Permission)]| Mapping::Hosting { party: p("bob"), threshold: 1,
        hosts: hosts.iter().map(|(h, perm)| (h.to_string(), *perm)).collect() };
    let topology = |p3_vets: bool| {
        let mut t = altcanton_model::Topology::from_hostings([
            Mapping::single_host(p("alice"), "p1"),
            bob_on(&[("p2", Permission::Confirmation), ("p3", Permission::Observation)])]);
        t = t.with_vetting("p1", "counter", fixture_package("counter"), altcanton_execution::testing::fixture_version("counter"), fixture_source("counter"))
            .with_vetting("p2", "counter", fixture_package("counter"), altcanton_execution::testing::fixture_version("counter"), fixture_source("counter"));
        if p3_vets { t = t.with_vetting("p3", "counter", fixture_package("counter"), altcanton_execution::testing::fixture_version("counter"), fixture_source("counter")); }
        t
    };
    let t = topology(false);
    assert_eq!(verdicts_under(&t, &interp()).await, vec![Some(ReasonCode::UnvettedPackage); 2]);
    let env = envelope_for(&two_views().await, &[p("alice")], LT, &hosted(&["alice"]));
    let out = validate_envelope(&env, &dom(), &interp(), &InMemoryContracts::new(), &hosted(&["alice"]),
        &LockRegistry::new(), &sound_store(), None, Some(Ordered { topology: &t, sequence: 3, record_time: LT })).await.unwrap();
    let detail = &out[0].outcome.as_ref().unwrap_err().detail;
    assert!(detail.contains("participant p3") && detail.contains("informee bob"), "{detail}");
    assert_eq!(verdicts_under(&topology(true), &interp()).await, vec![None; 2]);
}

/// A vetting is judged at the request's sequence. One ordered at 3 takes effect from 4, so
/// a request at 3 is still rejected, and one at 4 passes.
#[tokio::test]
async fn a_vetting_counts_only_from_the_sequence_after_its_own() {
    use altcanton_model::topology::{Mapping, Op, TopologyTransaction};
    let mut t = altcanton_validation::testing::keyed(vetting_topology(&["counter"], &[]));
    t.fold(3, TopologyTransaction { op: Op::Replace, serial: 1, mapping: Mapping::VettedPackage {
        participant: "p2".into(), module: "counter".into(), package: fixture_package("counter"),
        version: altcanton_execution::testing::fixture_version("counter"), source: fixture_source("counter") } }).unwrap();
    let env = envelope_for(&two_views().await, &[p("alice")], LT, &hosted(&["alice"]));
    for (seq, approved) in [(3, false), (4, true)] {
        let out = validate_envelope(&env, &dom(), &interp(), &InMemoryContracts::new(), &hosted(&["alice"]),
            &LockRegistry::new(), &sound_store(), None, Some(Ordered { topology: &t, sequence: seq, record_time: LT })).await.unwrap();
        assert_eq!(out.iter().all(|v| v.outcome.is_ok()), approved, "at sequence {seq}: {out:?}");
    }
}

/// The vetting check runs before conformance, as Canton's does. A node that never loaded
/// the counter, because nobody vetted it, reports `unvetted_package`; with the vettings in
/// place the same missing code is `conformance`, which shows the order is what decides.
#[tokio::test]
async fn an_unvetted_package_is_reported_before_missing_code() {
    let no_code = Interpreter::new(vec![]).unwrap();
    assert_eq!(verdicts_under(&vetting_topology(&[], &[]), &no_code).await, vec![Some(ReasonCode::UnvettedPackage); 2]);
    assert_eq!(verdicts_under(&vetting_topology(&["counter"], &["counter"]), &no_code).await,
        vec![Some(ReasonCode::Conformance); 2]);
}

/// An input contract's recorded package counts as a package the view runs, as a create's
/// does: a view declaring an authentic contract under a build nobody vetted is
/// `unvetted_package`. The control, with no vetting check, passes the same view, so the
/// vetting check is what refuses it. (Before T3 the copy was 5#0 with its package swapped;
/// that is now a `contract_id` fault, found before the vetting check as Canton
/// authenticates inputs while it re-interprets, before `checkTxPackageVetting`.)
#[tokio::test]
async fn an_input_under_an_unvetted_package_reports_unvetted_package() {
    let mut views = two_views().await;
    let mut other = input("alice", 3);
    other.package = altcanton_model::PackageId([8; 32]);
    views[0].inputs.push(authentic(other));
    let env = envelope_for(&views, &[p("alice")], LT, &hosted(&["alice"]));
    let t = vetting_topology(&["counter"], &["counter"]);
    let out = validate_envelope(&env, &dom(), &interp(), &held_copies(), &hosted(&["alice"]),
        &LockRegistry::new(), &sound_store(), None, Some(Ordered { topology: &t, sequence: 3, record_time: LT })).await.unwrap();
    assert_eq!(code_of(&out[0]), ReasonCode::UnvettedPackage);
    let out = validate_envelope(&env, &dom(), &interp(), &held_copies(), &hosted(&["alice"]),
        &LockRegistry::new(), &sound_store(), None, None).await.unwrap();
    assert!(out[0].outcome.is_ok(), "the control, with no vetting check: {out:?}");
}

/// A ledger time for a request built by hand (the ledger time design, L2). The mediator
/// checks no time, and a test that runs the recipient tolerance check says so.
const LT: i64 = 1_764_000_000_000_000;

// ---- the ledger time (T2) ----

/// Every view's code on the two-view envelope at ledger time `LT`, ordered at record time
/// `record_time` under `topology`. Both hosts vet the counter, so a view the time check
/// passes is approved.
async fn verdicts_at(topology: &altcanton_model::Topology, record_time: i64) -> Vec<Option<ReasonCode>> {
    let env = envelope_for(&two_views().await, &[p("alice")], LT, &hosted(&["alice"]));
    let out = validate_envelope(&env, &dom(), &interp(), &InMemoryContracts::new(), &hosted(&["alice"]),
        &LockRegistry::new(), &sound_store(), None, Some(Ordered { topology, sequence: 3, record_time }))
        .await.expect("the store is sound");
    out.iter().map(|v| v.outcome.as_ref().err().map(|r| r.code)).collect()
}

/// Canton's `TimeValidator`: the ledger time may sit up to the tolerance on either side of
/// the record time, inclusive, and one microsecond past it rejects every view as
/// `ledger_time`. The default tolerance is 60 s.
#[tokio::test]
async fn a_ledger_time_beyond_the_tolerance_of_the_record_time_rejects_every_view() {
    let t = vetting_topology(&["counter"], &["counter"]);
    let tol = altcanton_model::topology::DEFAULT_LEDGER_TIME_TOLERANCE_MICROS;
    for rt in [LT - tol, LT, LT + tol] {
        assert_eq!(verdicts_at(&t, rt).await, vec![None; 2], "record time {rt}");
    }
    for rt in [LT - tol - 1, LT + tol + 1] {
        assert_eq!(verdicts_at(&t, rt).await, vec![Some(ReasonCode::LedgerTime); 2], "record time {rt}");
    }
}

/// Piece 6, H9: a ledger time rejection blocks, so an outvoted host never writes a top
/// whose later checks never ran. Found by independent review of the T2 merge, which set
/// the outcome without the blocking flag.
#[tokio::test]
async fn a_ledger_time_rejection_blocks() {
    let t = vetting_topology(&["counter"], &["counter"]);
    let tol = altcanton_model::topology::DEFAULT_LEDGER_TIME_TOLERANCE_MICROS;
    let env = envelope_for(&two_views().await, &[p("alice")], LT, &hosted(&["alice"]));
    let out = validate_envelope(&env, &dom(), &interp(), &InMemoryContracts::new(), &hosted(&["alice"]),
        &LockRegistry::new(), &sound_store(), None,
        Some(Ordered { topology: &t, sequence: 3, record_time: LT + tol + 1 })).await.unwrap();
    assert_eq!(out.len(), 2);
    assert!(out.iter().all(|v| v.blocking && v.outcome.as_ref().err().map(|r| r.code) == Some(ReasonCode::LedgerTime)),
        "{out:?}");
}

/// The tolerance is the one the topology sets at the request's sequence, not the default:
/// at 10 s, a record time 30 s from the ledger time is rejected, and it was not before the
/// parameter took effect.
#[tokio::test]
async fn the_tolerance_is_the_domains_at_the_requests_sequence() {
    use altcanton_model::topology::{Mapping, Op, TopologyTransaction};
    let mut t = altcanton_validation::testing::keyed(vetting_topology(&["counter"], &["counter"]));
    t.fold(3, TopologyTransaction { op: Op::Replace, serial: 1,
        mapping: Mapping::DomainParameters { ledger_time_tolerance_micros: 10_000_000, reconciliation_interval_secs: altcanton_model::topology::DEFAULT_RECONCILIATION_INTERVAL_SECS,
            signing_schemes: altcanton_model::topology::default_signing_schemes() } }).unwrap();
    let env = envelope_for(&two_views().await, &[p("alice")], LT, &hosted(&["alice"]));
    for (seq, approved) in [(3, true), (4, false)] {
        let out = validate_envelope(&env, &dom(), &interp(), &InMemoryContracts::new(), &hosted(&["alice"]),
            &LockRegistry::new(), &sound_store(), None,
            Some(Ordered { topology: &t, sequence: seq, record_time: LT + 30_000_000 })).await.unwrap();
        assert_eq!(out.iter().all(|v| v.outcome.is_ok()), approved, "at sequence {seq}: {out:?}");
    }
}

// ---- D9: an input a confirming host should hold (#364) ----

/// The explicit disclosure design's D9, Canton's `InactiveContracts`. The fixture's 5#0
/// is authentic, so check 2's input check passes it, but **nobody created it here**: the
/// store has never heard of it. Its signatory alice is a confirming party of the outer
/// view, and this participant hosts her, so it rejects that view as `consistency`. The
/// inner view informs bob alone and uses 6#0, which is held, so it keeps its answer:
/// the rejection is per view, as Canton's is.
/// Before D9 every check conceded the unknown contract, and the views approved; the
/// control with the sound store shows that is the only difference.
///
/// Sabotage row: make `check_envelope_inputs_held` pass an unknown input; this test
/// reddens.
#[tokio::test]
async fn a_confirmer_rejects_an_input_it_should_hold_and_never_stored() {
    let (env, interp, sound) = a_two_view_envelope().await;
    let mut store = FakeStore::new();
    store.insert_active(&c6(), &["bob"], &[]);
    let out = validate_envelope(&env, &dom(), &interp, &InMemoryContracts::new(), &hosted(&["alice"]),
        &LockRegistry::new(), &store, None, None).await.unwrap();
    assert_eq!(out.len(), 2);
    assert_eq!(code_of(&out[0]), ReasonCode::Consistency, "{out:?}");
    assert!(out[0].blocking, "an inactive input is never overruled: {out:?}");
    assert!(out[0].outcome.as_ref().unwrap_err().detail.contains("unknown here"), "{out:?}");
    assert!(out[1].outcome.is_ok(), "the inner view uses only 6#0, which is held: {out:?}");
    let out = validate_envelope(&env, &dom(), &interp, &InMemoryContracts::new(), &hosted(&["alice"]),
        &LockRegistry::new(), &sound, None, None).await.unwrap();
    assert!(out.iter().all(|v| v.outcome.is_ok()), "the control, 5#0 held: {out:?}");
}

/// Issue #419: a lock belongs to the domain that ordered its request, so a lock on `a` is no
/// conflict for a request ordered on another domain. What refuses a held contract consumed on a
/// domain it does not sit on is check 7a, `check_view_domain`, as `wrong_domain`: the guard the
/// cross-domain lock no longer is.
#[tokio::test]
async fn a_contract_locked_on_another_domain_is_refused_as_wrong_domain() {
    let (env, interp, _) = a_two_view_envelope().await;
    let a = altcanton_model::DomainId::new("a").unwrap();
    let mut on_a = FakeStore::new();
    on_a.insert_active_on(&c5(SIGNS_5), SIGNS_5, &[], a.clone());
    on_a.insert_active_on(&c6(), &["bob"], &[], a.clone());
    let mut locks = LockRegistry::new();
    locks.take(Hash([9; 32]), &a, vec![the_consumed_contract()]).unwrap();
    let out = validate_envelope(&env, &dom(), &interp, &InMemoryContracts::new(), &hosted(&["alice"]),
        &locks, &on_a, None, None).await.unwrap();
    assert_eq!(code_of(&out[0]), ReasonCode::WrongDomain, "{out:?}");
}

/// D9 across domains. 5#0 and 6#0 are active on domain `a`, and the request is ordered
/// on the default domain. A host of alice there that holds them on `a` answers
/// `wrong_domain`, as piece 2a's check always has. **A host of alice that never held
/// them** rejects the outer view, which alice confirms, as `consistency`; before D9 it
/// conceded the unknown contract. This pins one host's answer. That alice multi-hosted
/// at threshold 1 cannot be carried by any host follows because every such host's
/// verdict reads only its own store, which holds nothing for 5#0 on this domain; no
/// test here runs the mediator's aggregation over several hosts.
#[tokio::test]
async fn every_host_of_a_signatory_on_another_domain_rejects_an_input_it_never_held() {
    let (env, interp, _) = a_two_view_envelope().await;
    let a = altcanton_model::DomainId::new("a").unwrap();
    let mut on_a = FakeStore::new();
    on_a.insert_active_on(&c5(SIGNS_5), SIGNS_5, &[], a.clone());
    on_a.insert_active_on(&c6(), &["bob"], &[], a);
    let out = validate_envelope(&env, &dom(), &interp, &InMemoryContracts::new(), &hosted(&["alice"]),
        &LockRegistry::new(), &on_a, None, None).await.unwrap();
    assert_eq!(code_of(&out[0]), ReasonCode::WrongDomain, "{out:?}");

    // A host of alice on this domain only. Its verdict reads nothing but its own store,
    // which holds nothing for 5#0, so every such host answers the same.
    let out = validate_envelope(&env, &dom(), &interp, &InMemoryContracts::new(), &hosted(&["alice"]),
        &LockRegistry::new(), &FakeStore::new(), None, None).await.unwrap();
    assert_eq!(code_of(&out[0]), ReasonCode::Consistency, "{out:?}");
}

/// D9 takes the **confirming** hosted parties, not every hosted one. A host of alice
/// with observation permission does not answer, and a rejection from it would block
/// its own write of a transaction her confirming hosts committed. The same envelope
/// and the same empty store reject once alice is confirming here, so the permission is
/// what decides.
#[tokio::test]
async fn an_observation_host_raises_no_inactive_input_rejection() {
    use altcanton_participant::apply::Hosted;
    let (env, interp, _) = a_two_view_envelope().await;
    let mut store = FakeStore::new();
    store.insert_active(&c6(), &["bob"], &[]);
    let observing = Hosted { all: hosted(&["alice"]), confirming: BTreeSet::new(), rules: Default::default() };
    let out = validate_envelope(&env, &dom(), &interp, &InMemoryContracts::new(), observing,
        &LockRegistry::new(), &store, None, None).await.unwrap();
    assert!(out.iter().all(|v| v.outcome.is_ok()), "{out:?}");
    let out = validate_envelope(&env, &dom(), &interp, &InMemoryContracts::new(), &hosted(&["alice"]),
        &LockRegistry::new(), &store, None, None).await.unwrap();
    assert_eq!(code_of(&out[0]), ReasonCode::Consistency, "the control, alice confirming: {out:?}");
}

/// D9 reads an input's state, not only whether it is known: an archived 5#0 is
/// inactive. Check 4 sees the same archival first when the subtree consumes or fetches
/// it, so this test runs D9 alone, on the bare check, to pin the arm that check 4 would
/// otherwise hide. A participant that hosts none of the stakeholders as confirming
/// rejects nothing, whatever the state.
#[tokio::test]
async fn an_archived_or_reassigned_input_is_inactive() {
    use altcanton_participant::confirm::views_in_order;
    use altcanton_validation::check_envelope_inputs_held;
    use altcanton_validation::store::ContractStatus;
    let (env, _, _) = a_two_view_envelope().await;
    let views: Vec<&View> = env.tops.iter().flat_map(|t| views_in_order(&t.view)).collect();
    let mut archived = sound_store();
    archived.archive(&c5(SIGNS_5));
    let r = check_envelope_inputs_held(&views, &archived, &hosted(&["alice"])).unwrap();
    assert_eq!(r.len(), 1, "{r:?}");
    assert_eq!((r[0].0, r[0].1.code), (0, ReasonCode::Consistency));
    assert!(r[0].1.detail.contains("archived"), "{r:?}");
    assert!(check_envelope_inputs_held(&views, &archived, &hosted(&["carol"])).unwrap().is_empty());

    struct Moved(FakeStore);
    impl LedgerStore for Moved {
        fn contract_info(&self, id: &ContractId) -> Result<ContractInfo, StoreError> {
            let mut i = self.0.contract_info(id)?;
            i.status = ContractStatus::ReassignedAway { target: altcanton_model::DomainId::new("b").unwrap(), counter: 1 };
            Ok(i)
        }
    }
    let r = check_envelope_inputs_held(&views, &Moved(sound_store()), &hosted(&["alice"])).unwrap();
    assert!(r[0].1.detail.contains("reassigned away"), "{r:?}");
    assert!(check_envelope_inputs_held(&views, &sound_store(), &hosted(&["alice"])).unwrap().is_empty());
}

/// D9 reads the **declared role** in the view, not stakeholdership alone. alice signs
/// 5#0, but a view in which she is a plain informee does not make her host judge it:
/// Canton's rule names a hosted *confirming* party. The same view with her role back
/// to `Confirming` is rejected, so the role is what decides. On the bare check, since a
/// view whose declared role disagrees with the recomputed one fails check 7 first.
///
/// D9 also judges only the contracts a view's core **uses**: an extra declared input no
/// action targets is never read, because the store a participant validates against is
/// prefetched from those targets alone.
#[tokio::test]
async fn only_a_confirming_role_and_a_used_contract_are_judged() {
    use altcanton_participant::confirm::views_in_order;
    use altcanton_validation::check_envelope_inputs_held;
    let (env, _, _) = a_two_view_envelope().await;
    let mut outer = env.tops[0].view.clone();
    for i in &mut outer.informees { if i.party == p("alice") { i.role = Role::Plain; } }
    let views: Vec<&View> = views_in_order(&outer);
    assert!(check_envelope_inputs_held(&views, &FakeStore::new(), &hosted(&["alice"])).unwrap().is_empty());
    let views: Vec<&View> = views_in_order(&env.tops[0].view);
    assert_eq!(check_envelope_inputs_held(&views, &FakeStore::new(), &hosted(&["alice"])).unwrap().len(), 1);

    let mut unused = env.tops[0].view.clone();
    unused.inputs.push(input("alice", 3));
    let views: Vec<&View> = views_in_order(&unused);
    assert!(check_envelope_inputs_held(&views, &sound_store(), &hosted(&["alice"])).unwrap().is_empty(),
        "an input no action uses is not judged");
}
