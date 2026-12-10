//! §11's two phases, over `ApplyState`. No store and no tonic: the state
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
//! **One fixture below is `token` instead, and issue #121 is why.** That case
//! needs one top to create a contract another top consumes, with the creating
//! top held but never answered for. `Token` signs with its issuer and observes
//! with its owner, so a mint gives a view whose owner is a *plain* informee;
//! `Transfer` is consuming, so a second root consuming that mint gives the
//! second top. `disclosure` gives the plain informee and no consuming choice,
//! and `counter` gives the consuming choice and no plain informee.
//!
//! Needs the WASM fixtures (`just build-contracts`): check 3 re-interprets
//! every view against the real `disclosure` guest, so a hand-built view could
//! never pass this file.

use altcanton_execution::testing::fixture_package;
use altcanton_execution::interp::{Command, Interpreter};
use altcanton_execution::reader::InMemoryContracts;
use altcanton_model::{fm, CodeRef, ContractId, FieldMap, PartyId, Seed};
use altcanton_model::transaction::Action;
use altcanton_participant::apply::ApplyState;
use altcanton_participant::confirm::views_in_order;
use altcanton_sync::mediator::Aggregator;
use altcanton_validation::informee::informee_tree;
use altcanton_model::Topology;
use altcanton_testkit::FakeStore;
use altcanton_validation::view::{ContractIndex, CoreKind, Informee, InputContract, View};
use altcanton_validation::testing::authentic;
use altcanton_validation::{decompose, envelope_for, CountedResponse, Hash, ReasonCode,
    Role, SettlementNotice,
    Verdict, ViewEnvelope, ViewRejection};
use std::collections::BTreeSet;
use std::sync::Arc;

/// The domain a node runs when its configuration names none, which is every
/// node these tests start.
fn dom() -> altcanton_model::DomainId { altcanton_model::DomainId::default_domain() }

/// Anchored to the manifest rather than the working directory, as `confirm.rs`
/// is and for the same reason: a bare relative path breaks when the binary
/// runs straight from `target/debug/deps/`.
const DISCLOSURE_WASM: &str =
    concat!(env!("CARGO_MANIFEST_DIR"), "/../altcanton-execution/tests/fixtures/disclosure.wasm");

fn p(s: &str) -> PartyId { PartyId(s.into()) }
fn hosted(names: &[&str]) -> BTreeSet<PartyId> { names.iter().map(|n| p(n)).collect() }
fn private_args(owner: &str, amount: i64) -> FieldMap { fm! {"owner" => altcanton_model::Value::Party(owner.into()), "amount" => amount} }

fn interp() -> Interpreter {
    Interpreter::new(vec![("disclosure".into(), DISCLOSURE_WASM.into())]).unwrap().with_ledger_time(LT)
}

/// An authentic `Private`: its id derives from its salt, creation time and fields.
fn input(owner: &str, amount: i64) -> InputContract {
    authentic(InputContract { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: fixture_package("disclosure"),
        contract_id: ContractId(String::new()),
        code_ref: CodeRef::new("disclosure", "Private"),
        signatories: vec![p(owner)],
        observers: vec![],
        arguments: private_args(owner, amount),
    })
}

/// alice's `Private` and bob's, the two contracts every fixture below starts from.
fn a0() -> String { input("alice", 10).contract_id.0 }
fn b0() -> String { input("bob", 20).contract_id.0 }

fn reveal(target: &str, to: &str) -> Command {
    Command::Exercise {
        target: target.to_string(),
        code_ref: None,
        choice: "Reveal".to_string(),
        arg: fm! {"to" => altcanton_model::Value::Party(to.into())},
        interface: None,
    }
}

/// The two contracts every fixture below starts from, as the interpreter's
/// reader sees them.
fn own_contracts() -> InMemoryContracts {
    let mut own = InMemoryContracts::new();
    own.insert(fixture_package("disclosure"), &a0(), CodeRef::new("disclosure", "Private"), private_args("alice", 10),
        &["alice"], &[]);
    own.insert(fixture_package("disclosure"), &b0(), CodeRef::new("disclosure", "Private"), private_args("bob", 20),
        &["bob"], &[]);
    own
}

