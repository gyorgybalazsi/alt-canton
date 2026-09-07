//! §11's first phase, over `ApplyState`. No Neo4j and no tonic: the state
//! machine reads a `&dyn LedgerStore`, and `altcanton-testkit`'s `FakeStore`
//! is one. The production path passes a `SnapshotStore` instead, which
//! `tests/apply_loop.rs` exercises against a real container.
//!
//! **The fixture is `disclosure`, not `counter`, and that is deliberate.**
//! §11 has this participant answer only for views where it hosts a
//! *confirming* party, and two of the tests below turn on a party that is an
//! informee without confirming. Measured on 2026-09-07: every informee of
//! `confirm.rs`'s `counter` fixture is `Role::Confirming`, so no hosted set
//! over it can express a plain informee, and its single root yields exactly
//! one top. `disclosure`'s `Reveal` gives both — its choice observer is a
//! plain informee, and two commands give two roots, so one envelope carries
//! two tops.
//!
//! Needs the WASM fixtures (`just build-contracts`): check 3 re-interprets
//! every view against the real `disclosure` guest, so a hand-built view could
//! never pass this file.

use altcanton_execution::interp::{Command, Interpreter};
use altcanton_execution::reader::InMemoryContracts;
use altcanton_model::{fm, CodeRef, ContractId, FieldMap, PartyId, Seed};
use altcanton_participant::apply::ApplyState;
use altcanton_testkit::FakeStore;
use altcanton_validation::view::{ContractIndex, CoreKind, InputContract, View};
use altcanton_validation::{decompose, envelope_for, ReasonCode, ViewEnvelope};
use std::collections::BTreeSet;
use std::rc::Rc;

/// Anchored to the manifest rather than the working directory, as `confirm.rs`
/// is and for the same reason: a bare relative path breaks when the binary
/// runs straight from `target/debug/deps/`.
const DISCLOSURE_WASM: &str =
    concat!(env!("CARGO_MANIFEST_DIR"), "/../altcanton-execution/tests/fixtures/disclosure.wasm");

fn p(s: &str) -> PartyId { PartyId(s.into()) }
fn hosted(names: &[&str]) -> BTreeSet<PartyId> { names.iter().map(|n| p(n)).collect() }
fn private_args(owner: &str, amount: i64) -> FieldMap { fm! {"owner" => owner, "amount" => amount} }

fn interp() -> Interpreter {
    Interpreter::new(vec![("disclosure".into(), DISCLOSURE_WASM.into())]).unwrap()
}

fn input(id: &str, owner: &str, amount: i64) -> InputContract {
    InputContract {
        contract_id: ContractId(id.into()),
        code_ref: CodeRef::new("disclosure", "Private"),
        signatories: vec![p(owner)],
        observers: vec![],
        arguments: private_args(owner, amount),
    }
}

fn reveal(target: &str, to: &str) -> Command {
    Command::Exercise {
        target: target.to_string(),
        code_ref: None,
        choice: "Reveal".to_string(),
        arg: fm! {"to" => to},
    }
}

/// The two contracts every fixture below starts from, as the interpreter's
/// reader sees them.
fn own_contracts() -> InMemoryContracts {
    let mut own = InMemoryContracts::new();
    own.insert("a#0", CodeRef::new("disclosure", "Private"), private_args("alice", 10),
        &["alice"], &[]);
    own.insert("b#0", CodeRef::new("disclosure", "Private"), private_args("bob", 20),
        &["bob"], &[]);
    own
}

fn index() -> ContractIndex {
    let mut ix = ContractIndex::new();
    ix.insert(input("a#0", "alice", 10));
    ix.insert(input("b#0", "bob", 20));
    ix
}

