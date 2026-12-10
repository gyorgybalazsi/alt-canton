//! §9's eight checks over one delivered envelope. They run in §9's order with
//! one exception: check 6 runs last, after 7 and 8.
//!
//! **Check 6 runs last, per top, and only for a top that passed.** `passing`
//! below is the gate. Until 2026-11-30 the gate was a precondition: check 6
//! grounded a party against ancestor views' *declared* informee sets, which only
//! check 7 recomputes. Since Canton's one-level rule (3d §19, point 20) check 6
//! reads no declared informee list, so the gate is no longer needed for
//! soundness. It stays, because it costs only diagnosis: the top is rejected
//! either way. Issue #90 carries that cost.
//!
//! **A store failure is not a rejection.** It leaves through `?` and stops the
//! node, per §19's eighth point.

use altcanton_execution::conformance::{check_view_conformance_with_results, check_view_inputs, ConformanceError};
use altcanton_execution::interp::Interpreter;
use altcanton_execution::reader::ContractReader;
use altcanton_model::topology::Topology;
use altcanton_model::DomainId;
use altcanton_validation::hash::view_hash;
use altcanton_validation::{check_envelope_consistency, check_envelope_inputs_held, check_inclusion, check_input_contracts, check_ledger_time, check_seeds_and_ids,
    check_top_grounding, check_view_conflict, check_view_consistency, check_view_coverage,
    check_view_domain,
    check_view_informees,
    check_view_root_authorization, check_view_vetting, Hash, LedgerStore, LockRegistry, ReasonCode, StoreError,
    View, ViewEnvelope, ViewRejection};
use altcanton_model::transaction::Action;
use crate::apply::Hosted;

/// Where and when a request was ordered: the delivering domain's topology, the
/// request's sequence, and the record time the ordering authority stamped on it
/// (the ledger time design, L1).
#[derive(Clone, Copy, Debug)]
pub struct Ordered<'a> {
    pub topology: &'a Topology,
    pub sequence: u64,
    pub record_time: i64,
}

#[derive(Clone, PartialEq, Debug)]
pub struct ViewVerdict {
    pub view_hash: Hash,
    /// The first check this view failed, which is what the response reports.
    pub outcome: Result<(), ViewRejection>,
    /// Piece 6, H9: whether any check outside [`overrulable`] failed for this
    /// view. A view that failed only overrulable checks is written anyway on an
    /// approving verdict, so the blocking checks after the first failure still
    /// run and set this.
    pub blocking: bool,
}

/// Piece 6, H9: the checks an approving verdict overrules, so an outvoted host
/// writes what its co-hosts approved. Check 5 (root authorization) and check 6
/// (grounding, the gap rule included) judge the transaction's authority, and
/// honest hosts holding the same contracts can disagree on neither without one
/// of them being wrong about the ledger's rules rather than its state. Every
/// other check blocks: a store that cannot record what an approve says, such
/// as an archival of an archived contract, must not try.
pub fn overrulable(r: &ViewRejection) -> bool {
    matches!(r.code, ReasonCode::RootAuthorization | ReasonCode::Grounding)
}

/// Record `r` against one view: it becomes the view's outcome if none failed
/// before, and it marks the view blocking if it is not overrulable.
fn fail(v: &mut ViewVerdict, r: &ViewRejection) {
    if !overrulable(r) { v.blocking = true; }
    if v.outcome.is_ok() { v.outcome = Err(r.clone()); }
}

/// `domain` is the domain that delivered `env`. Piece 2a's domain check reads
/// it, beside check 4.
///
/// `hosted` is what this participant hosts on `domain`: the gap rule (check 6) reads
/// every hosted party, and D9's inactive-input rule only the confirming ones. A plain
/// party set converts to a host confirming for every party in it.
///
/// `own` reads this participant's own copy of a contract, which issue #71's input
/// check compares each declared input against. It is not `interp`'s reader: the
/// validating interpreter reads the view's inputs alone.
///
/// `declared` is the nullifier list the ordered item carried (piece 4, N7), and
/// `None` skips the coverage check. The apply loop always passes `Some`; the tests of
/// the other checks pass `None`, so that each isolates its own.
///
/// `ordered` is where and when the request was ordered, for code identity's vetting check
/// (C5) and the ledger time design's tolerance check (L5). `None` skips both, as
/// `declared` does coverage.
#[allow(clippy::too_many_arguments)]
pub async fn validate_envelope(
    env: &ViewEnvelope,
    domain: &DomainId,
    interp: &Interpreter,
    own: &dyn ContractReader,
    hosted: impl Into<Hosted>,
    locks: &LockRegistry,
    store: &(dyn LedgerStore + Sync),
    declared: Option<&[Hash]>,
    ordered: Option<Ordered<'_>>,
) -> Result<Vec<ViewVerdict>, StoreError> {
    validate_envelope_with_results(env, domain, interp, own, hosted, locks, store, declared, ordered)
        .await.map(|(v, _)| v)
}

