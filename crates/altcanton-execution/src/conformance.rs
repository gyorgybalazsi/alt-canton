use crate::interp::{Command, ExErr, Interpreter};
use crate::reader::{ContractReader, ReadError};
use altcanton_ledger::{validate_and_commit, LedgerError};
use altcanton_model::transaction::{Action, Transaction};
use altcanton_store::{Committed, SurrealStore};
use altcanton_validation::view::{CoreKind, ReassemblyError, View};

#[derive(Debug)]
pub enum ConformanceError {
    /// Re-interpretation succeeded but produced a different transaction.
    Nonconformant { recorded: Box<Transaction>, produced: Box<Transaction> },
    /// Re-interpretation itself rejected (a precond / choice-body error) — the code
    /// would not have produced this transaction.
    NonconformantReject(String),
    /// A root-level command's code_ref module is not registered — conformance cannot be
    /// decided. A module missing *nested inside* a choice body instead surfaces as a trap
    /// (`Interp`), since re-interpretation only resolves root modules up front.
    MissingCode(String),
    /// An operational failure during re-interpretation (unresolvable target, trap, backend).
    Interp(String),
    /// Downstream Layer 1 validation rejection (produced only by `conformance_and_commit`).
    Rejected(altcanton_validation::Rejection),
    /// Backend/commit error (produced only by `conformance_and_commit`).
    Store(altcanton_validation::StoreError),
    /// A view re-interpreted to a subtree other than the one it and its
    /// subviews reassemble into.
    ViewNonconformant { recorded: Box<Action>, produced: Box<Action> },
    /// The view's anchors do not describe a subtree, so there is nothing to
    /// compare re-interpretation against.
    Reassembly(ReassemblyError),
    /// A contract the view declares as an input differs from this participant's own
    /// record of it. The string names the contract and the first field that differs.
    InputMismatch(String),
    /// Re-interpretation ran a contract under a build it cannot run under: its argument did not
    /// translate, or the build gave it other stakeholders or a failing precondition (the smart
    /// contract upgrading design, U4 and U5). A confirmer reports it as `upgrade_validation`.
    Upgrade(String),
}

/// One mapping for both conformance entry points. `check_conformance` runs a
/// whole transaction and `check_view_conformance` runs one core, but an
/// interpreter fault means the same thing to each, and two copies would drift.
fn error_of(e: ExErr) -> ConformanceError {
    match e {
        ExErr::MissingModule(m) => ConformanceError::MissingCode(m),
        ExErr::NotFound(m) => ConformanceError::Interp(m),
        ExErr::Reject(m) => ConformanceError::NonconformantReject(m),
        ExErr::Trap(e) => ConformanceError::Interp(format!("{e:#}")),
        // Not a verdict: the caller stops the node on it (§19 point 18).
        ExErr::Store(m) => ConformanceError::Store(altcanton_validation::StoreError::Backend(m)),
        ExErr::Upgrade(m) => ConformanceError::Upgrade(m),
    }
}

/// Conformance verdict (spec §4/§5): re-run `tx`'s roots and require the produced
/// transaction to equal `tx`. Pure Layer-2 — no Layer-1 dependency.
pub async fn check_conformance(interp: &Interpreter, tx: &Transaction) -> Result<(), ConformanceError> {
    match interp.reinterpret(tx).await {
        Ok(produced) => {
            if produced == *tx {
                Ok(())
            } else {
                Err(ConformanceError::Nonconformant {
                    recorded: Box::new(tx.clone()),
                    produced: Box::new(produced),
                })
            }
        }
        Err(e) => Err(error_of(e)),
    }
}

/// Conformance check (§5) composed above Layer 1: on a conformant transaction,
/// commit it via Layer 1 `validate_and_commit`. Commits the input `tx` (which,
/// conformance having passed, equals the re-interpreted transaction).
///
/// **Invariant:** `interp`'s `ContractReader` and `store` must be the **same backend**.
/// Conformance resolves already-committed contracts through `interp`'s reader (via
/// `Interpreter::reinterpret`), while `validate_and_commit` reads through `store`. If `interp`
/// was built without a reader (the default `NoContracts`, see `Interpreter::new`), any
/// transaction that exercises or fetches an already-committed contract fails re-interpretation
/// with `ConformanceError::Interp` (unresolvable target) — not a real verdict. Callers
/// committing to a `SurrealStore` must construct the interpreter with a `StoreReader` over that
/// same store (`Interpreter::with_reader`).
pub async fn conformance_and_commit(interp: &Interpreter, store: &SurrealStore, tx: &Transaction) -> Result<Committed, ConformanceError> {
    check_conformance(interp, tx).await?;
    validate_and_commit(store, tx).await.map_err(|e| match e {
        LedgerError::Rejected(r) => ConformanceError::Rejected(r),
        LedgerError::Store(s) => ConformanceError::Store(s),
    })
}

/// §9's check 3, for one view: re-interpret the core and compare the result
/// against the subtree the view and its subviews reassemble into.
///
/// Running a core runs the whole subtree below it, so the comparison covers
/// every subview as well. `inputs_deep` supplies what that needs.
///
/// **What this does not decide.** Re-interpretation starts from the topmost
/// action's own command inputs — a create's code ref and arguments, an
/// exercise's target, choice and argument — exactly as `check_conformance`
/// does. A changed command input produces a subtree that agrees with the
/// change. §6.6's view hash is what binds those, and §9 runs check 1 before
/// this one for that reason.
pub async fn check_view_conformance(interp: &Interpreter, view: &View) -> Result<(), ConformanceError> {
    check_view_conformance_with_results(interp, view).await.map(|_| ())
}