/// Two roots, so one envelope carries two tops. Measured 2026-09-07:
///
/// - Top 0 — alice reveals her own `Private` to bob. Its core view informs
///   `alice: Confirming, bob: Plain`, and its create folds into a subview
///   informing `alice: Confirming` alone.
/// - Top 1 — the mirror. Its core view informs `alice: Plain, bob: Confirming`,
///   over a subview informing `bob: Confirming`.
///
/// **So a participant hosting bob alone confirms top 1 and only witnesses top
/// 0**, which is what `a_plain_informee_sends_no_entry_for_that_view` reads.
fn two_top_views() -> Vec<View> {
    let tx = interp()
        .with_reader(Rc::new(own_contracts()))
        .run_commands(vec![p("alice"), p("bob")], Seed([9u8; 32]),
            &[reveal("a#0", "bob"), reveal("b#0", "alice")])
        .unwrap();
    decompose(&tx, &index()).unwrap()
}

/// One root only, and the seed differs from `two_top_views`, so the root hash
/// differs too. The second request in the lock tests below is built from this.
fn one_top_views(target: &str, to: &str, seed: u8) -> Vec<View> {
    let tx = interp()
        .with_reader(Rc::new(own_contracts()))
        .run_commands(vec![p("alice"), p("bob")], Seed([seed; 32]), &[reveal(target, to)])
        .unwrap();
    decompose(&tx, &index()).unwrap()
}

fn submitters() -> Vec<PartyId> { vec![p("alice"), p("bob")] }

/// Both input contracts, active. Check 8 needs them: `consumed_and_held` keeps
/// only what this participant holds, so a store that has never heard of them
/// locks nothing and check 8 becomes vacuous.
fn sound_store() -> FakeStore {
    let mut s = FakeStore::new();
    s.insert_active("a#0", &["alice"], &[]);
    s.insert_active("b#0", &["bob"], &[]);
    s
}

fn envelope(views: &[View], who: &[&str]) -> ViewEnvelope {
    envelope_for(views, &submitters(), &hosted(who))
}

/// Break the contract id the create in `top`'s subview declares, so it no
/// longer derives from that node's seed.
///
/// **It fails both of that top's views, and neither of the other top's.**
/// Measured 2026-09-07: the subview holds the bad create, and the core view
/// above it re-interprets the whole subtree, so both answer
/// `ReasonCode::ContractId`. A `panic` rather than a silent no-op, so a change
/// to the fixture's shape shows up here instead of as a test that stopped
/// testing anything.
fn corrupt(views: &mut [View], top: usize) {
    match &mut views[top].subviews[0].view.core[0].kind {
        CoreKind::Create(c) => c.contract_id = ContractId("not-derived-from-any-seed".into()),
        other => panic!("top {top}'s subview holds a create at core[0], not {other:?}"),
    }
}

/// §11: a view it witnesses as a plain informee alone gets no response entry,
/// so the mediator writes no warning about it.
///
/// **The fixture carries a view this participant does confirm beside it.** An
/// implementation that answered for nothing at all would pass a test whose
/// every view is witnessed-only, and pin nothing.
#[test]
fn a_plain_informee_sends_no_entry_for_that_view() {
    let views = two_top_views();
    let env = envelope(&views, &["bob"]);
    let mut state = ApplyState::new();
    let answer = state
        .on_envelope("bob-node", &env, &interp(), &hosted(&["bob"]), &sound_store())
        .unwrap()
        .expect("bob confirms top 1, so there is an answer");

    // Top 0's two views are bob's to witness and not to confirm: he is a plain
    // informee of its core view and not an informee of its subview at all.
    // Top 1's two views are the ones he confirms.
    assert_eq!(answer.views.len(), 2, "one entry per confirmed view, and no more");
    let confirmed: BTreeSet<_> = views[1].subviews.iter()
        .map(|s| altcanton_validation::hash::view_hash(&s.view))
        .chain(std::iter::once(altcanton_validation::hash::view_hash(&views[1])))
        .collect();
    for entry in &answer.views {
        assert!(confirmed.contains(&entry.view_hash),
            "answered for a view bob does not confirm");
        assert_eq!(entry.parties, vec![p("bob")]);
    }
    let witnessed_only = altcanton_validation::hash::view_hash(&views[0]);
    assert!(!answer.views.iter().any(|e| e.view_hash == witnessed_only),
        "bob is a plain informee of top 0's core view, so it earns no entry");
}