/// Each top's results, from its own check 3 (#260, R3): one entry per node of the top's
/// subtree in preorder, or an empty list for a top whose conformance did not run or failed.
pub type TopResults = Vec<Vec<Option<altcanton_model::Value>>>;

/// [`validate_envelope`], and every top's results beside the verdicts.
#[allow(clippy::too_many_arguments)]
pub async fn validate_envelope_with_results(
    env: &ViewEnvelope,
    domain: &DomainId,
    interp: &Interpreter,
    own: &dyn ContractReader,
    hosted: impl Into<Hosted>,
    locks: &LockRegistry,
    store: &(dyn LedgerStore + Sync),
    declared: Option<&[Hash]>,
    ordered: Option<Ordered<'_>>,
) -> Result<(Vec<ViewVerdict>, TopResults), StoreError> {
    let hosted: Hosted = hosted.into();
    let mut results: TopResults = vec![Vec::new(); env.tops.len()];
    // Check 1 is per envelope, and it fails the whole envelope: without it no
    // view hash below is bound to the root hash, so a per-view answer would be
    // an answer about nothing.
    if let Err(e) = check_inclusion(env) {
        let mut out = Vec::new();
        for top in &env.tops {
            push_view_verdicts(&top.view, &mut out);
        }
        let r = ViewRejection::new(ReasonCode::ViewHash, format!("{e:?}"));
        for verdict in &mut out { fail(verdict, &r); }
        return Ok((out, results));
    }

    // The ledger time design, L5: the ledger time within the domain's tolerance of
    // the record time, at the request's sequence. Per request, like check 1, and
    // after it, because the root hash is what binds the ledger time to the views.
    if let Some(o) = ordered
        && let Err(r) = check_ledger_time(env.ledger_time, o.record_time,
            o.topology.ledger_time_tolerance(o.sequence))
    {
        let mut out = Vec::new();
        for top in &env.tops {
            push_view_verdicts(&top.view, &mut out);
        }
        // Piece 6, H9: a ledger time rejection blocks, as every check but 5
        // and 6 does, so an outvoted host never writes a top it did not check.
        for verdict in &mut out { fail(verdict, &r); }
        return Ok((out, results));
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
    // Every top that passed its own checks, reassembled. The envelope-wide
    // consistency check below reads them together.
    let mut passed_subtrees: Vec<Action> = Vec::new();
    for (t, top) in env.tops.iter().enumerate() {
        // `first` is where this subtree's verdicts begin, so a whole-subtree
        // failure below can fold into exactly this top's views and no others.
        let first = out.len();
        let subtree_outcome = whole_subtree_checks(&top.view, top.spine.is_empty(), env,
            domain, interp, own, store, ordered.map(|o| (o.topology, o.sequence)), &mut results[t]).await?;
        push_view_verdicts(&top.view, &mut out);
        if let Err(r) = subtree_outcome {
            for verdict in &mut out[first..] { fail(verdict, &r); }
            // Piece 6, H9: a top that failed only check 5 still runs the
            // blocking checks below, so an approving verdict knows whether it
            // may write it. Every other whole-subtree failure blocks at once.
            if !overrulable(&r) { continue; }
        }
        // Check 7 is the one that does not recurse, so the walk runs it per view.
        for (v, verdict) in views_in_order(&top.view).into_iter().zip(out[first..].iter_mut()) {
            // Unreachable once check 3 has passed for this top, which reassembles
            // the whole subtree. Rejected rather than unwrapped all the same,
            // because this reads attacker-influenced data — the same reason
            // `grounding.rs`'s `check_top_grounding` gives for its reassembly arm.
            let subtree = match v.subtree() {
                Ok(sub) => sub,
                Err(e) => {
                    fail(verdict, &ViewRejection::new(ReasonCode::Reassembly, format!("{e:?}")));
                    continue;
                }
            };
            if let Err(r) = check_view_informees(v, &subtree, store)? {
                fail(verdict, &r);
            }
        }
        // Check 8 reads the whole subtree through `collect_consumed`, so it runs
        // once per top and folds into that top's views.
        if let Err(r) = check_view_conflict(&top.view, locks, domain, env.root_hash, store)? {
            for verdict in &mut out[first..] { fail(verdict, &r); }
        }
        // Piece 4, N7: every consume of a contract this participant holds was
        // declared to the ordering authority. Per top, as check 8 is, and for the
        // same reason: it reads the whole subtree.
        if let Some(declared) = declared
            && let Err(r) = check_view_coverage(&top.view, store, domain, declared)?
        {
            for verdict in &mut out[first..] { fail(verdict, &r); }
        }
        // Check 6, last, and only for a top every earlier check passed.
        //
        // **The gate is no longer a precondition.** Before 2026-11-30 check 6
        // read held ancestors' declared informees, and check 7 was what made
        // reading them safe. Since 2026-12-04 it holds only Canton's gap rule,
        // which reads the top's own action and the hosted parties, and no
        // declared list; conformance (check 3) judges every edge inside the
        // subtree. The gate stays because it fires only on a top that is already
        // rejected, so it loses diagnosis and never safety. Issue #90 carries
        // the cost.
        //
        // **Per top, not per envelope.** `check_top_grounding` reads one top,
        // so no top's answer depends on another's. Folding into
        // `out[first..]` is what check 8 above already does, and it is what §19
        // point 11 asks for: a failure applies to every view below it, not to
        // every view in the envelope.
        let passing = out[first..].iter().all(|v| v.outcome.is_ok());
        if passing && let Err(r) = check_top_grounding(top, &hosted.all) {
            // The same `is_ok` guard check 8 uses above. It is a no-op while
            // `passing` holds, and it is here for the day #90 narrows the gate:
            // a per-view gate lets check 6 run beside a check-7 rejection, and
            // without the guard grounding would overwrite it.
            for verdict in &mut out[first..] { fail(verdict, &r); }
        }
        // Every top this participant may write: one that passed, and, under
        // H9, one whose failures an approving verdict overrules. Both are what
        // the envelope-wide check below compares, because both may reach the
        // store together.
        if out[first..].iter().all(|v| !v.blocking)
            && let Ok(subtree) = top.view.subtree()
        {
            passed_subtrees.push(subtree);
        }
    }

    // **Check 4 again, over every top together, and §9 does not list it.** §9's
    // eight checks are per view, so none of them compares one top against
    // another. Two tops of one transaction can each consume contract X: check 4
    // judges one subtree at a time and the store says X is active for both, and
    // check 8 exempts the envelope's own root hash. Every recipient would
    // approve a transaction that spends X twice.
    //
    // **Latent in B1, and this closes it before B2 makes it live.** The
    // submitter still broadcasts the whole transaction today, so
    // `altcanton_view::apply_sequenced` runs Layer 1's consistency over all of
    // it and catches the double spend at apply time. B2 sends per-recipient view
    // envelopes and that second reading goes away.
    //
    // It folds across the whole `out` vector, unlike check 6 above, and that is
    // the honest shape: the fault belongs to no single top. Only tops that
    // passed contribute, because a top already rejected has its answer.
    if let Err(r) = check_envelope_consistency(&passed_subtrees, store)? {
        for verdict in &mut out { fail(verdict, &r); }
    }

    // The explicit disclosure design's D9 (#364): a contract a view uses that this
    // participant should hold, because a confirming party it hosts is a stakeholder,
    // and does not hold as active rejects that view, as Canton's `InactiveContracts`
    // does. Every received view's creates are exempt, so a contract one top creates
    // and another consumes passes. `received` is in `out`'s order, view for view.
    let received: Vec<&View> = env.tops.iter().flat_map(|t| views_in_order(&t.view)).collect();
    for (i, r) in check_envelope_inputs_held(&received, store, &hosted.confirming)? {
        fail(&mut out[i], &r);
    }
    Ok((out, results))
}

/// Checks 2, 3, 4 and 5, issue #71's input check, code identity's vetting check, and piece
/// 2a's domain check, over one top view and everything below it. Each of them
/// already covers the whole subtree, so each runs once and its answer belongs to
/// every view in that subtree. Check 7 does not recurse and runs in the caller's
/// walk; checks 6 and 8 run there too, check 6 last and only for a passing top.
///
/// Check 3's results (#260, R3) land in `results` as soon as it passes, so a top that then
/// fails only check 5, which an approving verdict may still write (H9), keeps them.
#[allow(clippy::too_many_arguments)]
async fn whole_subtree_checks(
    v: &View,
    is_root: bool,
    env: &ViewEnvelope,
    domain: &DomainId,
    interp: &Interpreter,
    own: &dyn ContractReader,
    store: &(dyn LedgerStore + Sync),
    vetting: Option<(&Topology, u64)>,
    results: &mut Vec<Option<altcanton_model::Value>>,
) -> Result<Result<(), ViewRejection>, StoreError> {
    // §19 point 12: a view that does not reassemble gets its own code. It failed
    // neither its hash nor its conformance check, because neither ran.
    let subtree = match v.subtree() {
        Ok(s) => s,
        Err(e) => return Ok(Err(ViewRejection::new(ReasonCode::Reassembly, format!("{e:?}")))),
    };
    // 2. Contract ids and node seeds. Every create was made at the envelope's ledger
    // time, which the root hash covers (the ledger time design, L3).
    if let Err(e) = check_seeds_and_ids(v, env.ledger_time) {
        return Ok(Err(ViewRejection::new(ReasonCode::ContractId, format!("{e:?}"))));
    }
    // L4 and L5: every input's id derives from its own salt, creation time and fields,
    // and no input was created after the ledger time. Before issue #71's comparison and
    // conformance, which both read the declared copies.
    if let Err(r) = check_input_contracts(v, env.ledger_time) { return Ok(Err(r)); }
    // Code identity C5. Every view of the subtree, each against its own informees' hosts,
    // as Canton's `checkTxPackageVetting` judges each party's part. Before conformance, as
    // Canton runs it, so a package this node never loaded because it never vetted it is
    // reported as unvetted rather than as missing code.
    if let Some((topology, seq)) = vetting {
        for w in views_in_order(v) {
            let Ok(sub) = w.subtree() else { continue };
            if let Err(r) = check_view_vetting(w, &sub, topology, seq) { return Ok(Err(r)); }
        }
    }
    // Issue #71. The declared inputs agree with this participant's own copies, before
    // conformance, because conformance runs on the declared copies: a false package or
    // false parties would otherwise reach check 3 as a nonconformance, or pass it.
    match check_view_inputs(own, v).await {
        Ok(()) => {}
        Err(ConformanceError::Store(e)) => return Err(e),
        Err(e) => return Ok(Err(ViewRejection::new(ReasonCode::InputContract, format!("{e:?}")))),
    }
    // 3. Conformance. Before check 6, per §9.
    // A store failure under re-interpretation is no verdict on the view, so it
    // stops the node like every other store failure here (§19 point 18), rather
    // than rejecting a view that may be valid.
    *results = match check_view_conformance_with_results(interp, v).await {
        Ok(results) => results,
        Err(ConformanceError::Store(e)) => return Err(e),
        Err(e) => return Ok(Err(conformance_rejection(e))),
    };
    // 4. Consistency, against this participant's own store.
    //
    // **The `?` closes §19's eighth point.** Check 4 was the last of the four
    // that turned a `StoreError` into a rejection, and it is the one that
    // mattered most: it runs first and reads the raw store, where checks 6 and 7
    // often answer from a view's own declared inputs and never reach the store.
    // `a_store_that_fails_from_the_first_lookup_stops_the_node` pins it.
    if let Err(r) = check_view_consistency(&subtree, store)? { return Ok(Err(r)); }
    // Piece 2a. Every held contract the subtree targets sits on the delivering
    // domain. After check 4, so a consuming replay keeps its `consistency`
    // answer, and this check's own case — a replay holding only fetches and
    // non-consuming exercises, which check 4 passes — gets `wrong_domain`.
    if let Err(r) = check_view_domain(&subtree, store, domain)? { return Ok(Err(r)); }
    // 5. Authorization, at a root view only. A nested action's authority is
    //    judged by conformance (check 3), so a non-root view skips it.
    if is_root && let Err(r) = check_view_root_authorization(&subtree, &env.submitters) {
        return Ok(Err(r));
    }
    Ok(Ok(()))
}

/// Every view of this subtree, parent before its own subviews — `push_view`'s
/// order in `informee.rs`, which is what makes the two lists line up.
/// Check 3's verdict on a failed re-interpretation that is not a store failure. A contract that
/// cannot run under the build the view runs it with is `upgrade_validation` (the smart contract
/// upgrading design, U4 and U5); every other failure is `conformance`.
pub fn conformance_rejection(e: ConformanceError) -> ViewRejection {
    match e {
        ConformanceError::Upgrade(m) => ViewRejection::new(ReasonCode::UpgradeValidation, m),
        e => ViewRejection::new(ReasonCode::Conformance, format!("{e:?}")),
    }
}

pub fn views_in_order(v: &View) -> Vec<&View> {
    let mut out = vec![v];
    for s in &v.subviews { out.extend(views_in_order(&s.view)); }
    out
}

fn push_view_verdicts(v: &View, out: &mut Vec<ViewVerdict>) {
    for v in views_in_order(v) {
        out.push(ViewVerdict { view_hash: view_hash(v), outcome: Ok(()), blocking: false });
    }
}