/// [`check_view_conformance`], returning each node's result in the subtree's preorder on a
/// pass (#260, R3). A recipient indexes what its own re-interpretation produced, as
/// Canton's `ModelConformanceChecker.Result` is what Canton indexes.
pub async fn check_view_conformance_with_results(interp: &Interpreter, view: &View)
    -> Result<Vec<Option<altcanton_model::Value>>, ConformanceError>
{
    let top = view.topmost().map_err(ConformanceError::Reassembly)?;
    let expected = view.subtree().map_err(ConformanceError::Reassembly)?;
    let action = &view.core[top];
    // The top's recorded required authorizers stand in for the parent's context, which
    // this participant does not hold (design A1, after Canton's `RootAction.authorizers`).
    let authorizers = match &action.kind {
        CoreKind::Create(c) => c.signatories.to_vec(),
        CoreKind::Exercise(ex) => ex.actors.to_vec(),
        CoreKind::Fetch(f) => f.actors.to_vec(),
    };
    let command = match &action.kind {
        CoreKind::Create(c) => Command::Create { code_ref: c.code_ref.clone(), args: c.arguments.clone() },
        // No code ref: an exercise records no template, so replay has no
        // independent source to claim one from. `reinterpret` says the same.
        CoreKind::Exercise(ex) => Command::Exercise { target: ex.target.0.clone(),
            code_ref: None, choice: ex.choice.clone(), arg: ex.argument.clone(),
            interface: ex.interface.clone().map(crate::interp::Through::from) },
        CoreKind::Fetch(f) => Command::Fetch { target: f.target.0.clone(), interface: f.interface.clone().map(crate::interp::Through::from) },
    };
    match interp.run_core_with_results(action.node_seed, &command, &authorizers, &view.inputs_deep()).await {
        Ok((produced, results)) if produced == expected => Ok(results),
        Ok((produced, _)) => Err(ConformanceError::ViewNonconformant {
            recorded: Box::new(expected), produced: Box::new(produced) }),
        Err(e) => Err(error_of(e)),
    }
}

/// A view's declared inputs, against this participant's own record (issue #71). For every
/// copy of a contract the subtree's views declare that the store holds, active or archived, the declared
/// package, code ref, arguments, signatories, observers, salt and creation time must equal
/// the stored ones.
///
/// **Why it exists.** Checks 3, 6 and 7 answer from the declared inputs before the store,
/// so a submitter that declares a false copy steers all three. A false package runs other
/// code under a held contract's id; false signatories change the informees every recipient
/// recomputes. §6.6 binds the inputs into the view hash, which stops the submitter telling
/// two recipients different stories, and this is what stops one story being false.
///
/// **It concedes a contract this participant does not hold**, as check 4 does: nothing here
/// can judge a copy without a record to judge it against.
///
/// **A store failure is not a rejection.** It comes back as `ConformanceError::Store`, which
/// the caller turns into a stopped node (§19 point 18).
///
/// **`own` is the participant's store, not the interpreter's reader.** The validating
/// interpreter reads the view's inputs alone, so a core reaches only what the submitter
/// declared, at every recipient alike. Giving it the store too would let a recipient that
/// holds an undeclared contract conform where the others cannot.
///
/// **Every view's own copy is compared, not `inputs_deep`.** `inputs_deep` keeps the first
/// copy of each id, the parent's, but checks 6 and 7 read each subview's own copies. An
/// honest copy in the parent would then shadow a false one in a subview, and the false one
/// would steer that subview's informees unchecked.
pub async fn check_view_inputs(own: &dyn ContractReader, view: &View) -> Result<(), ConformanceError> {
    let mut copies = Vec::new();
    every_declared_copy(view, &mut copies);
    let mut held = std::collections::HashMap::new();
    for declared in copies {
        if !held.contains_key(&declared.contract_id) {
            let read = match own.resolve(&declared.contract_id).await {
                Ok(r) => Some(r),
                Err(ReadError::NotFound) => None,
                Err(ReadError::Backend(m)) =>
                    return Err(ConformanceError::Store(altcanton_validation::StoreError::Backend(m))),
            };
            held.insert(declared.contract_id.clone(), read);
        }
        let Some(stored) = &held[&declared.contract_id] else { continue };
        let differs = if declared.package != stored.package { Some("package") }
            else if declared.code_ref != stored.code_ref { Some("code ref") }
            else if declared.arguments != stored.arguments { Some("arguments") }
            else if !same_parties(&declared.signatories, &stored.signatories) { Some("signatories") }
            else if !same_parties(&declared.observers, &stored.observers) { Some("observers") }
            else if declared.salt != stored.salt { Some("salt") }
            else if declared.created_at != stored.created_at { Some("creation time") }
            else { None };
        if let Some(field) = differs {
            return Err(ConformanceError::InputMismatch(format!(
                "input contract {} declares {field} other than this participant's record",
                declared.contract_id.0)));
        }
    }
    Ok(())
}

/// Every input copy the view and each of its subviews declares, duplicates included.
fn every_declared_copy<'a>(view: &'a View, out: &mut Vec<&'a altcanton_validation::view::InputContract>) {
    out.extend(view.inputs.iter());
    for s in &view.subviews { every_declared_copy(&s.view, out); }
}

/// Two party lists name the same set. A store returns a contract's parties in the order
/// of its own edges, so order is not part of what a submitter can falsify.
fn same_parties(a: &[altcanton_model::PartyId], b: &[altcanton_model::PartyId]) -> bool {
    use std::collections::BTreeSet;
    a.iter().collect::<BTreeSet<_>>() == b.iter().collect::<BTreeSet<_>>()
}