fn index() -> ContractIndex {
    let mut ix = ContractIndex::new();
    ix.insert(input("alice", 10));
    ix.insert(input("bob", 20));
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
async fn two_top_views() -> Vec<View> {
    let tx = interp()
        .with_reader(Arc::new(own_contracts()))
        .run_commands(vec![p("alice"), p("bob")], Seed([9u8; 32]),
            &[reveal(&a0(), "bob"), reveal(&b0(), "alice")]).await
        .unwrap();
    decompose(&tx, &index()).unwrap()
}

/// One root only, and the seed differs from `two_top_views`, so the root hash
/// differs too. The second request in the lock tests below is built from this.
async fn one_top_views(target: &str, to: &str, seed: u8) -> Vec<View> {
    let tx = interp()
        .with_reader(Arc::new(own_contracts()))
        .run_commands(vec![p("alice"), p("bob")], Seed([seed; 32]), &[reveal(target, to)]).await
        .unwrap();
    decompose(&tx, &index()).unwrap()
}

fn submitters() -> Vec<PartyId> { vec![p("alice"), p("bob")] }

/// Both input contracts, active. Check 8 needs them: `consumed_and_held` keeps
/// only what this participant holds, so a store that has never heard of them
/// locks nothing and check 8 becomes vacuous.
fn sound_store() -> FakeStore {
    let mut s = FakeStore::new();
    s.insert_active(&a0(), &["alice"], &[]);
    s.insert_active(&b0(), &["bob"], &[]);
    s
}

fn envelope(views: &[View], who: &[&str]) -> ViewEnvelope {
    envelope_for(views, &submitters(), LT, &hosted(who))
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

const TOKEN_WASM: &str =
    concat!(env!("CARGO_MANIFEST_DIR"), "/../altcanton-execution/tests/fixtures/token.wasm");

fn token_interp() -> Interpreter {
    Interpreter::new(vec![("token".into(), TOKEN_WASM.into())]).unwrap().with_ledger_time(LT)
}

fn token_submitters() -> Vec<PartyId> { vec![p("acme"), p("alice")] }

fn mint() -> Command {
    Command::Create {
        code_ref: CodeRef::new("token", "Token"),
        args: fm! {"issuer" => altcanton_model::Value::Party("acme".into()), "owner" => altcanton_model::Value::Party("alice".into()), "amount" => 5i64},
    }
}

/// `acme` mints a token to `alice`, and `alice` transfers it to `bob`, in one
/// transaction of two roots. Returns the views and the id root 0 mints.
///
/// **Measured 2026-09-10, and every claim here is from that run:**
///
/// - Root 0 creates the token. Its view informs `acme: Confirming, alice:
///   Plain`, because `Token` signs with its issuer and observes with its owner.
/// - Root 1 exercises the consuming `Transfer` on it. Its view informs `acme:
///   Confirming, alice: Confirming`, over one subview for the successor create
///   informing `acme: Confirming, bob: Plain`.
/// - `envelope_for` gives a node hosting `alice` **two tops**, and phase one
///   reports `passed=2, dropped=0` with one response entry.
///
/// **So a node hosting `alice` alone holds two tops and answers for one view.**
/// That is design section 5's shape — a view it holds and never answers for —
/// and it is what lets a verdict omit root 0 without tripping check 3.
///
/// The id comes from running root 0 alone first. It derives from the
/// transaction seed and the root position, and neither changes below, so the
/// second run mints the same contract. `run_commands` shares one builder across
/// commands and `resolve` reads that in-transaction table before the store,
/// which is what lets root 1 name root 0's create.
async fn token_views() -> (Vec<View>, ContractId) {
    let seed = Seed([42u8; 32]);
    let first = token_interp()
        .run_commands(token_submitters(), seed, &[mint()]).await
        .expect("a mint alone interprets");
    let minted = match &first.roots[0] {
        Action::Create(c) => c.contract_id.clone(),
        other => panic!("root 0 is a create, not {other:?}"),
    };
    let tx = token_interp()
        .run_commands(token_submitters(), seed, &[
            mint(),
            Command::Exercise {
                target: minted.0.clone(),
                code_ref: None,
                choice: "Transfer".to_string(),
                arg: fm! {"to" => altcanton_model::Value::Party("bob".into())},
                interface: None,
            },
        ]).await
        .expect("root 1 consumes what root 0 minted");
    (decompose(&tx, &ContractIndex::new()).unwrap(), minted)
}

/// The same transaction with one bogus confirming informee on root 0's view, so
/// check 7 fails it locally.
///
/// **It corrupts the informees and not the contract id, and that is the whole
/// trick.** `corrupt` above rewrites a create's id to
/// `not-derived-from-any-seed`. That id is then what the dropped top is
/// recorded as creating, it no longer equals what the other top consumes, and
/// every assertion about the intersection passes vacuously.
///
/// Measured 2026-09-10: `passed=1, dropped=1`, with `dropped[0].creates` equal
/// to `passed[0].effects.consumes`, both holding the minted id.
async fn token_views_with_a_locally_failing_top() -> (Vec<View>, ContractId) {
    let (mut views, minted) = token_views().await;
    views[0].informees.push(Informee { party: p("mallory"), role: Role::Confirming });
    (views, minted)
}

/// §11: a view it witnesses as a plain informee alone gets no response entry,
/// so the mediator writes no warning about it.
///
/// **The fixture carries a view this participant does confirm beside it.** An
/// implementation that answered for nothing at all would pass a test whose
/// every view is witnessed-only, and pin nothing.
#[tokio::test]
async fn a_plain_informee_sends_no_entry_for_that_view() {
    let views = two_top_views().await;
    let env = envelope(&views, &["bob"]);
    let mut state = ApplyState::new();
    let answer = state
        .on_envelope("bob-node", &dom(), &env, &interp(), &InMemoryContracts::new(), &hosted(&["bob"]), &sound_store(), None, None).await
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
#[tokio::test]
async fn a_confirming_participant_answers_approve_and_reject_per_view() {
    let mut views = two_top_views().await;
    corrupt(&mut views, 1);
    // Hosting both parties, this participant confirms all four views: alice
    // confirms top 0's pair and bob confirms top 1's.
    let env = envelope(&views, &["alice", "bob"]);
    let mut state = ApplyState::new();
    let answer = state
        .on_envelope("both-node", &dom(), &env, &interp(), &InMemoryContracts::new(), &hosted(&["alice", "bob"]), &sound_store(), None, None).await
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
#[tokio::test]
async fn a_confirming_participant_holding_no_valid_view_rejects() {
    let mut views = two_top_views().await;
    // Top 1 is the one bob confirms, so corrupting it leaves him nothing valid.
    corrupt(&mut views, 1);
    let env = envelope(&views, &["bob"]);
    let mut state = ApplyState::new();
    let answer = state
        .on_envelope("bob-node", &dom(), &env, &interp(), &InMemoryContracts::new(), &hosted(&["bob"]), &sound_store(), None, None).await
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
#[tokio::test]
async fn a_participant_that_confirms_nothing_and_holds_no_valid_view_sends_nothing() {
    // One root: alice reveals to bob. Bob is the choice observer, so he is a
    // plain informee of the core view and not an informee of the subview.
    let mut views = one_top_views(&a0(), "bob", 11).await;
    corrupt(&mut views, 0);
    let env = envelope(&views, &["bob"]);
    let mut state = ApplyState::new();
    let answer = state
        .on_envelope("bob-node", &dom(), &env, &interp(), &InMemoryContracts::new(), &hosted(&["bob"]), &sound_store(), None, None).await
        .unwrap();

    assert!(answer.is_none(), "he confirms no view here, so he has nothing to reject with");
}

/// §16: a second request touching a locked contract is rejected by check 8,
/// under its own reason code, and not by check 4.
#[tokio::test]
async fn a_second_request_touching_a_locked_contract_is_rejected_under_conflict() {
    let store = sound_store();
    let mut state = ApplyState::new();

    let first = envelope(&two_top_views().await, &["alice", "bob"]);
    state
        .on_envelope("both-node", &dom(), &first, &interp(), &InMemoryContracts::new(), &hosted(&["alice", "bob"]), &store, None, None).await
        .unwrap()
        .expect("the first request is answered");

    // A different transaction, so a different root hash, consuming a contract
    // the first request holds.
    let second = envelope(&one_top_views(&a0(), "bob", 12).await, &["alice", "bob"]);
    assert_ne!(second.root_hash, first.root_hash, "otherwise this is the duplicate path");
    let answer = state
        .on_envelope("both-node", &dom(), &second, &interp(), &InMemoryContracts::new(), &hosted(&["alice", "bob"]), &store, None, None).await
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
#[tokio::test]
async fn a_contract_locked_only_by_a_rejected_view_is_free_for_a_second_request() {
    let store = sound_store();
    let mut state = ApplyState::new();

    let mut views = two_top_views().await;
    // Top 1 consumes b#0. Corrupted, it is discarded, so b#0 must stay free.
    corrupt(&mut views, 1);
    let first = envelope(&views, &["alice", "bob"]);
    state
        .on_envelope("both-node", &dom(), &first, &interp(), &InMemoryContracts::new(), &hosted(&["alice", "bob"]), &store, None, None).await
        .unwrap()
        .expect("the first request is answered");

    let second = envelope(&one_top_views(&b0(), "alice", 13).await, &["alice", "bob"]);
    assert_ne!(second.root_hash, first.root_hash);
    let answer = state
        .on_envelope("both-node", &dom(), &second, &interp(), &InMemoryContracts::new(), &hosted(&["alice", "bob"]), &store, None, None).await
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
#[tokio::test]
async fn a_duplicate_root_is_rejected_and_leaves_the_first_request_alone() {
    let store = sound_store();
    let mut state = ApplyState::new();
    let env = envelope(&two_top_views().await, &["alice", "bob"]);

    state
        .on_envelope("both-node", &dom(), &env, &interp(), &InMemoryContracts::new(), &hosted(&["alice", "bob"]), &store, None, None).await
        .unwrap()
        .expect("the first request is answered");
    let passed_before = state.pending(&dom(), &env.root_hash)
        .expect("the first request recorded a pending entry")
        .passed
        .len();
    assert_eq!(passed_before, 2, "both tops passed, so both are held for the verdict");

    let answer = state
        .on_envelope("both-node", &dom(), &env, &interp(), &InMemoryContracts::new(), &hosted(&["alice", "bob"]), &store, None, None).await
        .unwrap()
        .expect("the duplicate is refused, per view");
    assert!(answer.views.iter().all(|v| !v.approve));
    assert!(
        answer.views.iter().all(|v|
            v.reason.as_ref().map(|r| r.code) == Some(ReasonCode::DuplicateRequest)),
        "refused as a duplicate, not by a check"
    );

    // The one that matters: the live entry is untouched.
    let after = state.pending(&dom(), &env.root_hash).expect("the first request's entry survives");
    assert_eq!(after.passed.len(), passed_before,
        "the duplicate must not overwrite the first request's passed subtrees");
}

// ---------------------------------------------------------------------------
// §11's second phase: the verdict audit, over the same fixture.
// ---------------------------------------------------------------------------

/// Drive one envelope through phase one, so the state carries a `Pending` for
/// its root. Every test below needs one: `on_verdict` reads it, and a verdict
/// for a root with no pending entry is a different case entirely — the last
/// test here.
async fn answered(views: &[View], who: &[&str]) -> (ApplyState, ViewEnvelope) {
    let env = envelope(views, who);
    let mut state = ApplyState::new();
    state
        .on_envelope("node", &dom(), &env, &interp(), &InMemoryContracts::new(), &hosted(who), &sound_store(), None, None).await
        .unwrap()
        .expect("every fixture below hosts a confirming party, so there is an answer");
    (state, env)
}

/// The evidence an honest mediator carries for a request every participant
/// approved: every confirming party of every view this participant holds, each
/// approving.
///
/// **Built from `confirming_by_view` rather than written out**, because check 2
/// quantifies over exactly that map. A hand-written list would drift from the
/// fixture the first time `decompose` changes a view's shape, and drift here
/// reads as a passing audit rather than as a broken test.
fn honest_counted(state: &ApplyState, root: &Hash) -> Vec<CountedResponse> {
    let pending = state.pending(&dom(), root).expect("phase one recorded this root");
    pending
        .confirming_by_view
        .iter()
        .flat_map(|(h, parties)| {
            parties.iter().map(move |party| CountedResponse {
                view_hash: *h,
                party: party.clone(),
                // This node's own answer where it gave one, and a co-host's
                // where it did not: the audit refuses an entry in this node's
                // name that it never sent.
                participant: if pending.sent.iter().any(|e| e.view_hash == *h && e.parties.contains(party)) {
                    pending.node.clone()
                } else {
                    "co-host".into()
                },
                approve: true,
            })
        })
        .collect()
}

fn approve_verdict(root: Hash, counted: Vec<CountedResponse>) -> Verdict {
    Verdict { signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]), root_hash: root, approve: true, reason: None, counted, reject_view_hash: None }
}

/// §18.4's fourth item, and check 3. A response that never reached the mediator,
/// or reached it altered, shows up as a counted set that disagrees with what
/// this participant sent.
///
/// **The verdict alters this participant's answer rather than omitting it, and
/// that is what makes this test about check 3.** The plan specified an
/// omission. Measured 2026-09-07 against `audit_verdict`: check 2 quantifies
/// over every confirming party of every held view, and check 3 over this
/// participant's own answers, which are a strict subset. So an omission fails
/// check 2 first, and a test built on one would pass while pinning check 2 —
/// deleting check 3's loop would leave it green.
///
/// The alteration passes check 2 and fails check 3 alone: this participant
/// rejected top 1's two views and told the mediator so, and the verdict counts
/// those same views and parties as approving.
#[tokio::test]
async fn a_verdict_omitting_this_participants_own_answer_is_detected() {
    let mut views = two_top_views().await;
    corrupt(&mut views, 1);
    let (mut state, env) = answered(&views, &["alice", "bob"]).await;
    // Both polarities are present in what this participant sent: top 0's two
    // views approved and top 1's two did not.
    let sent = &state.pending(&dom(), &env.root_hash).expect("recorded").sent;
    assert!(sent.iter().any(|e| e.approve) && sent.iter().any(|e| !e.approve),
        "the fixture must carry both answers, or an altered one cannot be told from a dropped field");

    let verdict = approve_verdict(env.root_hash, honest_counted(&state, &env.root_hash));
    let settled = state.on_verdict(&dom(), &verdict).expect("this root was pending");

    assert_eq!(settled.rejected.as_ref().map(|r| r.code), Some(ReasonCode::VerdictEvidence),
        "the verdict carries an answer this participant did not give");
    assert!(settled.subtrees.is_empty(), "a failed audit writes nothing");
}

/// Check 1. A verdict cannot approve while an answer it counted rejects.
#[tokio::test]
async fn a_verdict_that_approves_while_a_counted_entry_rejects_is_rejected() {
    let (mut state, env) = answered(&two_top_views().await, &["alice", "bob"]).await;
    let mut counted = honest_counted(&state, &env.root_hash);
    counted[0].approve = false;

    let settled = state
        .on_verdict(&dom(), &approve_verdict(env.root_hash, counted))
        .expect("this root was pending");

    assert_eq!(settled.rejected.as_ref().map(|r| r.code), Some(ReasonCode::VerdictEvidence));
    assert!(settled.subtrees.is_empty(), "a failed audit writes nothing");
}

/// Check 2, over the views this participant holds.
///
/// **It hosts bob alone, and the omitted party is alice.** That is what makes
/// this test about check 2 rather than check 3: alice's answers are not among
/// this participant's own, so check 3 never reads the entry that is missing.
///
/// **The verdict still credits the view, and that is what keeps this about
/// check 2.** Design section 5 lets check 2 skip a view the verdict mentions
/// nowhere, and this view's only confirming party is alice — so dropping her
/// entry alone would leave the view uncredited and draw the skip rather than a
/// rejection. The decoy entry below keeps the view credited, so check 2's inner
/// loop runs and finds alice's approve missing.
#[tokio::test]
async fn a_verdict_omitting_a_confirming_party_of_a_held_view_is_rejected() {
    let views = two_top_views().await;
    let (mut state, env) = answered(&views, &["bob"]).await;
    // Top 0's core view is one bob witnesses and alice confirms.
    let alices = altcanton_validation::hash::view_hash(&views[0]);
    let mut counted: Vec<CountedResponse> = honest_counted(&state, &env.root_hash)
        .into_iter()
        .filter(|c| !(c.view_hash == alices && c.party == p("alice")))
        .collect();
    counted.push(CountedResponse { view_hash: alices, party: p("mallory"),
        participant: "mallory-node".into(), approve: true });

    let settled = state
        .on_verdict(&dom(), &approve_verdict(env.root_hash, counted))
        .expect("this root was pending");

    assert_eq!(settled.rejected.as_ref().map(|r| r.code), Some(ReasonCode::VerdictEvidence));
    assert!(settled.subtrees.is_empty(), "a failed audit writes nothing");
}

/// The positive case, and the control the three above need. A verdict whose
/// evidence agrees with what this participant holds and with what it sent
/// applies, and it applies every top that passed.
#[tokio::test]
async fn a_verdict_that_agrees_with_its_evidence_applies() {
    let (mut state, env) = answered(&two_top_views().await, &["alice", "bob"]).await;
    let verdict = approve_verdict(env.root_hash, honest_counted(&state, &env.root_hash));

    let settled = state.on_verdict(&dom(), &verdict).expect("this root was pending");

    assert!(settled.rejected.is_none(), "the audit passes: {:?}",
        settled.rejected.as_ref().map(|r| r.code));
    assert_eq!(settled.subtrees.len(), 2, "both tops passed, so both are written");
    assert!(settled.discarded.is_empty(), "nothing was discarded");
    assert_eq!(settled.submitters, submitters());
    assert_eq!(settled.root_hash, env.root_hash);
}

/// §11 and §16. §10 settles on the first rejection and stops reading, so a
/// reject verdict's `counted` is truncated by construction: this participant's
/// own later answers are legitimately absent from it.
///
/// **Without this test the own-answer check rejects every verdict it caused.**
/// This participant sends [reject, reject, approve, approve]; the mediator
/// counts the first rejection and settles. The verdict must come back carrying
/// its own reason, not `VerdictEvidence`.
#[tokio::test]
async fn a_rejected_batchs_later_entries_are_absent_and_that_is_not_tampering() {
    let mut views = two_top_views().await;
    // Top 0 is the one alice confirms, and it is the one that fails, so the
    // rejecting entry comes first in what this participant sends.
    corrupt(&mut views, 0);
    let (mut state, env) = answered(&views, &["alice", "bob"]).await;
    let sent = state.pending(&dom(), &env.root_hash).expect("recorded").sent.clone();
    assert!(!sent[0].approve && sent[3].approve,
        "the fixture must reject before it approves, or the truncation is not the one §10 makes");

    // §10's own evidence: the first rejecting answer, and nothing after it.
    let counted = vec![CountedResponse {
        view_hash: sent[0].view_hash,
        party: p("alice"),
        participant: "node".into(),
        approve: false,
    }];
    let verdict = Verdict { signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]),
        root_hash: env.root_hash,
        approve: false,
        reason: Some(ViewRejection::new(ReasonCode::ContractId, "a view failed its checks")),
        counted,
        reject_view_hash: None,
    };

    let settled = state.on_verdict(&dom(), &verdict).expect("this root was pending");

    assert_eq!(settled.rejected.as_ref().map(|r| r.code), Some(ReasonCode::ContractId),
        "the verdict's own reason reaches the caller, and the audit does not overwrite it");
    assert!(settled.subtrees.is_empty(), "a rejected request writes nothing");
}

/// **The accept in §19 point 15, pinned.** Recomputing §10's rule in full needs
/// the confirming parties of every view, and this participant holds informee
/// data only for the views it is an informee of. Every other view reaches it as
/// a hash, and nothing reads a party out of a hash.
///
/// So a counted entry for a view absent from `confirming_by_view` passes the
/// audit untouched. This test pins the concession rather than the guarantee,
/// and a reader who later closes the gap turns it red.
#[tokio::test]
async fn a_fabricated_approve_for_a_view_this_participant_does_not_hold_is_undetectable() {
    let (mut state, env) = answered(&two_top_views().await, &["alice", "bob"]).await;
    let mut counted = honest_counted(&state, &env.root_hash);
    let fabricated = Hash([0xab; 32]);
    assert!(!state.pending(&dom(), &env.root_hash).expect("recorded")
        .confirming_by_view.contains_key(&fabricated),
        "the fabricated hash must name no view this participant holds");
    counted.push(CountedResponse { view_hash: fabricated, party: p("carol"),
        participant: "carol-node".into(), approve: true });

    let settled = state
        .on_verdict(&dom(), &approve_verdict(env.root_hash, counted))
        .expect("this root was pending");

    assert!(settled.rejected.is_none(), "undetectable here: {:?}",
        settled.rejected.as_ref().map(|r| r.code));
    assert_eq!(settled.subtrees.len(), 2, "and so it applies");
}

/// A verdict naming a root this participant never had pending. A settled
/// verdict is addressed now, so normally no node sees one for a root it did not
/// answer; this is the root dropped here — a restart loses pending state — or
/// a `check_tree` rejection, which still broadcasts. Either way it has nothing
/// to write and nothing to release.
#[tokio::test]
async fn a_verdict_for_an_unknown_root_settles_nothing() {
    let (mut state, env) = answered(&two_top_views().await, &["alice", "bob"]).await;
    let unknown = Hash([0x77; 32]);
    assert_ne!(unknown, env.root_hash);

    let settled = state.on_verdict(&dom(), &approve_verdict(unknown, Vec::new()));

    assert!(settled.is_none(), "there is nothing to settle");
    // The one that matters: the live entry is untouched, so the verdict that
    // does name it still finds its subtrees.
    assert_eq!(state.pending(&dom(), &env.root_hash).expect("still pending").passed.len(), 2);
}

/// **§15's second criterion.** A conflicting pair of transactions produces one
/// commit and one reject, and both participants agree on which.
///
/// **Two states, not one, and that is the whole criterion.** A single
/// `ApplyState` shows a lock working, which
/// `a_second_request_touching_a_locked_contract_is_rejected_under_conflict`
/// already does. Agreement is a claim about two participants reading one verdict
/// stream, and 3b §6 recorded it as the limitation this criterion closes.
///
/// **The demo cannot show it, and §14 says why**: a conflicting pair needs two
/// concurrent requests, and the demo's five transactions run in sequence, so no
/// lock is ever contended. §14 then points at §16 for the test, and §16 does not
/// carry one — the review of 2026-09-06 found the gap between the two sections.
///
/// It needs no sequencer. Both states read the same two verdicts in the same
/// order, which is exactly what total sequencer order guarantees them.
#[tokio::test]
async fn a_conflicting_pair_commits_once_and_both_participants_agree_which() {
    let store = sound_store();
    let hosts = hosted(&["alice", "bob"]);
    // Two participants that both host both parties, so both hold every view of
    // both requests and neither has to concede anything.
    let mut first_node = ApplyState::new();
    let mut second_node = ApplyState::new();

    // Two requests, each consuming `a#0`. Different seeds, so different root
    // hashes: this is a conflict, not the duplicate path.
    let winner = envelope(&one_top_views(&a0(), "bob", 21).await, &["alice", "bob"]);
    let loser = envelope(&one_top_views(&a0(), "carol", 22).await, &["alice", "bob"]);
    assert_ne!(winner.root_hash, loser.root_hash);

    // Phase one, in the same order at both nodes. The first takes the lock on
    // `a#0`; the second finds it held.
    let mut answers = Vec::new();
    for state in [&mut first_node, &mut second_node] {
        let w = state.on_envelope("node", &dom(), &winner, &interp(), &InMemoryContracts::new(), &hosts, &store, None, None).await
            .unwrap().expect("it confirms the first request");
        let l = state.on_envelope("node", &dom(), &loser, &interp(), &InMemoryContracts::new(), &hosts, &store, None, None).await
            .unwrap().expect("it answers the second too, rejecting");
        assert!(w.views.iter().all(|v| v.approve), "the first request passes: {:?}",
            w.views.iter().map(|v| v.reason.as_ref().map(|r| r.code)).collect::<Vec<_>>());
        assert!(
            l.views.iter().any(|v|
                v.reason.as_ref().map(|r| r.code) == Some(ReasonCode::Conflict)),
            "check 8's own code, and not check 4's: {:?}",
            l.views.iter().map(|v| v.reason.as_ref().map(|r| r.code)).collect::<Vec<_>>()
        );
        answers.push((w, l));
    }

    // §10 approves the first and rejects the second. Both nodes read the same
    // two verdicts, in the same order.
    let approve = approve_verdict(winner.root_hash,
        honest_counted(&first_node, &winner.root_hash));
    let reject = Verdict { signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]),
        root_hash: loser.root_hash,
        approve: false,
        reason: Some(ViewRejection::new(ReasonCode::Conflict, "a participant reported a conflict")),
        counted: vec![CountedResponse {
            view_hash: answers[0].1.views[0].view_hash,
            party: answers[0].1.views[0].parties[0].clone(),
            participant: answers[0].1.sender.clone(),
            approve: false,
        }],
        reject_view_hash: None,
    };

    let mut settled = Vec::new();
    for state in [&mut first_node, &mut second_node] {
        let w = state.on_verdict(&dom(), &approve).expect("both nodes answered the first request");
        let l = state.on_verdict(&dom(), &reject).expect("and the second");
        settled.push((w, l));
    }

    // The criterion: one commit, one reject, and the two nodes agree on which.
    for (i, (w, l)) in settled.iter().enumerate() {
        assert!(w.rejected.is_none(), "node {i} commits the first request: {:?}",
            w.rejected.as_ref().map(|r| r.code));
        assert_eq!(w.subtrees.len(), 1, "node {i} writes the first request's one top");
        assert_eq!(l.rejected.as_ref().map(|r| r.code), Some(ReasonCode::Conflict),
            "node {i} rejects the second under the verdict's own reason");
        // **A control, and measured to be one.** The loser's single top failed
        // check 8 in phase one, so its `passed` was already empty and this
        // cannot fail: writing the passed subtrees even on a reject reddens four
        // other tests in this file and leaves this one green. It stays because
        // it states the intent, and the assertion above it is what has teeth.
        assert!(l.subtrees.is_empty(), "node {i} writes nothing for the rejected request");
    }
    assert_eq!(settled[0].0.root_hash, settled[1].0.root_hash,
        "both nodes committed the same transaction");
    assert_eq!(settled[0].1.root_hash, settled[1].1.root_hash,
        "and rejected the same one");
}

/// **Design section 5.** A verdict that credits this participant with fewer
/// views than it was sent means two party maps disagree. It costs that view,
/// not the transaction: without this, one wrong `--party-map` line makes a node
/// reject everything while the network commits, and the reason code says
/// `verdict_evidence` rather than naming the cause.
#[tokio::test]
async fn a_view_the_verdict_omits_is_dropped_and_the_rest_applies() {
    let views = two_top_views().await;
    // **alice alone, and the reason is the shape section 5 describes.** The skew
    // sends this node a view naming none of its own parties, so it holds that
    // view and never answers for it. A node hosting every party answers for
    // every view it holds, and dropping one of those trips check 3 — a different
    // defect, and not the one this test is about.
    let (mut state, env) = answered(&views, &["alice"]).await;
    let all = honest_counted(&state, &env.root_hash);
    let pending = state.pending(&dom(), &env.root_hash).expect("recorded");
    let answered_views: BTreeSet<Hash> = pending.sent.iter().map(|e| e.view_hash).collect();
    let dropped = pending.confirming_by_view.keys()
        .find(|h| !answered_views.contains(h)).copied()
        .expect("the fixture must hold a view it does not answer for");
    // Every entry the mediator would send if it credited this participant with
    // one view fewer, which is what a submitter/synchronizer map skew produces.
    let counted: Vec<CountedResponse> =
        all.iter().filter(|c| c.view_hash != dropped).cloned().collect();
    // The fixture must actually lose something, or the assertions below hold
    // for a transaction that was never narrowed.
    assert!(counted.len() < all.len(), "the fixture must omit at least one entry");

    let settled = state.on_verdict(&dom(), &approve_verdict(env.root_hash, counted))
        .expect("this root was pending");

    assert!(settled.rejected.is_none(),
        "an omitted view costs that view, not the transaction: {:?}", settled.rejected);
    assert_eq!(settled.omitted, vec![dropped], "the omitted view is named for the warning");
    assert!(!settled.subtrees.is_empty(), "the views the verdict did credit still apply");
    // **This is the number the client's outcome turns on.** `run.rs` hands
    // `apply_views` `discarded.len() + dropped_views`, and `apply_views` reads
    // zero as `Applied`. A node that dropped a whole top and reported `Applied`
    // would tell its client a strictly partial projection was the whole
    // transaction; `PartiallyApplied` exists for exactly this.
    assert!(settled.dropped_views > 0,
        "the dropped top's views must be counted, or the outcome reads Applied");
    assert!(settled.discarded.len() + settled.dropped_views > 0,
        "and the sum run.rs passes must be non-zero, which is the PartiallyApplied branch");
}

/// **Check 3 keeps its grip where check 2 let go, and this is the test that says
/// so.** Design section 5 lets check 2 skip a view the verdict credits nowhere,
/// because two party maps disagreeing produces that shape and rejecting for it
/// would diverge the ledger over one misconfigured line. **That reason does not
/// reach a view this participant answered for.** It answers only where it hosts
/// a confirming party of the view; `run.rs` declares that set on subscribe and
/// `service.rs` refuses the subscription unless it equals the synchronizer's
/// map, which is the map the mediator builds `recipients` from. So the only
/// thing that drops such a view is a mediator dropping one it should have
/// credited, and §18.4 item 4 is what catches that.
///
/// A review pass proposed extending check 2's skip to check 3 on 2026-09-09.
/// The pilot refused it, because it would delete the detector for the easier
/// attack: dropping every entry for a view rather than altering one.
/// **Re-read this when #110 lands** — once topology is a ledger the subscribe
/// guard's sequence 0 and the mediator's request sequence can disagree, and a
/// benign cause reappears.
#[tokio::test]
async fn a_verdict_dropping_every_entry_for_an_answered_view_is_rejected() {
    let views = two_top_views().await;
    let (mut state, env) = answered(&views, &["alice", "bob"]).await;
    // A whole top, because that is the granularity a mediator addresses at:
    // `collect_tops` gives a recipient a maximal view with its whole subtree.
    let dropped: BTreeSet<Hash> = views_in_order(&env.tops[0].view)
        .into_iter()
        .map(altcanton_validation::hash::view_hash)
        .collect();
    {
        let pending = state.pending(&dom(), &env.root_hash).expect("phase one recorded this root");
        // **Both guards, and neither is decoration.** Without the first, check 3
        // never reads a dropped view and the rejection below would come from
        // somewhere else. Without the second, the fixture would not be the
        // shape check 2 tolerates, and this test would not be about the
        // asymmetry at all.
        assert!(pending.sent.iter().any(|e| dropped.contains(&e.view_hash)),
            "this participant must have answered for a dropped view, or check 3 is vacuous");
        assert!(dropped.iter().all(|h| pending.confirming_by_view.contains_key(h)),
            "it must hold every dropped view, or check 2 never sees the omission");
    }
    let counted: Vec<CountedResponse> = honest_counted(&state, &env.root_hash)
        .into_iter()
        .filter(|c| !dropped.contains(&c.view_hash))
        .collect();

    let settled = state
        .on_verdict(&dom(), &approve_verdict(env.root_hash, counted))
        .expect("this root was pending");

    let r = settled.rejected.as_ref().expect("a dropped own answer is evidence of a tampered verdict");
    assert_eq!(r.code, ReasonCode::VerdictEvidence);
    // **The detail is what says check 3 fired rather than check 2.** Check 2
    // skips first and says "counts no approve for a confirming party"; only
    // check 3 names this participant's own answer.
    assert!(r.detail.contains("own answer"),
        "check 3 must be the gate that fired, not check 2: {}", r.detail);
    assert!(settled.subtrees.is_empty(), "a failed audit writes nothing");
    assert!(settled.omitted.is_empty(),
        "a rejected verdict reports no omissions: the transaction is refused whole");
}

/// **Issue #117, measured and then fixed.** A participant can hold a contract
/// lock for a root the mediator addresses it no verdict for. §7.1's settlement
/// notice is what releases it.
///
/// **What this settles.** The verdict-privacy design twice claimed such a
/// participant "holds no contract lock", on the grounds that a view which locks
/// a contract names a party its holder hosts. `consumed_and_held`
/// (`altcanton-validation::locks`) does not read parties at all — it keeps a
/// consumed contract when this participant's *store* holds it. This test runs
/// the two halves against one fixture rather than arguing them.
///
/// **The shape.** `skewed-node` hosts carol, and carol takes no part in this
/// transaction. The submitting node's `--party-map` wrongly places alice on it,
/// so it receives alice's envelope. The synchronizer's map places alice and bob
/// elsewhere, so the mediator addresses `skewed-node` nothing.
///
/// **The one link this takes as given** is that the node's store holds a#0.
/// §6.5 is how that happens without any misconfiguration: `collect_tops`
/// addresses a maximal view with its whole subtree, so a recipient writes
/// contracts whose stakeholders it does not host. `sound_store` is that
/// fixture, and this test does not re-derive it.
///
/// **Why it needed a fix.** `on_verdict` was the only production caller of
/// `LockRegistry::release` — measured with `rg 'locks\.release' crates` — so
/// with no verdict there was no release, and `LockRegistry` has no expiry. The
/// contract stayed dead on that node for the process's life. On `main` this
/// could not happen: the verdict broadcast, so every node holding that root
/// released. This branch introduced it, and `on_settlement_notice` closes it.
#[tokio::test]
async fn a_settlement_notice_frees_a_lock_the_mediator_addressed_no_verdict_for() {
    let views = two_top_views().await;
    let store = sound_store();

    // Phase one, on a node hosting a party this transaction never names.
    let mut state = ApplyState::new();
    let env = envelope(&views, &["alice"]);
    let answer = state
        .on_envelope("skewed-node", &dom(), &env, &interp(), &InMemoryContracts::new(), &hosted(&["carol"]), &store, None, None).await
        .unwrap();
    assert!(answer.is_none(),
        "it confirms no view here, so §11 gives it nothing to say: {answer:?}");
    assert!(state.pending(&dom(), &env.root_hash).is_some(),
        "it still records a Pending, which is what waits for a verdict");

    // **The lock, read through its effect.** `ApplyState` keeps its registry
    // private, so a later transaction consuming the same contract is how the
    // lock is observable at all — and it is also the harm.
    let second = envelope(&one_top_views(&a0(), "bob", 12).await, &["alice", "bob"]);
    assert_ne!(second.root_hash, env.root_hash, "otherwise this is the duplicate path");

    // **The control, and without it the assertion below pins nothing.** The
    // same second envelope against a state holding no lock must be approved.
    // Otherwise a `Conflict` could be coming from check 4's consistency rules
    // rather than from check 8 reading the registry.
    let mut clean = ApplyState::new();
    let free = clean
        .on_envelope("clean-node", &dom(), &second, &interp(), &InMemoryContracts::new(), &hosted(&["alice", "bob"]), &store, None, None).await
        .unwrap()
        .expect("alice confirms it, so there is an answer");
    assert!(free.views.iter().all(|v| v.approve),
        "with nothing locked this envelope passes: {:?}",
        free.views.iter().map(|v| v.reason.as_ref().map(|r| r.code)).collect::<Vec<_>>());

    let blocked = state
        .on_envelope("skewed-node", &dom(), &second, &interp(), &InMemoryContracts::new(), &hosted(&["alice", "bob"]), &store, None, None).await
        .unwrap()
        .expect("alice confirms it, so there is an answer");
    assert!(blocked.views.iter().any(|v|
        v.reason.as_ref().map(|r| r.code) == Some(ReasonCode::Conflict)),
        "the first request holds a#0, so check 8 refuses this one: {:?}",
        blocked.views.iter().map(|v| v.reason.as_ref().map(|r| r.code)).collect::<Vec<_>>());

    // The other half: the mediator, over the same transaction, addresses this
    // node nothing. alice and bob are hosted, so `check_tree` would accept the
    // tree and the aggregation would run normally for p1 and p2.
    let tree = informee_tree(&views, &submitters(), LT);
    let topo = Topology::from_pairs([
        (p("alice"), "p1".to_string()),
        (p("bob"), "p2".to_string()),
        (p("carol"), "skewed-node".to_string()),
    ]);
    let agg = Aggregator::start("mediator", &altcanton_model::DomainId::default_domain(), &tree, &topo, 10, 0, 5, 1_000, 500);
    assert!(agg.recipients().contains_key("p1") && agg.recipients().contains_key("p2"),
        "the honest recipients are addressed, or this fixture proves nothing");
    assert!(!agg.recipients().contains_key("skewed-node"),
        "carol is no informee of this transaction, so no verdict is addressed to its host");

    // **The fix, on the same fixture.** The notice broadcasts beside those
    // addressed verdicts, so this node drops the entry and frees a#0.
    let notice = SettlementNotice { signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]), root_hash: env.root_hash, rejected: None };
    assert!(state.on_settlement_notice(&dom(), &notice),
        "the notice must find the entry it is for, or it released nothing");
    assert!(state.pending(&dom(), &env.root_hash).is_none(), "and the entry is gone");

    // **A third root, not `second` again.** A refused envelope still records its
    // own root as pending — `locks.take` runs with an empty contract list when
    // every view failed — so resubmitting `second` draws `DuplicateRequest` and
    // would prove nothing about the lock.
    let third = envelope(&one_top_views(&a0(), "bob", 13).await, &["alice", "bob"]);
    assert_ne!(third.root_hash, second.root_hash);
    let freed = state
        .on_envelope("skewed-node", &dom(), &third, &interp(), &InMemoryContracts::new(), &hosted(&["alice", "bob"]), &store, None, None).await
        .unwrap()
        .expect("alice confirms it, so there is an answer");
    assert!(freed.views.iter().all(|v| v.approve),
        "a#0 is free now, so a fresh request consuming it passes: {:?}",
        freed.views.iter().map(|v| v.reason.as_ref().map(|r| r.code)).collect::<Vec<_>>());
}

