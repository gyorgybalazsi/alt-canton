//! §9's eight checks over one delivered envelope. They run in §9's order with
//! one exception: check 6 runs last, after 7 and 8.
//!
//! **The order is the point.** Every check here already existed and had tests;
//! none had a caller, so nothing enforced their sequence. Check 7 runs before
//! check 6, because check 6 grounds a party against ancestor views whose
//! *declared* informee sets it never recomputes, and check 7 is the only check
//! that recomputes them. A caller that reorders the two gets a grounding answer
//! resting on unchecked informee data.
//!
//! **Check 6 runs per top, and only for a top that passed.** `passing` below is
//! the gate. It skips check 6 exactly when the precondition may not hold: check
//! 7 failed for one of the top's views, or never ran there. It also skips on
//! rejections that say nothing about an informee list, which is broader than the
//! precondition needs; issue #90 carries what that costs. The call site says the
//! rest.
//!
//! **A store failure is not a rejection.** It leaves through `?` and stops the
//! node, per §19's eighth point.

use altcanton_execution::conformance::check_view_conformance;
use altcanton_execution::interp::Interpreter;
use altcanton_model::PartyId;
use altcanton_validation::hash::view_hash;
use altcanton_validation::{check_inclusion, check_seeds_and_ids, check_top_grounding,
    check_view_conflict, check_view_consistency, check_view_informees,
    check_view_root_authorization, Hash, LedgerStore, LockRegistry, ReasonCode, StoreError,
    View, ViewEnvelope, ViewRejection};
use std::collections::BTreeSet;

#[derive(Clone, PartialEq, Debug)]
pub struct ViewVerdict {
    pub view_hash: Hash,
    pub outcome: Result<(), ViewRejection>,
}

pub fn validate_envelope(
    env: &ViewEnvelope,
    interp: &Interpreter,
    hosted: &BTreeSet<PartyId>,
    locks: &LockRegistry,
    store: &dyn LedgerStore,
) -> Result<Vec<ViewVerdict>, StoreError> {
    // Check 1 is per envelope, and it fails the whole envelope: without it no
    // view hash below is bound to the root hash, so a per-view answer would be
    // an answer about nothing.
    if let Err(e) = check_inclusion(env) {
        let mut out = Vec::new();
        for top in &env.tops {
            push_view_verdicts(&top.view, &mut out);
        }
        for verdict in &mut out {
            verdict.outcome = Err(ViewRejection::new(ReasonCode::ViewHash, format!("{e:?}")));
        }
        return Ok(out);
    }

    // A `StoreError` leaves through `?`, per §19's eighth point. The inner
    // `Result` is the rejection.
    //
    // One verdict per view, in `informee_tree`'s order, per §19 point 11: the
    // mediator awaits a confirmation for every subview hash too, so a list keyed
    // on tops alone would leave those unanswered. The walk order here is a
    // convenience, not the guarantee: `Aggregator`'s `awaited` and `confirming`
    // fields (`altcanton-sync/src/mediator.rs`) are both keyed by `view_hash`,
    // so a verdict is addressable by hash regardless of what order this function
    // visits views in. Named rather than cited by line, because a line number in
    // another crate goes stale without anything failing.
    let mut out = Vec::new();
    for top in &env.tops {
        // `first` is where this subtree's verdicts begin, so a whole-subtree
        // failure below can fold into exactly this top's views and no others.
        let first = out.len();
        let subtree_outcome = whole_subtree_checks(&top.view, top.spine.is_empty(), env,
            interp, store)?;
        push_view_verdicts(&top.view, &mut out);
        if let Err(r) = subtree_outcome {
            for verdict in &mut out[first..] { verdict.outcome = Err(r.clone()); }
            continue;
        }
        // Check 7 is the one that does not recurse, so the walk runs it per view.
        for (v, verdict) in views_in_order(&top.view).into_iter().zip(out[first..].iter_mut()) {
            // Unreachable once check 3 has passed for this top, which reassembles
            // the whole subtree. Rejected rather than unwrapped all the same,
            // because this reads attacker-influenced data — the same reason
            // `grounding.rs`'s `check_view` gives for its own arm.
            let subtree = match v.subtree() {
                Ok(sub) => sub,
                Err(e) => {
                    verdict.outcome = Err(ViewRejection::new(
                        ReasonCode::Reassembly, format!("{e:?}")));
                    continue;
                }
            };
            if let Err(r) = check_view_informees(v, &subtree, store)? {
                verdict.outcome = Err(r);
            }
        }
        // Check 8 reads the whole subtree through `collect_consumed`, so it runs
        // once per top and folds into that top's views.
        if let Err(r) = check_view_conflict(&top.view, locks, env.root_hash, store)? {
            for verdict in &mut out[first..] {
                if verdict.outcome.is_ok() { verdict.outcome = Err(r.clone()); }
            }
        }
        // Check 6, last, and only for a top every earlier check passed.
        //
        // **The gate is not tidiness, it is the precondition.**
        // `check_top_grounding` reads a held ancestor's declared informees
        // without recomputing them, and check 7 is what makes reading them
        // safe. Two ways a top loses that guarantee: check 7 failed for one of
        // its views, or check 7 never ran, because `whole_subtree_checks` failed
        // and `continue`s above the walk. Grounding a party either way would
        // answer `Ok` for a descendant view on the strength of a list this
        // participant has just contradicted.
        //
        // **The gate is broader than that, and issue #90 carries the cost.** It
        // fires on any rejection, so a check-8 conflict suppresses check 6 as
        // well, and a conflict says nothing about an informee list. The extra
        // suppression loses diagnosis and never safety: the top is rejected
        // either way.
        //
        // **Per top, not per envelope.** `check_view` extends its ancestor chain
        // only with views below the same top, so no top's answer reads another's
        // informees. Folding into `out[first..]` is what check 8 above already
        // does, and it is what §19 point 11 asks for: a failure applies to every
        // view below it, not to every view in the envelope.
        let passing = out[first..].iter().all(|v| v.outcome.is_ok());
        if passing && let Err(r) = check_top_grounding(top, &env.submitters, hosted, store)? {
            // The same `is_ok` guard check 8 uses above. It is a no-op while
            // `passing` holds, and it is here for the day #90 narrows the gate:
            // a per-view gate lets check 6 run beside a check-7 rejection, and
            // without the guard grounding would overwrite it.
            for verdict in &mut out[first..] {
                if verdict.outcome.is_ok() { verdict.outcome = Err(r.clone()); }
            }
        }
    }
    Ok(out)
}