/// §11: it answers for the views it confirms.
///
/// **The fixture must carry one approved view and one rejected view.** With
/// every entry `approve: true`, a codec or a builder that dropped the field
/// would read as correct — the fixture-value trap CLAUDE.md records.
#[test]
fn a_confirming_participant_answers_approve_and_reject_per_view() {
    let mut views = two_top_views();
    corrupt(&mut views, 1);
    // Hosting both parties, this participant confirms all four views: alice
    // confirms top 0's pair and bob confirms top 1's.
    let env = envelope(&views, &["alice", "bob"]);
    let mut state = ApplyState::new();
    let answer = state
        .on_envelope("both-node", &env, &interp(), &hosted(&["alice", "bob"]), &sound_store())
        .unwrap()
        .expect("it confirms every view here");

    assert_eq!(answer.views.len(), 4, "two tops of two views each");
    let approved: Vec<bool> = answer.views.iter().map(|v| v.approve).collect();
    assert_eq!(approved, vec![true, true, false, false],
        "top 0 passes whole and top 1 fails whole");
    // Both states present, so a dropped `approve` cannot read as correct.
    assert!(approved.iter().any(|a| *a) && approved.iter().any(|a| !*a));
    for entry in answer.views.iter().filter(|v| !v.approve) {
        assert_eq!(entry.reason.as_ref().map(|r| r.code), Some(ReasonCode::ContractId),
            "the corrupted create is what failed");
    }
    for entry in answer.views.iter().filter(|v| v.approve) {
        assert!(entry.reason.is_none(), "an approval carries no reason");
    }
}

/// §16 and §11: a confirming participant holding no valid view rejects.
#[test]
fn a_confirming_participant_holding_no_valid_view_rejects() {
    let mut views = two_top_views();
    // Top 1 is the one bob confirms, so corrupting it leaves him nothing valid.
    corrupt(&mut views, 1);
    let env = envelope(&views, &["bob"]);
    let mut state = ApplyState::new();
    let answer = state
        .on_envelope("bob-node", &env, &interp(), &hosted(&["bob"]), &sound_store())
        .unwrap()
        .expect("he confirms two views, so he has a vote to cast");

    assert_eq!(answer.views.len(), 2);
    assert!(answer.views.iter().all(|v| !v.approve), "every view he confirms failed");
    assert!(answer.views.iter().all(|v| v.reason.is_some()), "a rejection names its gate");
}

/// §16, and the sentence beside the one above: **a participant that confirms
/// nothing and holds no valid view warns and does not reject**, because it has
/// no vote to reject with. `on_envelope` answers `None`.
///
/// The hosted set here holds plain informees only, and every view fails.
#[test]
fn a_participant_that_confirms_nothing_and_holds_no_valid_view_sends_nothing() {
    // One root: alice reveals to bob. Bob is the choice observer, so he is a
    // plain informee of the core view and not an informee of the subview.
    let mut views = one_top_views("a#0", "bob", 11);
    corrupt(&mut views, 0);
    let env = envelope(&views, &["bob"]);
    let mut state = ApplyState::new();
    let answer = state
        .on_envelope("bob-node", &env, &interp(), &hosted(&["bob"]), &sound_store())
        .unwrap();

    assert!(answer.is_none(), "he confirms no view here, so he has nothing to reject with");
}