/// **A notice must never be read as a verdict, nor a verdict as a notice.**
/// `run.rs` tries the verdict decode first and falls through, so the two shapes
/// carry the whole discrimination. A notice read as a verdict would be a
/// reject with no reason, and every node would discard a transaction the
/// network committed.
#[test]
fn a_settlement_notice_does_not_decode_as_a_verdict() {
    use altcanton_proto::confirmation as codec;
    let root = Hash([7; 32]);

    // **Both states of `rejected`, per the fixture rule.** A `None`-only
    // fixture is what a dropped field decodes to, so it would prove nothing
    // about the outcome travelling.
    for rejected in [None, Some(ReasonCode::Conflict)] {
        let n = SettlementNotice { signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]), root_hash: root, rejected };
        let bytes = codec::encode_settlement_notice_bytes(&n);
        assert!(codec::decode_verdict_bytes(&bytes).is_err(),
            "a notice's 7-byte `kind` sits where a verdict's 32-byte root hash goes");
        assert_eq!(codec::decode_settlement_notice_bytes(&bytes).unwrap(), n);
    }

    let verdict = codec::encode_verdict_bytes(&approve_verdict(root, vec![]));
    assert!(codec::decode_settlement_notice_bytes(&verdict).is_err(),
        "a verdict carries no `settled` tag, so it is not a notice");
}