/// Checks 2, 3, 4 and 5 over one top view and everything below it. Each of them
/// already covers the whole subtree, so each runs once and its answer belongs to
/// every view in that subtree. Check 7 does not recurse and runs in the caller's
/// walk; checks 6 and 8 run there too, check 6 last and only for a passing top.
fn whole_subtree_checks(
    v: &View,
    is_root: bool,
    env: &ViewEnvelope,
    interp: &Interpreter,
    store: &dyn LedgerStore,
) -> Result<Result<(), ViewRejection>, StoreError> {
    // §19 point 12: a view that does not reassemble gets its own code. It failed
    // neither its hash nor its conformance check, because neither ran.
    let subtree = match v.subtree() {
        Ok(s) => s,
        Err(e) => return Ok(Err(ViewRejection::new(ReasonCode::Reassembly, format!("{e:?}")))),
    };
    // 2. Contract ids and node seeds.
    if let Err(e) = check_seeds_and_ids(v) {
        return Ok(Err(ViewRejection::new(ReasonCode::ContractId, format!("{e:?}"))));
    }
    // 3. Conformance. Before check 6, per §9.
    if let Err(e) = check_view_conformance(interp, v) {
        return Ok(Err(ViewRejection::new(ReasonCode::Conformance, format!("{e:?}"))));
    }
    // 4. Consistency, against this participant's own store.
    //
    // **No `?`, and deliberately.** Check 4 keeps `Result<(), ViewRejection>`:
    // its `StoreError` is converted a layer down, in Layer 1 code that
    // `altcanton-ledger` also calls, and §19's eighth point left that quarter of
    // the sweep undone. So a broken store still reads as an inconsistent
    // transaction on this one path. `a_store_that_fails_from_the_first_lookup_
    // reads_as_an_inconsistent_transaction` pins the gap rather than hiding it.
    if let Err(r) = check_view_consistency(&subtree, store) { return Ok(Err(r)); }
    // 5. Authorization, at a root view only. §9 makes this the base case and
    //    check 6 the inductive one, so a non-root view skips it.
    if is_root && let Err(r) = check_view_root_authorization(&subtree, &env.submitters) {
        return Ok(Err(r));
    }
    Ok(Ok(()))
}

/// Every view of this subtree, parent before its own subviews — `push_view`'s
/// order in `informee.rs`, which is what makes the two lists line up.
fn views_in_order(v: &View) -> Vec<&View> {
    let mut out = vec![v];
    for s in &v.subviews { out.extend(views_in_order(&s.view)); }
    out
}

fn push_view_verdicts(v: &View, out: &mut Vec<ViewVerdict>) {
    for v in views_in_order(v) {
        out.push(ViewVerdict { view_hash: view_hash(v), outcome: Ok(()) });
    }
}