/// §16: a second request touching a locked contract is rejected by check 8,
/// under its own reason code, and not by check 4.
#[test]
fn a_second_request_touching_a_locked_contract_is_rejected_under_conflict() {
    let store = sound_store();
    let mut state = ApplyState::new();

    let first = envelope(&two_top_views(), &["alice", "bob"]);
    state
        .on_envelope("both-node", &first, &interp(), &hosted(&["alice", "bob"]), &store)
        .unwrap()
        .expect("the first request is answered");

    // A different transaction, so a different root hash, consuming a contract
    // the first request holds.
    let second = envelope(&one_top_views("a#0", "bob", 12), &["alice", "bob"]);
    assert_ne!(second.root_hash, first.root_hash, "otherwise this is the duplicate path");
    let answer = state
        .on_envelope("both-node", &second, &interp(), &hosted(&["alice", "bob"]), &store)
        .unwrap()
        .expect("alice confirms it, so there is an answer");

    assert!(answer.views.iter().all(|v| !v.approve));
    assert!(
        answer.views.iter().any(|v|
            v.reason.as_ref().map(|r| r.code) == Some(ReasonCode::Conflict)),
        "check 8's own code, not check 4's: {:?}",
        answer.views.iter().map(|v| v.reason.as_ref().map(|r| r.code)).collect::<Vec<_>>()
    );
}

/// §16: **a contract locked only by a view this participant rejected is free
/// for a second request.** §11 has it lock for the views it would apply and
/// not for the ones it rejected, and this is the only test that reads that.
///
/// One envelope with two tops: the first passes, the second fails a check. A
/// second envelope then consumes only the failed top's contract, and passes.
/// An implementation that locked every consumed contract regardless of verdict
/// passes every other test in this plan and fails this one.
#[test]
fn a_contract_locked_only_by_a_rejected_view_is_free_for_a_second_request() {
    let store = sound_store();
    let mut state = ApplyState::new();

    let mut views = two_top_views();
    // Top 1 consumes b#0. Corrupted, it is discarded, so b#0 must stay free.
    corrupt(&mut views, 1);
    let first = envelope(&views, &["alice", "bob"]);
    state
        .on_envelope("both-node", &first, &interp(), &hosted(&["alice", "bob"]), &store)
        .unwrap()
        .expect("the first request is answered");

    let second = envelope(&one_top_views("b#0", "alice", 13), &["alice", "bob"]);
    assert_ne!(second.root_hash, first.root_hash);
    let answer = state
        .on_envelope("both-node", &second, &interp(), &hosted(&["alice", "bob"]), &store)
        .unwrap()
        .expect("bob confirms it");

    assert!(
        answer.views.iter().all(|v| v.approve),
        "b#0 was consumed only by a discarded view, so nothing holds it: {:?}",
        answer.views.iter().map(|v| v.reason.as_ref().map(|r| r.code)).collect::<Vec<_>>()
    );
}

/// §16: a second in-flight request carrying a root hash already pending is
/// rejected **and does not disturb the first request's pending state**.
///
/// The second assertion is the one that matters: `pending` is keyed by root
/// hash, so recording a `Pending` on the duplicate path would overwrite the
/// live entry and lose the first request's `passed` subtrees.
#[test]
fn a_duplicate_root_is_rejected_and_leaves_the_first_request_alone() {
    let store = sound_store();
    let mut state = ApplyState::new();
    let env = envelope(&two_top_views(), &["alice", "bob"]);

    state
        .on_envelope("both-node", &env, &interp(), &hosted(&["alice", "bob"]), &store)
        .unwrap()
        .expect("the first request is answered");
    let passed_before = state.pending(&env.root_hash)
        .expect("the first request recorded a pending entry")
        .passed
        .len();
    assert_eq!(passed_before, 2, "both tops passed, so both are held for the verdict");

    let answer = state
        .on_envelope("both-node", &env, &interp(), &hosted(&["alice", "bob"]), &store)
        .unwrap()
        .expect("the duplicate is refused, per view");
    assert!(answer.views.iter().all(|v| !v.approve));
    assert!(
        answer.views.iter().all(|v|
            v.reason.as_ref().map(|r| r.code) == Some(ReasonCode::DuplicateRequest)),
        "refused as a duplicate, not by a check"
    );

    // The one that matters: the live entry is untouched.
    let after = state.pending(&env.root_hash).expect("the first request's entry survives");
    assert_eq!(after.passed.len(), passed_before,
        "the duplicate must not overwrite the first request's passed subtrees");
}