/// **The invariant the two-pass ordering in `run.rs` rests on.** The mediator
/// sends the addressed verdicts and the broadcast notice in one batch, so a
/// node receives both in one delivery. `run.rs` drains every verdict first and
/// the notices after, and this is why that is safe: once `on_verdict` has taken
/// a root, the notice for it finds nothing and changes nothing.
///
/// **It does not pin the order itself.** Reversing the two passes in `run.rs`
/// would drop the `Pending` before the verdict read it, and no test here can
/// see that — the loop needs a store and a stream. Issue #120 carries the
/// Docker-backed test that would.
#[tokio::test]
async fn a_notice_after_its_verdict_changes_nothing() {
    let views = two_top_views().await;
    let (mut state, env) = answered(&views, &["alice", "bob"]).await;

    let settled = state
        .on_verdict(&dom(), &approve_verdict(env.root_hash, honest_counted(&state, &env.root_hash)))
        .expect("this root was pending");
    assert!(settled.rejected.is_none(), "{:?}", settled.rejected);
    // Without this the assertion below would hold for a verdict that applied
    // nothing, which is not the case this test is about.
    assert!(!settled.subtrees.is_empty(), "the verdict applied this transaction");

    let notice = SettlementNotice { signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]), root_hash: env.root_hash, rejected: None };
    assert!(!state.on_settlement_notice(&dom(), &notice),
        "the verdict already took this root, so the notice reports no release");
    assert!(state.pending(&dom(), &env.root_hash).is_none(), "and there is nothing left to take");

    // And a second verdict for the same root finds nothing either, which is
    // what says the notice did not resurrect the entry.
    assert!(state.on_verdict(&dom(), &approve_verdict(env.root_hash, vec![])).is_none(),
        "the root is settled once, whichever message got there first");
}

