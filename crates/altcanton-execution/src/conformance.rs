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
/// was built without a reader (the default `EmptyReader`, see `Interpreter::new`), any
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
    let top = view.topmost().map_err(ConformanceError::Reassembly)?;
    let expected = view.subtree().map_err(ConformanceError::Reassembly)?;
    let action = &view.core[top];
    let command = match &action.kind {
        CoreKind::Create(c) => Command::Create { code_ref: c.code_ref.clone(), args: c.arguments.clone() },
        // No code ref: an exercise records no template, so replay has no
        // independent source to claim one from. `reinterpret` says the same.
        CoreKind::Exercise(ex) => Command::Exercise { target: ex.target.0.clone(),
            code_ref: None, choice: ex.choice.clone(), arg: ex.argument.clone() },
        CoreKind::Fetch(f) => Command::Fetch { target: f.target.0.clone(), actors: f.actors.to_vec() },
    };
    match interp.run_core(action.node_seed, &command, &view.inputs_deep()).await {
        Ok(produced) if produced == expected => Ok(()),
        Ok(produced) => Err(ConformanceError::ViewNonconformant {
            recorded: Box::new(expected), produced: Box::new(produced) }),
        Err(e) => Err(error_of(e)),
    }
}

/// A view's declared inputs, against this participant's own record (issue #71). For every
/// contract in the subtree's inputs that the store holds, active or archived, the declared
/// package, code ref, arguments, signatories and observers must equal the stored ones.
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
pub async fn check_view_inputs(own: &dyn ContractReader, view: &View) -> Result<(), ConformanceError> {
    for declared in view.inputs_deep() {
        let stored = match own.resolve(&declared.contract_id).await {
            Ok(r) => r,
            Err(ReadError::NotFound) => continue,
            Err(ReadError::Backend(m)) =>
                return Err(ConformanceError::Store(altcanton_validation::StoreError::Backend(m))),
        };
        let differs = if declared.package != stored.package { Some("package") }
            else if declared.code_ref != stored.code_ref { Some("code ref") }
            else if declared.arguments != stored.arguments { Some("arguments") }
            else if !same_parties(&declared.signatories, &stored.signatories) { Some("signatories") }
            else if !same_parties(&declared.observers, &stored.observers) { Some("observers") }
            else { None };
        if let Some(field) = differs {
            return Err(ConformanceError::InputMismatch(format!(
                "input contract {} declares {field} other than this participant's record",
                declared.contract_id.0)));
        }
    }
    Ok(())
}

/// Two party lists name the same set. A store returns a contract's parties in the order
/// of its own edges, so order is not part of what a submitter can falsify.
fn same_parties(a: &[altcanton_model::PartyId], b: &[altcanton_model::PartyId]) -> bool {
    use std::collections::BTreeSet;
    a.iter().collect::<BTreeSet<_>>() == b.iter().collect::<BTreeSet<_>>()
}