/// Issue #121. **A top the verdict drops writes nothing, so a kept top
/// consuming its create tolerated an input, and §19 point 5 names it.**
///
/// Computing the set in phase one cannot see this. Both tops pass every local
/// check here — measured 2026-09-10, `passed=2` and `dropped=0` — so the verdict
/// is the only thing that drops root 0.
#[tokio::test]
async fn a_top_the_verdict_drops_leaves_its_create_named_as_tolerated() {
    let (views, minted) = token_views().await;
    let who = hosted(&["alice"]);
    let env = envelope_for(&views, &token_submitters(), LT, &who);
    assert_eq!(env.tops.len(), 2, "alice holds the mint and the transfer as two tops");

    let mut state = ApplyState::new();
    let answer = state
        .on_envelope("alice-node", &dom(), &env, &token_interp(), &InMemoryContracts::new(), &who, &FakeStore::new(), None, None).await
        .unwrap()
        .expect("alice confirms the transfer view");
    assert_eq!(answer.views.len(), 1,
        "alice is a plain informee of the mint, so she answers for the transfer alone");

    // **Root 0's view by hash, and never by 'the view this node did not answer
    // for'.** Measured 2026-09-10: that heuristic matches two views here, root
    // 0's and root 1's subview, because the subview confirms only through acme.
    // Omitting the subview instead would drop root 1, leave root 0 written, and
    // empty the tolerated set for the wrong reason.
    let root0 = altcanton_validation::hash::view_hash(&views[0]);
    let all = honest_counted(&state, &env.root_hash);
    let counted: Vec<CountedResponse> =
        all.iter().filter(|c| c.view_hash != root0).cloned().collect();
    assert!(counted.len() < all.len(), "the fixture must omit at least one entry");

    let settled = state
        .on_verdict(&dom(), &approve_verdict(env.root_hash, counted))
        .expect("this root was pending");

    assert!(settled.rejected.is_none(),
        "an omitted view costs that view, not the transaction: {:?}", settled.rejected);
    assert_eq!(settled.omitted, vec![root0], "the verdict credits this node with no such view");
    assert!(!settled.subtrees.is_empty(),
        "the transfer still applies, or nothing tolerated anything");
    assert_eq!(settled.tolerated, vec![minted],
        "the transfer consumes a contract the dropped top created");
}

/// **A rejected verdict tolerates nothing, because it writes nothing.**
///
/// `run.rs` writes the tolerated warning at line 194 and reads
/// `settled.rejected` at line 209, so a non-empty set on this path makes that
/// line say a view was applied when none was.
///
/// **The fixture must be the corrupted one.** Measured 2026-09-10: on the plain
/// fixture `Pending.dropped` is empty, so the intersection is empty whatever
/// `written` holds, and this test cannot fail.
#[tokio::test]
async fn a_reject_verdict_tolerates_nothing_because_it_writes_nothing() {
    let (views, _minted) = token_views_with_a_locally_failing_top().await;
    let who = hosted(&["alice"]);
    let env = envelope_for(&views, &token_submitters(), LT, &who);
    let mut state = ApplyState::new();
    state
        .on_envelope("alice-node", &dom(), &env, &token_interp(), &InMemoryContracts::new(), &who, &FakeStore::new(), None, None).await
        .unwrap()
        .expect("alice confirms the transfer view");

    let settled = state
        .on_verdict(&dom(), &Verdict { signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]),
            root_hash: env.root_hash,
            approve: false,
            reason: Some(ViewRejection::new(ReasonCode::Conflict, "the network rejected it")),
            counted: Vec::new(),
            reject_view_hash: None,
        })
        .expect("this root was pending");

    assert!(settled.rejected.is_some(), "the verdict rejects");
    assert!(settled.subtrees.is_empty(), "so nothing is written");
    assert!(settled.tolerated.is_empty(),
        "and nothing is tolerated: {:?}", settled.tolerated);
}

/// **A top this node's own checks dropped leaves its create named too.**
///
/// This is the local path, and issue #112 called it untestable: it needs one
/// transaction where one view creates a contract another view consumes, and no
/// example contract expresses that inside a single choice body. Two root
/// commands do, because `resolve` reads the in-transaction table before the
/// store.
///
/// **Green against the code this branch replaced**, because the old per-view
/// question happens to be right on this path. Its sabotage is what proves it.
#[tokio::test]
async fn a_top_this_node_dropped_leaves_its_create_named_as_tolerated() {
    let (views, minted) = token_views_with_a_locally_failing_top().await;
    let who = hosted(&["alice"]);
    let env = envelope_for(&views, &token_submitters(), LT, &who);
    let mut state = ApplyState::new();
    state
        .on_envelope("alice-node", &dom(), &env, &token_interp(), &InMemoryContracts::new(), &who, &FakeStore::new(), None, None).await
        .unwrap()
        .expect("alice confirms the transfer view");
    let pending = state.pending(&dom(), &env.root_hash).expect("phase one recorded this root");
    assert_eq!(pending.passed.len(), 1, "root 0 failed check 7, so only the transfer passed");
    assert_eq!(pending.dropped.len(), 1, "and root 0's effects are kept for phase two");

    let settled = state
        .on_verdict(&dom(), &approve_verdict(env.root_hash, honest_counted(&state, &env.root_hash)))
        .expect("this root was pending");

    assert!(settled.rejected.is_none(), "{:?}", settled.rejected);
    assert!(!settled.subtrees.is_empty(), "the transfer applies");
    assert_eq!(settled.tolerated, vec![minted],
        "the transfer consumes a contract the locally dropped top created");
}

// ---- Piece 2a: one worker, several domains ----------------------------------

fn named(d: &str) -> altcanton_model::DomainId { altcanton_model::DomainId::new(d).unwrap() }

/// **Each domain has its own mediator, and a root hash names no domain.** A
/// verdict delivered on another domain — its mediator settling a copy of this
/// request replayed there — must not settle the request pending here, or this
/// node would apply or drop it on a verdict its own mediator never reached.
#[tokio::test]
async fn a_verdict_delivered_on_another_domain_does_not_settle_a_request_pending_here() {
    let (mut state, env) = answered(&two_top_views().await, &["alice", "bob"]).await;
    let verdict = approve_verdict(env.root_hash, honest_counted(&state, &env.root_hash));

    assert!(state.on_verdict(&named("domain-b"), &verdict).is_none(),
        "another domain's verdict names no request pending on that domain");
    assert!(state.pending(&dom(), &env.root_hash).is_some(), "the request pending here is untouched");

    let settled = state.on_verdict(&dom(), &verdict).expect("its own domain's verdict settles it");
    assert!(settled.rejected.is_none());
    assert_eq!(settled.subtrees.len(), 2);
}

/// The same for a settlement notice, which releases locks: another domain's
/// notice must leave this domain's entry and its locks in place.
///
/// **The lock is read through its effect**, as
/// `a_settlement_notice_frees_a_lock_the_mediator_addressed_no_verdict_for`
/// reads it: a later request consuming a#0 draws `conflict` while it is held.
#[tokio::test]
async fn a_settlement_notice_from_another_domain_releases_nothing_here() {
    let (mut state, env) = answered(&two_top_views().await, &["alice", "bob"]).await;
    let notice = SettlementNotice { signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]), root_hash: env.root_hash, rejected: None };
    assert!(!state.on_settlement_notice(&named("domain-b"), &notice));
    assert!(state.pending(&dom(), &env.root_hash).is_some());

    let second = envelope(&one_top_views(&a0(), "bob", 12).await, &["alice", "bob"]);
    let blocked = state
        .on_envelope("node", &dom(), &second, &interp(), &InMemoryContracts::new(), &hosted(&["alice", "bob"]), &sound_store(), None, None).await
        .unwrap()
        .expect("alice confirms it, so there is an answer");
    assert!(blocked.views.iter().any(|v|
        v.reason.as_ref().map(|r| r.code) == Some(ReasonCode::Conflict)),
        "a#0 is still locked by the request pending here: {:?}",
        blocked.views.iter().map(|v| v.reason.as_ref().map(|r| r.code)).collect::<Vec<_>>());

    assert!(state.on_settlement_notice(&dom(), &notice), "its own domain's notice releases it");
}

/// **A root in flight on one domain is refused on another, before validation.**
/// No honest request is ordered twice, so the second copy is a replay. The
/// refusal records nothing for the second domain, so its mediator's verdict
/// later finds no entry to settle.
#[tokio::test]
async fn a_root_in_flight_on_one_domain_is_refused_on_another() {
    let (mut state, env) = answered(&two_top_views().await, &["alice", "bob"]).await;
    let answer = state
        .on_envelope("node", &named("domain-b"), &env, &interp(), &InMemoryContracts::new(), &hosted(&["alice", "bob"]),
            &sound_store(), None, None).await
        .unwrap()
        .expect("the copy is refused, per view");
    assert!(answer.views.iter().all(|v|
        !v.approve && v.reason.as_ref().map(|r| r.code) == Some(ReasonCode::DuplicateRequest)));
    assert!(state.pending(&named("domain-b"), &env.root_hash).is_none());
    assert!(state.pending(&dom(), &env.root_hash).is_some());
}

/// **The recipient's domain check, end to end through phase one.** The store
/// holds both inputs on the default domain, and the request arrives on another.
/// Every view this node confirms is refused as `wrong_domain`, and nothing is
/// held for the verdict.
#[tokio::test]
async fn a_request_naming_a_contract_held_on_another_domain_is_refused() {
    let env = envelope(&two_top_views().await, &["alice", "bob"]);
    let mut state = ApplyState::new();
    let answer = state
        .on_envelope("node", &named("domain-b"), &env, &interp(), &InMemoryContracts::new(), &hosted(&["alice", "bob"]),
            &sound_store(), None, None).await
        .unwrap()
        .expect("it confirms views, so it answers");
    assert!(!answer.views.is_empty());
    assert!(answer.views.iter().all(|v|
        !v.approve && v.reason.as_ref().map(|r| r.code) == Some(ReasonCode::WrongDomain)),
        "every view is refused for its domain: {:?}",
        answer.views.iter().map(|v| v.reason.as_ref().map(|r| r.code)).collect::<Vec<_>>());
    let pending = state.pending(&named("domain-b"), &env.root_hash).expect("phase one recorded it");
    assert!(pending.passed.is_empty(), "no top passed, so nothing is held for the verdict");
}

// ---------------------------------------------------------------------------
// Piece 6-2: H9's write rule and H10's audit.
// ---------------------------------------------------------------------------

use altcanton_participant::apply::{Hosted, VoteRule};

/// A node hosting `who`, confirming for each, where each party of `rules`
/// settles at `t` of the named hosts.
fn hosted_with(who: &[&str], rules: &[(&str, u32, &[&str])]) -> Hosted {
    Hosted { all: hosted(who), confirming: hosted(who),
        rules: rules.iter().map(|(party, t, hosts)| (p(party), VoteRule { threshold: *t,
            confirmers: hosts.iter().map(|h| h.to_string()).collect() })).collect() }
}

/// Phase one at "node" under `h`, over the two-top fixture.
async fn answered_with(views: &[View], who: &[&str], h: Hosted) -> (ApplyState, ViewEnvelope) {
    let env = envelope(views, who);
    let mut state = ApplyState::new();
    state.on_envelope("node", &dom(), &env, &interp(), &InMemoryContracts::new(), &h, &sound_store(),
        None, None).await.unwrap().expect("an answer");
    (state, env)
}

/// Every confirming party of every held view approved by each of `hosts`.
fn counted_by(state: &ApplyState, root: &Hash, hosts: &[&str]) -> Vec<CountedResponse> {
    let pending = state.pending(&dom(), root).expect("recorded");
    pending.confirming_by_view.iter().flat_map(|(h, parties)| parties.iter().flat_map(move |party|
        hosts.iter().map(move |host| CountedResponse { view_hash: *h, party: party.clone(),
            participant: host.to_string(), approve: true }))).collect()
}

/// **H10, check 1: a counted dissent beside `t` approves is an outvote, not
/// tampering.** The sabotage row restores piece 3's "no non-approving entry"
/// rule, and this reddens.
#[tokio::test]
async fn an_approve_carrying_one_counted_dissent_and_t_approves_passes_the_audit() {
    let rules: &[(&str, u32, &[&str])] = &[("alice", 2, &["node", "n2", "n3"]), ("bob", 2, &["node", "n2", "n3"])];
    let (mut state, env) = answered_with(&two_top_views().await, &["alice", "bob"],
        hosted_with(&["alice", "bob"], rules)).await;
    let mut counted = counted_by(&state, &env.root_hash, &["node", "n3"]);
    let dissent = CountedResponse { participant: "n2".into(), approve: false, ..counted[0].clone() };
    counted.insert(1, dissent);
    let settled = state.on_verdict(&dom(), &approve_verdict(env.root_hash, counted)).expect("pending");
    assert!(settled.rejected.is_none(), "{:?}", settled.rejected);
    assert_eq!(settled.subtrees.len(), 2);
}

/// **H10, check 2: `t - 1` approves for a held view is evidence**, even when
/// every one of them is genuine.
#[tokio::test]
async fn an_approve_with_too_few_approves_for_a_party_is_evidence() {
    let rules: &[(&str, u32, &[&str])] = &[("alice", 2, &["node", "n2", "n3"]), ("bob", 1, &["node"])];
    let (mut state, env) = answered_with(&two_top_views().await, &["alice", "bob"],
        hosted_with(&["alice", "bob"], rules)).await;
    let counted = counted_by(&state, &env.root_hash, &["node"]);
    let settled = state.on_verdict(&dom(), &approve_verdict(env.root_hash, counted)).expect("pending");
    let r = settled.rejected.expect("alice needs two approves");
    assert_eq!(r.code, ReasonCode::VerdictEvidence);
    assert!(r.detail.contains("too few approves"), "{}", r.detail);
}

/// **H10: a counted entry from a host that does not confirm for its party is
/// evidence**, so a mediator cannot pad a threshold with an observer's name.
#[tokio::test]
async fn a_counted_entry_from_a_host_that_does_not_confirm_is_evidence() {
    let rules: &[(&str, u32, &[&str])] = &[("alice", 1, &["node"]), ("bob", 1, &["node"])];
    let (mut state, env) = answered_with(&two_top_views().await, &["alice", "bob"],
        hosted_with(&["alice", "bob"], rules)).await;
    let mut counted = counted_by(&state, &env.root_hash, &["node"]);
    counted.push(CountedResponse { participant: "watcher".into(), ..counted[0].clone() });
    let settled = state.on_verdict(&dom(), &approve_verdict(env.root_hash, counted)).expect("pending");
    let r = settled.rejected.expect("watcher confirms for nobody");
    assert!(r.detail.contains("does not confirm"), "{}", r.detail);
}

/// **H10, check 3, question 9: an absent own answer is no evidence** when the
/// party reached its threshold without it. What is present must still be
/// this node's answer unchanged.
#[tokio::test]
async fn a_party_settled_without_this_hosts_answer_passes_and_an_altered_one_does_not() {
    let rules: &[(&str, u32, &[&str])] = &[("alice", 2, &["node", "n2", "n3"]), ("bob", 2, &["node", "n2", "n3"])];
    let views = two_top_views().await;
    let (mut state, env) = answered_with(&views, &["alice", "bob"],
        hosted_with(&["alice", "bob"], rules)).await;
    let counted = counted_by(&state, &env.root_hash, &["n2", "n3"]);
    let settled = state.on_verdict(&dom(), &approve_verdict(env.root_hash, counted)).expect("pending");
    assert!(settled.rejected.is_none(), "{:?}", settled.rejected);

    let (mut state, env) = answered_with(&views, &["alice", "bob"],
        hosted_with(&["alice", "bob"], rules)).await;
    let mut counted = counted_by(&state, &env.root_hash, &["n2", "n3"]);
    counted.push(CountedResponse { participant: "node".into(), approve: false, ..counted[0].clone() });
    let settled = state.on_verdict(&dom(), &approve_verdict(env.root_hash, counted)).expect("pending");
    let r = settled.rejected.expect("node approved, and the verdict says it rejected");
    assert!(r.detail.contains("alters this participant's own answer"), "{}", r.detail);
}

/// alice and bob each settled by one approve, from this node or from n2.
fn co_hosted() -> Hosted {
    hosted_with(&["alice", "bob"], &[("alice", 1, &["node", "n2"]), ("bob", 1, &["node", "n2"])])
}

/// **H9 needs every blocking check to run after check 5 fails.** The second
/// request fails check 5, and its consume of alice's contract, which the first request
/// holds, also fails check 8. An approving verdict must not write it. The
/// sabotage row that skips the later checks after check 5 reddens this.
#[tokio::test]
async fn a_top_failing_check_five_and_a_blocking_check_is_not_written() {
    let store = sound_store();
    let mut state = ApplyState::new();
    let first = envelope(&two_top_views().await, &["alice", "bob"]);
    state.on_envelope("node", &dom(), &first, &interp(), &InMemoryContracts::new(), &co_hosted(), &store, None, None)
        .await.unwrap().expect("the first request is answered");
    let second = envelope_for(&one_top_views(&a0(), "bob", 12).await, &[p("bob")], LT, &hosted(&["alice", "bob"]));
    let answer = state.on_envelope("node", &dom(), &second, &interp(), &InMemoryContracts::new(), &co_hosted(),
        &store, None, None).await.unwrap().expect("an answer");
    assert!(answer.views.iter().any(|v| v.reason.as_ref().map(|r| r.code) == Some(ReasonCode::RootAuthorization)),
        "the fixture must fail check 5: {:?}", answer.views);
    let counted = counted_by(&state, &second.root_hash, &["n2"]);
    let settled = state.on_verdict(&dom(), &approve_verdict(second.root_hash, counted)).expect("pending");
    assert!(settled.rejected.is_none(), "{:?}", settled.rejected);
    assert!(settled.subtrees.is_empty(), "a top holding a conflict is never written");
    assert!(settled.overruled.is_empty());
    assert!(!settled.discarded.is_empty(), "and its failure is warned about");
}

/// **Every counted entry in this node's name must be its own answer**, not
/// only the first: a mediator that counts this host's reject and then a forged
/// approve in its name would otherwise reach alice's threshold of one with it.
#[tokio::test]
async fn a_verdict_counting_this_host_twice_is_evidence() {
    let views = two_top_views().await;
    let env = envelope_for(&views, &[p("bob")], LT, &hosted(&["alice", "bob"]));
    let mut state = ApplyState::new();
    let sole = hosted_with(&["alice", "bob"], &[("alice", 1, &["node"]), ("bob", 1, &["node"])]);
    let answer = state.on_envelope("node", &dom(), &env, &interp(), &InMemoryContracts::new(), &sole,
        &sound_store(), None, None).await.unwrap().expect("an answer");
    assert!(answer.views.iter().any(|v| !v.approve), "the fixture must reject a view");
    let mut counted = Vec::new();
    for v in &answer.views {
        for party in &v.parties {
            let c = CountedResponse { view_hash: v.view_hash, party: party.clone(), participant: "node".into(),
                approve: v.approve };
            if !v.approve { counted.push(c.clone()); }
            counted.push(CountedResponse { approve: true, ..c });
        }
    }
    let settled = state.on_verdict(&dom(), &approve_verdict(env.root_hash, counted)).expect("pending");
    let r = settled.rejected.expect("node rejected, and a second entry says it approved");
    assert!(r.detail.contains("alters this participant's own answer"), "{}", r.detail);
}

/// **A party without a vote rule is settled by its sole host**, as before
/// piece 6: its own answer must be present, and no dissent may stand beside an
/// approve credited to some other name. A reassignment's pending holds no rule
/// until 6-3.
#[tokio::test]
async fn a_party_without_a_rule_keeps_the_sole_host_audit() {
    let views = two_top_views().await;
    let (mut state, env) = answered(&views, &["alice", "bob"]).await;
    let counted = counted_by(&state, &env.root_hash, &["anyone"]);
    let settled = state.on_verdict(&dom(), &approve_verdict(env.root_hash, counted)).expect("pending");
    let r = settled.rejected.expect("this node's answer is missing");
    assert!(r.detail.contains("does not carry this participant's own answer"), "{}", r.detail);

    let (mut state, env) = answered(&views, &["alice", "bob"]).await;
    let mut counted = counted_by(&state, &env.root_hash, &["anyone"]);
    counted.extend(counted_by(&state, &env.root_hash, &["other"]).into_iter().map(|c| CountedResponse {
        approve: false, ..c }).take(1));
    let settled = state.on_verdict(&dom(), &approve_verdict(env.root_hash, counted)).expect("pending");
    let r = settled.rejected.expect("a dissent for a sole-hosted party");
    assert!(r.detail.contains("did not reach its threshold"), "{}", r.detail);
}

/// **H9: an outvoted host writes a top it rejected only at check 5**, with the
/// overruled check named, so it holds what its co-hosts approved. Top 0 is
/// alice's reveal and the submitters here are bob alone, so its root lacks
/// alice's authority; top 1 is bob's and passes. The sabotage row that treats
/// check 5 as blocking reddens this.
#[tokio::test]
async fn an_outvoted_host_writes_a_view_it_rejected_only_for_authorization() {
    let views = two_top_views().await;
    let env = envelope_for(&views, &[p("bob")], LT, &hosted(&["alice", "bob"]));
    let mut state = ApplyState::new();
    let answer = state.on_envelope("node", &dom(), &env, &interp(), &InMemoryContracts::new(),
        &co_hosted(), &sound_store(), None, None).await.unwrap().expect("an answer");
    let rejected: Vec<ReasonCode> = answer.views.iter().filter_map(|v| v.reason.as_ref().map(|r| r.code))
        .collect();
    assert!(!rejected.is_empty() && rejected.iter().all(|c| *c == ReasonCode::RootAuthorization),
        "the fixture must fail check 5 alone: {rejected:?}");
    // Its co-host's approves: this node's own rejections are outvoted.
    let counted = counted_by(&state, &env.root_hash, &["n2"]);
    let settled = state.on_verdict(&dom(), &approve_verdict(env.root_hash, counted)).expect("pending");
    assert!(settled.rejected.is_none(), "{:?}", settled.rejected);
    assert_eq!(settled.subtrees.len(), 2, "both tops are written");
    assert_eq!(settled.overruled.iter().map(|r| r.code).collect::<Vec<_>>(),
        vec![ReasonCode::RootAuthorization]);
    assert!(settled.discarded.is_empty(), "an overruled view is not a discarded one");
}

/// **H9's other side: a view that failed a blocking check is not written** on
/// an approving verdict, and the node goes on: the top is dropped, the rest
/// written.
#[tokio::test]
async fn an_outvoted_host_does_not_write_a_view_that_failed_a_blocking_check() {
    let mut views = two_top_views().await;
    corrupt(&mut views, 0);
    let (mut state, env) = answered_with(&views, &["alice", "bob"], co_hosted()).await;
    let counted = counted_by(&state, &env.root_hash, &["n2"]);
    let settled = state.on_verdict(&dom(), &approve_verdict(env.root_hash, counted)).expect("pending");
    assert!(settled.rejected.is_none(), "{:?}", settled.rejected);
    assert_eq!(settled.subtrees.len(), 1, "only the top that passed");
    assert!(settled.overruled.is_empty());
    assert!(settled.discarded.iter().all(|r| r.code == ReasonCode::ContractId));
}

/// **H2: an observer answers for nothing.** A node hosting alice to observe
/// and bob to confirm sends entries for bob's views alone, and still records
/// every view it holds for the audit. The sabotage row that answers for every
/// hosted party reddens this.
#[tokio::test]
async fn an_observing_host_answers_only_for_the_parties_it_confirms() {
    let views = two_top_views().await;
    let env = envelope(&views, &["alice", "bob"]);
    let h = Hosted { all: hosted(&["alice", "bob"]), confirming: hosted(&["bob"]), rules: Default::default() };
    let mut state = ApplyState::new();
    let answer = state.on_envelope("node", &dom(), &env, &interp(), &InMemoryContracts::new(), &h,
        &sound_store(), None, None).await.unwrap().expect("bob confirms, so there is an answer");
    assert!(answer.views.iter().all(|v| v.parties == vec![p("bob")]), "{:?}", answer.views);
    assert_eq!(state.pending(&dom(), &env.root_hash).unwrap().confirming_by_view.len(),
        views.iter().map(|v| views_in_order(v).len()).sum::<usize>(), "it holds every view");
}
/// A ledger time for a request built by hand (the ledger time design, L2). The mediator
/// checks no time, and a test that runs the recipient tolerance check says so.
const LT: i64 = 1_764_000_000_000_000;

/// #260, R3's per-top shift. Three tops, and the verdict drops the middle one: the
/// write stores the first and third, and each exercise's result must land on its own
/// node. The kept tops' results are concatenated in preorder, so the third top's
/// result sits right after the first top's two nodes, never at the dropped top's place.
#[tokio::test]
async fn a_dropped_middle_top_leaves_the_others_results_on_their_own_nodes() {
    let a1 = input("alice", 30);
    let mut own = own_contracts();
    own.insert(fixture_package("disclosure"), &a1.contract_id.0, CodeRef::new("disclosure", "Private"),
        private_args("alice", 30), &["alice"], &[]);
    let mut ix = index();
    ix.insert(a1.clone());
    let tx = interp().with_reader(Arc::new(own))
        .run_commands(vec![p("alice"), p("bob")], Seed([11u8; 32]),
            &[reveal(&a0(), "bob"), reveal(&b0(), "alice"), reveal(&a1.contract_id.0, "bob")]).await
        .unwrap();
    let views = decompose(&tx, &ix).unwrap();
    // alice alone: she is a plain informee of bob's Reveal, so this node holds the middle
    // top without answering for it, and a verdict that credits it nothing drops it
    // (design section 5) rather than proving tampering.
    let who = hosted(&["alice"]);
    let env = envelope_for(&views, &submitters(), LT, &who);
    assert_eq!(env.tops.len(), 3, "one top per Reveal");
    let mut store = sound_store();
    store.insert_active(&a1.contract_id.0, &["alice"], &[]);
    let mut state = ApplyState::new();
    state.on_envelope("node", &dom(), &env, &interp(), &InMemoryContracts::new(), &who, &store, None, None).await
        .unwrap().expect("this node confirms");

    let middle = altcanton_validation::hash::view_hash(&views[1]);
    let all = honest_counted(&state, &env.root_hash);
    let counted: Vec<CountedResponse> = all.iter().filter(|c| c.view_hash != middle).cloned().collect();
    assert!(counted.len() < all.len(), "the fixture must omit the middle top");
    let settled = state.on_verdict(&dom(), &approve_verdict(env.root_hash, counted)).expect("pending");
    assert!(settled.rejected.is_none(), "{:?}", settled.rejected);
    assert_eq!(settled.subtrees.len(), 2, "the first and third tops are written");

    // Each kept top is the exercise (node 0 of the top) over the create it returns.
    let created = |a: &Action| match a {
        Action::Exercise(x) => match &x.consequences[0] {
            Action::Create(c) => altcanton_model::Value::ContractId(c.contract_id.0.clone()),
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    };
    let results = &settled.meta.results;
    assert_eq!(results.len(), 4, "two nodes per kept top: {results:?}");
    assert_eq!(results[0], Some(created(&settled.subtrees[0])));
    assert_eq!(results[1], None, "a create has no result");
    assert_eq!(results[2], Some(created(&settled.subtrees[1])),
        "the third top's result lands on its own exercise");
    assert_ne!(created(&settled.subtrees[0]), created(&settled.subtrees[1]));
}
