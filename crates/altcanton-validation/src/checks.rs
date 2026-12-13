//! §9's checks 4, 5 and 7 for one view, and check 4 again for a whole envelope.
//!
//! Each takes the reassembled subtree rather than the view alone, because
//! `View::subtree` is fallible and §9's check 3 already runs it. Repeating it
//! here would need a reason code for a failure check 3 owns.
//!
//! **`check_envelope_consistency` is not one of §9's eight**, and §9 §"Check 4
//! across the tops" says why it exists beside them.

use crate::projection::{action_roles, index_local_stakeholders};
use crate::reason::{ReasonCode, ViewRejection};
use crate::store::{ContractInfo, ContractStatus, LedgerStore, StoreError};
use crate::view::{ContractIndex, Role, View};
use crate::{check_consistency_tolerant, check_root_authorization};
use altcanton_model::transaction::{Action, Transaction};
use altcanton_model::topology::Topology;
use altcanton_model::{ContractId, DomainId, PackageId, PartyId, Seed};
use std::collections::{BTreeMap, BTreeSet};

/// A store that answers from a view's input contracts first, then from the
/// participant's own store. §9: a recipient recomputing a view's informee set is
/// often not a stakeholder of the target, and the view's inputs are what make
/// the recomputation possible.
///
/// The status it reports for a front hit is whatever `ContractIndex` reports,
/// which is always `Unknown`. That is why **check 4 must not read this store**:
/// tolerance would swallow the archived contract check 4 exists to find.
///
/// **A front hit is a submitter's assertion, and nothing here checks it.** The
/// front answers alone, so a view declaring false signatories for an input
/// contract would shadow the participant's own record of that contract.
/// `altcanton_execution::conformance::check_view_inputs` runs before this store
/// is read and refuses such a view at every participant holding the contract
/// (issue #71). One that does not hold it still answers from the declared copy.
pub struct LayeredStore<'a> {
    pub inputs: &'a ContractIndex,
    pub store: &'a dyn LedgerStore,
}

impl LedgerStore for LayeredStore<'_> {
    fn contract_info(&self, id: &ContractId) -> Result<ContractInfo, StoreError> {
        match self.inputs.get(id) {
            // A front hit answers alone. The back is not consulted, so a broken
            // back does not fail a lookup the front already answered.
            Some(_) => self.inputs.contract_info(id),
            None => self.store.contract_info(id),
        }
    }
}

/// A transaction shell around one subtree, for the Layer 1 checks that take a
/// `Transaction`. One shell, so no check keeps its own diverging copy.
///
/// **The seed is `ZERO` and the submitters are what the caller passes.** Neither
/// `check_consistency_tolerant` nor `check_root_authorization` reads `tx.seed`
/// today, and `tests/view_checks.rs` pins that with a test each. The transaction
/// seed must never travel to a recipient — §6.4 makes it the master key to the
/// whole seed tree — so there is nothing truthful to put here.
fn shell(subtree: &Action, submitters: &[PartyId]) -> Transaction {
    Transaction { seed: Seed::ZERO, submitters: submitters.to_vec(), roots: vec![subtree.clone()] }
}

/// §9's check 4. Against this participant's own store, and never against the
/// view's inputs.
///
/// **This check is vacuous for a recipient that holds none of the core's
/// contracts.** `check_consistency_tolerant` passes a contract the store does
/// not hold, so a non-stakeholder actor's consistency check always succeeds.
/// A passing check 4 does not mean this recipient covered consistency.
///
/// **A store failure is not a rejection**, per §19's eighth point. Issue #78
/// closed the last quarter of it here: the `StoreError` leaves through `?` and
/// stops the node, where it used to become a `Consistency` rejection.
pub fn check_view_consistency(subtree: &Action, store: &dyn LedgerStore)
    -> Result<Result<(), ViewRejection>, StoreError>
{
    Ok(check_consistency_tolerant(&shell(subtree, &[]), store)?
        .map_err(|e| ViewRejection::new(ReasonCode::Consistency, e.to_string())))
}

/// Piece 2a's domain check, beside §9's check 4. **Every contract this subtree
/// exercises or fetches, and this participant holds, must sit on the domain
/// that delivered the request.**
///
/// **This is what refuses a cross-domain replay.** The root hash carries no
/// domain, so a request ordered on domain A is valid, byte for byte, on domain
/// B. Check 4 catches a replay that consumes, because the contract is archived
/// by then, and the duplicate-contract gate catches one that creates. **A replay
/// holding only fetches and non-consuming exercises passes both**, and this is
/// the check that refuses it (the multi-domain review, section 4.1).
///
/// It reads the subtree against this participant's own store, never the view's
/// declared inputs: an input list is the submitter's assertion, and the store
/// is the record of where the contract was created.
///
/// **It concedes a contract this participant does not hold**, exactly as check
/// 4 does. Nothing here can say where an unheld contract lives, and a recipient
/// that holds none of the targets is not protected by this check. Piece 2b's
/// causal summary is what a recipient without the contract would need.
///
/// **A held contract with no recorded domain is refused.** Every create piece
/// 2a writes records one, so an absent domain is a store written before it, or
/// a reader that dropped the field. Either way the check cannot pass it
/// honestly.
///
/// Archived counts as held. A request on B exercising a contract A archived is
/// refused as `wrong_domain` here, and check 4 would refuse the consuming case
/// as `consistency` in any event.
pub fn check_view_domain(subtree: &Action, store: &dyn LedgerStore, domain: &DomainId)
    -> Result<Result<(), ViewRejection>, StoreError>
{
    let tx = shell(subtree, &[]);
    let created: BTreeSet<&ContractId> = tx.preorder().into_iter()
        .filter_map(|(_, a)| match a {
            Action::Create(c) => Some(&c.contract_id),
            _ => None,
        })
        .collect();
    for (_, a) in tx.preorder() {
        let target = match a {
            Action::Exercise(e) => &e.target,
            Action::Fetch(f) => &f.target,
            Action::Create(_) => continue,
        };
        if created.contains(target) { continue; }
        let info = store.contract_info(target)?;
        if matches!(info.status, ContractStatus::Unknown) { continue; }
        match &info.domain {
            Some(d) if d == domain => {}
            Some(d) => return Ok(Err(ViewRejection::new(
                ReasonCode::WrongDomain,
                format!("contract {} is on domain {d}, and this request was delivered on {domain}",
                    target.0),
            ))),
            None => return Ok(Err(ViewRejection::new(
                ReasonCode::WrongDomain,
                format!("contract {} has no recorded domain, and this request was delivered on {domain}",
                    target.0),
            ))),
        }
    }
    Ok(Ok(()))
}

/// Check 4 again, once over every top the recipient holds together.
///
/// **§9's checks are per view, and that leaves one gap this closes.** Check 4
/// judges one top's subtree at a time, so two tops of the same transaction can
/// each consume contract X and each pass: the store says X is active when either
/// is judged alone. Check 8 does not catch it either — it compares against
/// *other* requests in flight, and `check_view_conflict` exempts the envelope's
/// own root hash by design.
///
/// `check_consistency_tolerant` already refuses a transaction that consumes one
/// contract twice, so handing it every top at once is the whole fix. It also
/// catches two tops creating one contract id, for the same reason.
///
/// **A recipient holding a strict subset of the tops still gets a sound
/// answer.** Consuming X twice inside the subset is a contradiction whatever the
/// rest of the transaction does, and a subset that consumes X once says nothing
/// either way.
///
/// **The order the tops arrive in cannot produce a false rejection.**
/// `check_consistency_tolerant` walks the roots in the order given, and it
/// rejects a target already in `consumed_in_tx` — a set, so whichever consume
/// comes second raises it whatever the order. A target created in a top that
/// sorts later, or in one this recipient does not hold, is absent from
/// `created_in_tx` and falls through to the store as `Unknown`, which the
/// tolerant form passes.
///
/// **It assumes the subtrees are pairwise disjoint, and nothing here checks
/// that.** `collect_tops` builds disjoint tops, but that is a property of the
/// submitter's builder rather than of an envelope read off the wire, and
/// `check_inclusion` accepts a top together with its own descendant. Such an
/// envelope has one action counted twice, so a consume or a create in the
/// repeated part reads as a duplicate and the envelope is rejected for
/// something that happened once. A repeat holding only fetches is not rejected,
/// because a fetch consumes and creates nothing. The direction is safe either
/// way — a false rejection, never a false approval — and B2 is where an envelope
/// stops being one this participant built.
///
/// **It inherits check 4's store handling**, which issue #78 settled: a
/// `StoreError` leaves as itself and stops the node rather than reading as an
/// inconsistent transaction.
pub fn check_envelope_consistency(subtrees: &[Action], store: &dyn LedgerStore)
    -> Result<Result<(), ViewRejection>, StoreError>
{
    let tx = Transaction {
        seed: Seed::ZERO, submitters: Vec::new(), roots: subtrees.to_vec() };
    Ok(check_consistency_tolerant(&tx, store)?
        .map_err(|e| ViewRejection::new(ReasonCode::Consistency, e.to_string())))
}

/// The explicit disclosure design's D9 (issue #364): **a confirmer rejects a contract the
/// transaction uses (exercises or fetches: an input contract) that it should hold and does
/// not**, Canton's `InactiveContracts` rule. Once per envelope, beside
/// [`check_envelope_consistency`], with one answer per view.
///
/// `views` is every view this participant received, every top with its subviews, in
/// the order its verdicts are built. A contract a view's core exercises or fetches is
/// **inactive** when no received view creates it and `store` does not hold it as
/// active: unknown, archived or reassigned away. An inactive contract with a stakeholder
/// that is `Role::Confirming` in that view, and that this participant hosts with a
/// confirming permission (`confirming`, never every hosted party), rejects **that view**
/// as `consistency`. The answer is `(index into views, rejection)` for each rejected view.
///
/// **The copy a view carries of a used contract proves integrity, not existence.** The salt
/// is free (the submitter can pick any salt, and a recipient of a copy never sees the
/// transaction that created it, so it cannot tell a real salt from an invented one), so a
/// submitter can compute a self-consistent copy of a contract nobody created, naming
/// any party as signatory, and [`check_input_contracts`] passes it. Check 4 and
/// [`check_view_domain`] both concede a contract the store does not hold, so before
/// this check the copy reached conformance and ran under the signatory's authority.
/// The same concession let a contract active on domain A be used on domain B, whose
/// hosts of the signatory never held it there.
///
/// **Why every received view's creates are exempt, not one view's.** `decompose`
/// makes a contract an earlier root, or a sibling subview, created into an input of
/// the view that uses it, and no store holds it before the verdict
/// (`tests/two_phase.rs`'s mint-then-transfer). Canton removes every contract created
/// in the views a participant sees before its activeness check
/// (`ExtractUsedAndCreated`). A hosted confirming stakeholder of such a contract is an
/// informee of its create, so its host always receives the creating view.
///
/// **Why used contracts, not declared inputs.** Canton judges the contracts a view's
/// actions use, and the store a participant validates against is prefetched from the
/// same targets, so a declared input the core never uses would read as unknown even
/// where it is held. Such an input runs no code, and this check ignores it.
///
/// **Why confirming permission.** An observation-permission host does not answer,
/// and a rejection from it would block its own write of a transaction its co-hosts
/// committed.
///
/// The stakeholders are read from the view's own copy of the contract, whose integrity
/// [`check_input_contracts`] establishes for a top that reaches conformance; a used
/// contract with no copy fails conformance, and is skipped here. A view that failed
/// that check may be judged on a copy nobody verified, which can only add a rejection
/// to a view that already has one.
///
/// **A store failure is not a rejection**: it leaves through `?`, as in check 4. Each
/// contract is read at most once per envelope.
///
/// Derived from Canton's `TransactionProcessingSteps` (the activeness result,
/// `inactive = unknown ++ notActive`) and `TransactionConfirmationResponsesFactory`
/// (`stakeholderOfUsedContractIsHostedConfirmingParty`, `InactiveContracts`),
/// `digital-asset/canton` at `3694e3f`, read 2026-12-08.
pub fn check_envelope_inputs_held(views: &[&View], store: &dyn LedgerStore,
    confirming: &BTreeSet<PartyId>) -> Result<Vec<(usize, ViewRejection)>, StoreError>
{
    use crate::view::CoreKind;
    let created: BTreeSet<&ContractId> = views.iter()
        .flat_map(|v| v.core.iter())
        .filter_map(|a| match &a.kind {
            CoreKind::Create(c) => Some(&c.contract_id),
            _ => None,
        })
        .collect();
    let mut status: BTreeMap<ContractId, ContractStatus> = BTreeMap::new();
    let mut out = Vec::new();
    'views: for (i, v) in views.iter().enumerate() {
        let judges: BTreeSet<&PartyId> = v.informees.iter()
            .filter(|inf| inf.role == Role::Confirming && confirming.contains(&inf.party))
            .map(|inf| &inf.party)
            .collect();
        if judges.is_empty() { continue; }
        for a in &v.core {
            let target = match &a.kind {
                CoreKind::Exercise(e) => &e.target,
                CoreKind::Fetch(f) => &f.target,
                CoreKind::Create(_) => continue,
            };
            if created.contains(target) { continue; }
            let Some(copy) = v.inputs.iter().find(|c| &c.contract_id == target) else { continue };
            let Some(judge) = copy.signatories.iter().chain(copy.observers.iter())
                .find(|p| judges.contains(p)) else { continue };
            let state = match status.get(target) {
                Some(s) => s.clone(),
                None => {
                    let s = store.contract_info(target)?.status;
                    status.insert(target.clone(), s.clone());
                    s
                }
            };
            let state = match state {
                ContractStatus::Active => continue,
                ContractStatus::Unknown => "unknown",
                ContractStatus::Archived => "archived",
                ContractStatus::ReassignedAway { .. } => "reassigned away",
            };
            out.push((i, ViewRejection::new(ReasonCode::Consistency, format!(
                "input contract {} is {state} here, and its stakeholder {} is a confirming party \
                 this participant hosts", target.0, judge.0))));
            continue 'views;
        }
    }
    Ok(out)
}

/// §9's check 5, for a root view. A caller runs it only where the view's spine
/// is empty, because a nested action's authority comes from its parent exercise,
/// and conformance (check 3) judges that as the interpreter re-runs the subtree.
pub fn check_view_root_authorization(subtree: &Action, submitters: &[PartyId])
    -> Result<(), ViewRejection>
{
    check_root_authorization(&shell(subtree, submitters))
        .map_err(|e| ViewRejection::new(ReasonCode::RootAuthorization, e.to_string()))
}

/// §9's check 7. Recompute the view's informee set and each informee's role from
/// the core and the view's input contracts, then compare against what the view
/// declares.
///
/// §6.6 puts the declared set inside the view hash, so a submitter cannot tell
/// two recipients different stories about it. This check is what makes §18's
/// third accept mean anything, because a condition on a check nobody runs is not
/// a condition.
pub fn check_view_informees(v: &View, subtree: &Action, store: &dyn LedgerStore)
    -> Result<Result<(), ViewRejection>, StoreError>
{
    let mut index = ContractIndex::new();
    for c in v.inputs_deep() { index.insert(c); }
    let layered = LayeredStore { inputs: &index, store };
    // `locals` is built from the whole reassembled subtree, not from one core
    // action, because a target this loop resolves may be a contract created
    // anywhere below the core — in a fold or in a subview — and only the full
    // subtree makes that create visible. The per-action loop below still reads
    // each core action through `as_bare_action()`: a role is a property of one
    // action's own target and actors, and evaluating it against the bare
    // action rather than the whole subtree is what keeps this check per-action
    // as §9 states it, with `locals` supplying only the lookups a bare action
    // cannot answer on its own.
    let locals = index_local_stakeholders(&shell(subtree, &[]));

    let mut computed: Option<BTreeMap<PartyId, Role>> = None;
    for (i, a) in v.core.iter().enumerate() {
        let roles = action_roles(&a.kind.as_bare_action(), &layered, &locals)?;
        match &computed {
            None => computed = Some(roles),
            // §6.1 folds a child into its parent's core only when the two role
            // maps are equal. A core whose actions disagree was never a legal
            // fold, and no informee list describes it.
            Some(first) if *first != roles => return Ok(Err(ViewRejection::new(
                ReasonCode::Informees,
                format!("core action {i} has a different informee role map from the core's first"),
            ))),
            Some(_) => {}
        }
    }
    let computed = match computed {
        Some(c) => c,
        None => return Ok(Err(ViewRejection::new(
            ReasonCode::Informees, "a view with an empty core has no informee set".to_string()))),
    };

    let declared: BTreeMap<PartyId, Role> =
        v.informees.iter().map(|i| (i.party.clone(), i.role)).collect();
    if declared.len() != v.informees.len() {
        return Ok(Err(ViewRejection::new(
            ReasonCode::Informees, "the declared informee list names one party twice".to_string())));
    }
    if declared != computed {
        return Ok(Err(ViewRejection::new(ReasonCode::Informees,
            format!("declared {declared:?}, recomputed {computed:?}"))));
    }
    let confirmers = computed.values().filter(|r| **r == Role::Confirming).count();
    if v.threshold != confirmers {
        return Ok(Err(ViewRejection::new(ReasonCode::Informees,
            format!("threshold {} is not the confirmer count {confirmers}", v.threshold))));
    }
    Ok(Ok(()))
}

/// Piece 5-2's check 0, submitter authentication (K10), run before §9's eight
/// and over the whole envelope: its request signature verifies against the
/// sender's member key, and the sender hosts every submitter, both as of the
/// request's own sequence `seq`. A failure rejects every view.
///
/// **The sequencer's `sender` is what this authenticates.** Checks 5 and 6
/// read `env.submitters`; the root hash binds that list and the request
/// signature binds the root hash, so after this check the list is the sender's
/// own claim, and the hosting rule says the sender may make it.
pub fn check_submitters(env: &crate::ViewEnvelope, sender: &str, domain: &DomainId,
    topo: &altcanton_model::Topology, seq: u64) -> Result<(), ViewRejection>
{
    use crate::signature::{request_hash, verify};
    let reject = |detail: String| Err(ViewRejection::new(ReasonCode::SubmitterAuthentication, detail));
    let Some(key) = topo.member_key(sender, seq) else {
        return reject(format!("sender {sender} has no member key at sequence {seq}"));
    };
    // A3: a key signs only under a scheme the domain accepts at the request's sequence.
    if !topo.accepts(key.scheme(), seq) {
        return reject(format!("sender {sender}'s key is {}, which the domain does not accept \
            at sequence {seq}", key.scheme()));
    }
    if !verify(&key, &request_hash(domain, &env.root_hash), &env.request_signature) {
        return reject(format!("the request signature does not verify against {sender}'s key \
            at sequence {seq}"));
    }
    // Piece 6, H5: a local submitter's sender hosts it with `Submission`, which
    // the fold allows only at threshold 1; an external one's hosts it at all.
    for s in &env.submitters {
        if !topo.may_submit(s, sender, seq) {
            return reject(format!("submitter {} is not hosted by the sender {sender} with permission \
                to submit at sequence {seq}", s.0));
        }
    }
    // Piece 5-3 (K4): an external submitter signs too, with its own keys, as many
    // as its threshold asks (A4b). The signatures present must be exactly the
    // external submitters', so the store holds no signature nobody checked.
    let mut signed: std::collections::BTreeMap<&PartyId, Vec<&crate::signature::Signature>> = Default::default();
    for (party, signature) in &env.party_signatures {
        signed.entry(party).or_default().push(signature);
    }
    let hash = crate::signature::party_hash(domain, &env.root_hash);
    for s in &env.submitters {
        let Some(keys) = topo.party_keys(s, seq) else { continue };
        let Some(signatures) = signed.remove(s) else {
            return reject(format!("external submitter {} did not sign the request", s.0));
        };
        check_party_quorum(s, &keys, &signatures, &hash, topo, seq).or_else(reject)?;
    }
    if let Some(party) = signed.keys().next() {
        return reject(format!("party {} signed, and it is not an external submitter", party.0));
    }
    Ok(())
}

/// An external party's signatures over `hash` meet its key set as of `seq` (the crypto
/// agility design's A4b, Canton's `PartyToKeyMapping` threshold): each is by a key of the
/// set, no key signs twice, each verifies, and at least `threshold` of them do.
///
/// **A signature by a key of a scheme the domain no longer accepts is refused**, not
/// skipped (A3): a party left on a retired scheme can no longer act, and its contracts
/// freeze. Check 0 and the reassignment check share this, so the two cannot drift.
pub fn check_party_quorum(party: &PartyId, keys: &altcanton_model::topology::PartyKeys,
    signatures: &[&crate::signature::Signature], hash: &crate::Hash, topo: &altcanton_model::Topology, seq: u64)
    -> Result<(), String>
{
    // A set left without `threshold` keys of an accepted scheme is frozen, whatever signed.
    let usable = keys.keys.iter().filter(|k| topo.accepts(k.scheme(), seq)).count();
    if (usable as u64) < u64::from(keys.threshold)
        && let Some(retired) = keys.keys.iter().find(|k| !topo.accepts(k.scheme(), seq))
    {
        return Err(format!("external submitter {}'s key is {}, which the domain does not accept \
            at sequence {seq}", party.0, retired.scheme()));
    }
    let mut seen = std::collections::BTreeSet::new();
    for signature in signatures {
        let fp = signature.signed_by();
        let Some(key) = keys.keys.iter().find(|k| k.fingerprint() == fp) else {
            return Err(format!("external submitter {} signed with a key that is not its own at sequence {seq}",
                party.0));
        };
        if !seen.insert(fp) {
            return Err(format!("external submitter {}'s key {} signed twice", party.0, fp));
        }
        if !topo.accepts(key.scheme(), seq) {
            return Err(format!("external submitter {}'s key is {}, which the domain does not accept \
                at sequence {seq}", party.0, key.scheme()));
        }
        if !crate::signature::verify(key, hash, signature) {
            return Err(format!("external submitter {}'s signature does not verify against its key \
                at sequence {seq}", party.0));
        }
    }
    if (seen.len() as u64) < u64::from(keys.threshold) {
        return Err(format!("external submitter {} signed with {} of its keys, and its threshold is {} \
            at sequence {seq}", party.0, seen.len(), keys.threshold));
    }
    Ok(())
}

/// Code identity C5, after Canton's `ModelConformanceChecker.checkTxPackageVetting`
/// (read 2026-12-01 at canton `3694e3f`): every package `v`'s subtree runs is vetted, as of
/// `seq`, by every participant hosting one of `v`'s informees. Otherwise `unvetted_package`.
///
/// **The packages a subtree runs** are every create's own package, every input contract's
/// recorded package, and the interface build every exercise and fetch through an interface
/// records (#264, I8). Every exercise and fetch targets a create or an input, because a target
/// the subtree did not create is an input (§6.3). Canton's `Blinding.partyPackages` reads the
/// same sources off the nodes a party sees.
///
/// **It reads the declared informees.** Check 7 recomputes them, so a view that leaves out
/// a party to skip that party's host here is rejected there. An informee no participant
/// hosts at `seq` has no host to ask; the checks that read hosting judge it.
pub fn check_view_vetting(v: &View, subtree: &Action, topology: &Topology, seq: u64)
    -> Result<(), ViewRejection>
{
    let tx = shell(subtree, &[]);
    // Each package with the module it runs as: a vetting under another module's name does
    // not count (found by independent review).
    let mut packages: BTreeSet<(&str, PackageId)> = tx.preorder().into_iter()
        .filter_map(|(_, a)| match a {
            Action::Create(c) => Some((c.code_ref.module.as_str(), c.package)),
            // #264, I8: the interface build an exercise or a fetch through an interface ran, as
            // Canton's `packageIds` returns `interfaceId.packageId` beside the template's.
            Action::Exercise(e) => e.interface.as_ref().map(|i| (i.code_ref.module.as_str(), i.package)),
            Action::Fetch(f) => f.interface.as_ref().map(|i| (i.code_ref.module.as_str(), i.package)),
        })
        .collect();
    let inputs = v.inputs_deep();
    packages.extend(inputs.iter().map(|c| (c.code_ref.module.as_str(), c.package)));
    // Piece 6: every host of an informee receives the view, an observer included,
    // so each must have vetted every package, as Canton's
    // `checkPackagesVetted` asks of every participant hosting an informee.
    for informee in &v.informees {
        let Some(hosts) = topology.hosts_of(&informee.party, seq) else { continue };
        for host in hosts.keys() {
            if let Some((m, p)) = packages.iter().find(|(m, p)| !topology.vets(host, m, p, seq)) {
                return Err(ViewRejection::new(ReasonCode::UnvettedPackage, format!(
                    "participant {host}, which hosts informee {}, has not vetted package {} as module {m}",
                    informee.party.0, p.to_hex())));
            }
        }
    }
    Ok(())
}

/// The ledger time design, L5: a request's ledger time is within `tolerance`
/// microseconds of the record time its ordering authority stamped, on either side.
/// Canton's two-sided `TimeValidator.checkTimestamps` (read 2026-12-03 at `3694e3f`).
///
/// **Saturating, and never `abs()`**: `ledger_time - record_time` overflows for
/// times near `i64`'s ends, and `abs` panics at `i64::MIN`. A request whose time
/// the codec let through still cannot crash a recipient here.
pub fn check_ledger_time(ledger_time: i64, record_time: i64, tolerance: i64) -> Result<(), ViewRejection> {
    if !ledger_time_within(ledger_time, record_time, tolerance) {
        return Err(ViewRejection::new(ReasonCode::LedgerTime, format!(
            "ledger time {ledger_time} µs is outside {tolerance} µs of record time {record_time} µs")));
    }
    Ok(())
}

/// [`check_ledger_time`]'s rule without its message, apart so that a Kani proof
/// (issue #474, `proofs.rs`) can cover every input: the message's number formatting makes
/// the solver's formula too large to finish.
pub(crate) fn ledger_time_within(ledger_time: i64, record_time: i64, tolerance: i64) -> bool {
    let earliest = record_time.saturating_sub(tolerance);
    let latest = record_time.saturating_add(tolerance);
    ledger_time >= earliest && ledger_time <= latest
}

/// The ledger time design, L4 and L5, over every input copy the view and its subviews
/// declare, duplicates included, so two copies of one id cannot each pass by being
/// checked as the other.
///
/// **The id first.** A copy whose id does not derive from its own salt, creation time
/// and fields is refused with `ReasonCode::ContractId`: nothing it says is believed,
/// so its `created_at` is not read. Canton recomputes an input's id the same way
/// (`ContractAuthenticator`, `UnicumGenerator.recomputeUnicum`, read 2026-12-03 at
/// `3694e3f`).
///
/// **Then the time.** An authentic input created after `ledger_time` is refused with
/// `ReasonCode::InputFromTheFuture`, Canton's
/// `ContractConsistencyChecker.assertInputContractsInPast` (read 2026-12-04 at
/// `3694e3f`). Equal passes: a contract created earlier in the same transaction carries
/// the transaction's own time.
pub fn check_input_contracts(v: &View, ledger_time: i64) -> Result<(), ViewRejection> {
    let mut copies = Vec::new();
    every_input_copy(v, &mut copies);
    for c in &copies {
        if c.derived_id() != c.contract_id {
            return Err(ViewRejection::new(ReasonCode::ContractId, format!(
                "input contract {} does not derive from its salt, creation time and fields",
                c.contract_id.0)));
        }
    }
    if let Some(c) = copies.iter().find(|c| c.created_at > ledger_time) {
        return Err(ViewRejection::new(ReasonCode::InputFromTheFuture, format!(
            "input contract {} was created at {} µs, after the ledger time {ledger_time} µs",
            c.contract_id.0, c.created_at)));
    }
    Ok(())
}

fn every_input_copy<'a>(v: &'a View, out: &mut Vec<&'a crate::view::InputContract>) {
    out.extend(v.inputs.iter());
    for s in &v.subviews { every_input_copy(&s.view, out); }
}

#[cfg(test)]
mod tests {
    use super::{check_ledger_time, check_submitters};
    use crate::hash::Hash;
    use crate::reason::ReasonCode;
    use crate::signature::{request_hash, sign};
    use crate::ViewEnvelope;
    use altcanton_model::{DomainId, PartyId, Topology};
    use crate::signature::SigningKey;

    fn key(id: &str) -> SigningKey { SigningKey::from_bytes(&[id.as_bytes()[1]; 32]) }
    fn dom() -> DomainId { DomainId::new("domain-a").unwrap() }
    fn topo() -> Topology {
        Topology::parse("alice=p1,bob=p2").unwrap().with_member_keys(|id| crate::signature::public_key(&key(id)))
    }

    /// An envelope from `sender`'s point of view, signed by `signer` for `domain`.
    fn envelope(submitters: &[&str], signer: &str, domain: &DomainId) -> ViewEnvelope {
        let root_hash = Hash([5; 32]);
        ViewEnvelope { root_hash, ledger_time: 0, submitters: submitters.iter().map(|s| PartyId(s.to_string())).collect(),
            root_view_hashes: Vec::new(), tops: Vec::new(),
            request_signature: sign(&key(signer), &request_hash(domain, &root_hash)),
            party_signatures: Vec::new() }
    }

    fn code(r: Result<(), crate::ViewRejection>) -> ReasonCode { r.unwrap_err().code }

    #[test]
    fn a_request_its_sender_signed_for_parties_it_hosts_passes() {
        check_submitters(&envelope(&["alice"], "p1", &dom()), "p1", &dom(), &topo(), 0).unwrap();
    }

    /// Section 10's first condition: the signature is another member's.
    #[test]
    fn a_request_signed_by_another_member_is_refused() {
        let e = envelope(&["alice"], "p2", &dom());
        assert_eq!(code(check_submitters(&e, "p1", &dom(), &topo(), 0)), ReasonCode::SubmitterAuthentication);
    }

    /// The domain is signed, so a request replayed on another domain fails.
    #[test]
    fn a_request_signed_for_another_domain_is_refused() {
        let e = envelope(&["alice"], "p1", &DomainId::new("domain-b").unwrap());
        assert_eq!(code(check_submitters(&e, "p1", &dom(), &topo(), 0)), ReasonCode::SubmitterAuthentication);
    }

    /// Section 10's second condition: a validly signed request naming a
    /// submitter its sender does not host. p1 signs honestly for bob.
    #[test]
    fn a_sender_that_does_not_host_a_submitter_is_refused() {
        let e = envelope(&["alice", "bob"], "p1", &dom());
        let r = check_submitters(&e, "p1", &dom(), &topo(), 0).unwrap_err();
        assert_eq!(r.code, ReasonCode::SubmitterAuthentication);
        assert!(r.detail.contains("bob"), "{r}");
    }

    /// Piece 6, H5: a local submitter's sender hosts it with `Submission`. A
    /// host that only confirms or observes for alice is refused, and her
    /// submitting host passes.
    #[test]
    fn only_a_submitting_host_submits_for_a_local_party() {
        use altcanton_model::topology::{Mapping, Permission};
        let hosting = |perms: [(&str, Permission); 3]| Topology::from_hostings([Mapping::Hosting {
            party: PartyId("alice".into()), threshold: 1,
            hosts: perms.iter().map(|(h, p)| (h.to_string(), *p)).collect() }])
            .with_member_keys(|id| crate::signature::public_key(&key(id)));
        let t = hosting([("p1", Permission::Submission), ("p2", Permission::Confirmation),
            ("p3", Permission::Observation)]);
        check_submitters(&envelope(&["alice"], "p1", &dom()), "p1", &dom(), &t, 0).unwrap();
        for sender in ["p2", "p3"] {
            let r = check_submitters(&envelope(&["alice"], sender, &dom()), sender, &dom(), &t, 0)
                .unwrap_err();
            assert!(r.detail.contains("permission to submit"), "{sender}: {r}");
        }
    }

    /// Carol's own key, and carol herself: external, `name::fingerprint` under it.
    fn carol_key() -> SigningKey { SigningKey::from_bytes(&[42; 32]) }
    fn carol() -> PartyId { PartyId::with_fingerprint("carol", &crate::signature::public_key(&carol_key())) }

    /// p1 keyed, then carol's key, then carol and alice on p1, all folded at 0.
    fn with_carol() -> Topology {
        use altcanton_model::topology::{Mapping, Op, TopologyTransaction};
        let alice = PartyId::with_fingerprint("alice", &crate::signature::public_key(&key("p1")));
        let mut t = Topology::genesis();
        for mapping in [Mapping::Member { id: "p1".into(), key: Some(crate::signature::public_key(&key("p1"))) },
            Mapping::PartyKey { party: carol(), keys: altcanton_model::topology::PartyKeys::single(crate::signature::public_key(&carol_key())) },
            Mapping::single_host(carol(), "p1"),
            Mapping::single_host(alice, "p1")]
        {
            t.fold(0, TopologyTransaction { op: Op::Replace, serial: 1, mapping }).unwrap();
        }
        t
    }

    /// An envelope from p1 naming alice and carol, with `party_signatures`.
    fn external(party_signatures: Vec<(PartyId, crate::signature::Signature)>) -> ViewEnvelope {
        let alice = PartyId::with_fingerprint("alice", &crate::signature::public_key(&key("p1")));
        let mut e = envelope(&[], "p1", &dom());
        e.submitters = vec![alice, carol()];
        e.party_signatures = party_signatures;
        e
    }

    fn carol_signs(k: &SigningKey, domain: &DomainId) -> (PartyId, crate::signature::Signature) {
        (carol(), sign(k, &crate::signature::party_hash(domain, &Hash([5; 32]))))
    }

    /// Piece 5-3 (K4): an external submitter's own signature passes, and its
    /// local co-submitter needs none.
    #[test]
    fn an_external_submitters_own_signature_passes() {
        check_submitters(&external(vec![carol_signs(&carol_key(), &dom())]), "p1", &dom(), &with_carol(), 1)
            .unwrap();
    }

    /// Section 10's third condition, each way it fails: no signature, another
    /// key's, one made for another domain, a second one, and the request
    /// signature's own key standing in for the party's.
    #[test]
    fn an_external_submitter_without_its_own_signature_is_refused() {
        let other_domain = DomainId::new("domain-b").unwrap();
        let cases = [
            ("did not sign", vec![]),
            ("not its own", vec![carol_signs(&key("p1"), &dom())]),
            ("does not verify", vec![carol_signs(&carol_key(), &other_domain)]),
            ("signed twice", vec![carol_signs(&carol_key(), &dom()), carol_signs(&carol_key(), &dom())]),
        ];
        for (why, sigs) in cases {
            let r = check_submitters(&external(sigs), "p1", &dom(), &with_carol(), 1).unwrap_err();
            assert_eq!(r.code, ReasonCode::SubmitterAuthentication, "{r}");
            assert!(r.detail.contains(why), "{why}: {r}");
        }
        // The participant's request signature over the party hash is not carol's.
        let forged = (carol(), sign(&key("p1"), &crate::signature::party_hash(&dom(), &Hash([5; 32]))));
        assert!(check_submitters(&external(vec![forged]), "p1", &dom(), &with_carol(), 1).is_err());
    }

    /// The crypto agility design, A3: check 0 reads the schemes the domain accepts at
    /// the request's sequence, for the sender's key and an external submitter's. Both
    /// histories are folded unchecked: before stage A4a and B no domain whose keys can
    /// sign reaches them.
    ///
    /// Retiring Ed25519 after sequence 1 stops p1 from sending from sequence 2. A key
    /// of a scheme the domain never accepted stops carol, with the acceptance named,
    /// not with a signature that fails to verify.
    #[test]
    fn check_0_refuses_a_key_whose_scheme_the_domain_does_not_accept() {
        use altcanton_model::topology::{Mapping, Op, TopologyTransaction, DEFAULT_LEDGER_TIME_TOLERANCE_MICROS,
            DEFAULT_RECONCILIATION_INTERVAL_SECS};
        use altcanton_model::{PublicKey, SigningScheme};
        let e = external(vec![carol_signs(&carol_key(), &dom())]);
        let mut t = with_carol();
        t.fold_unchecked(1, TopologyTransaction { op: Op::Replace, serial: 1, mapping: Mapping::DomainParameters {
            ledger_time_tolerance_micros: DEFAULT_LEDGER_TIME_TOLERANCE_MICROS,
            reconciliation_interval_secs: DEFAULT_RECONCILIATION_INTERVAL_SECS,
            signing_schemes: [SigningScheme::MlDsa65].into() } });
        check_submitters(&e, "p1", &dom(), &t, 1).unwrap();
        let r = check_submitters(&e, "p1", &dom(), &t, 2).unwrap_err();
        assert_eq!(r.code, ReasonCode::SubmitterAuthentication, "{r}");
        assert!(r.detail.contains("sender p1's key is ed25519, which the domain does not accept"), "{r}");

        let mut t = with_carol();
        let ml_dsa = PublicKey::new(SigningScheme::MlDsa65, vec![7; SigningScheme::MlDsa65.key_len()]).unwrap();
        t.fold_unchecked(1, TopologyTransaction { op: Op::Replace, serial: 2,
            mapping: Mapping::PartyKey { party: carol(), keys: altcanton_model::topology::PartyKeys::single(ml_dsa) } });
        let r = check_submitters(&e, "p1", &dom(), &t, 2).unwrap_err();
        assert!(r.detail.contains("carol"), "{r}");
        assert!(r.detail.contains("is ml-dsa-65, which the domain does not accept"), "{r}");
    }

    /// The crypto agility design's AC4 (A4b): carol as a hybrid, two keys at threshold 2,
    /// is refused when only one of them signed, either one, and passes with both. At
    /// threshold 1 either key alone passes.
    #[test]
    fn check_0_refuses_a_hybrid_party_signed_by_one_of_its_two_keys() {
        use altcanton_model::topology::{Mapping, Op, PartyKeys, TopologyTransaction};
        let second = SigningKey::from_bytes(&[33; 32]);
        let with = |threshold| {
            let mut t = with_carol();
            t.fold_unchecked(0, TopologyTransaction { op: Op::Replace, serial: 2, mapping: Mapping::PartyKey {
                party: carol(), keys: PartyKeys { threshold, keys: [crate::signature::public_key(&carol_key()),
                    crate::signature::public_key(&second)].into() } } });
            t
        };
        let both = vec![carol_signs(&carol_key(), &dom()), carol_signs(&second, &dom())];
        check_submitters(&external(both.clone()), "p1", &dom(), &with(2), 1).unwrap();
        for one in [&both[..1], &both[1..]] {
            let r = check_submitters(&external(one.to_vec()), "p1", &dom(), &with(2), 1).unwrap_err();
            assert_eq!(r.code, ReasonCode::SubmitterAuthentication, "{r}");
            assert!(r.detail.contains("signed with 1 of its keys, and its threshold is 2"), "{r}");
            check_submitters(&external(one.to_vec()), "p1", &dom(), &with(1), 1).unwrap();
        }
        // One key signing twice is one key, not two.
        let twice = vec![both[0].clone(), both[0].clone()];
        assert!(check_submitters(&external(twice), "p1", &dom(), &with(2), 1).unwrap_err().detail.contains("signed twice"));
    }

    /// #285 stage B, AC4 with real keys of both schemes: carol as an Ed25519 + ML-DSA-65
    /// hybrid at threshold 2, folded through the fold, which checks each key's scheme, once the domain accepts both,
    /// is refused with either key's signature alone and passes with both. A sender whose
    /// member key is ML-DSA-65 signs its request as an Ed25519 sender does.
    #[test]
    fn check_0_holds_an_ed25519_and_ml_dsa_65_hybrid_to_both_keys() {
        use altcanton_model::topology::{Mapping, Op, PartyKeys, TopologyTransaction,
            DEFAULT_LEDGER_TIME_TOLERANCE_MICROS, DEFAULT_RECONCILIATION_INTERVAL_SECS};
        use altcanton_model::SigningScheme;
        let lattice = SigningKey::ml_dsa_65_deterministic(&[34; 32]);
        let p1 = SigningKey::ml_dsa_65_deterministic(&[35; 32]);
        let mut t = with_carol();
        for (seq, serial, mapping) in [
            (1, 1, Mapping::DomainParameters { ledger_time_tolerance_micros: DEFAULT_LEDGER_TIME_TOLERANCE_MICROS,
                reconciliation_interval_secs: DEFAULT_RECONCILIATION_INTERVAL_SECS,
                signing_schemes: [SigningScheme::Ed25519, SigningScheme::MlDsa65].into() }),
            (2, 2, Mapping::PartyKey { party: carol(), keys: PartyKeys { threshold: 2,
                keys: [carol_key().public_key().clone(), lattice.public_key().clone()].into() } }),
            (2, 2, Mapping::Member { id: "p1".into(), key: Some(p1.public_key().clone()) }),
        ] {
            t.fold(seq, TopologyTransaction { op: Op::Replace, serial, mapping }).unwrap();
        }
        let mut e = external(vec![carol_signs(&carol_key(), &dom()), carol_signs(&lattice, &dom())]);
        e.request_signature = sign(&p1, &crate::signature::request_hash(&dom(), &e.root_hash));
        check_submitters(&e, "p1", &dom(), &t, 3).unwrap();
        for one in [carol_signs(&carol_key(), &dom()), carol_signs(&lattice, &dom())] {
            let mut single = e.clone();
            single.party_signatures = vec![one];
            let r = check_submitters(&single, "p1", &dom(), &t, 3).unwrap_err();
            assert!(r.detail.contains("signed with 1 of its keys, and its threshold is 2"), "{r}");
        }
        // p1's old Ed25519 request signature no longer stands for it.
        let mut stale = e.clone();
        stale.request_signature = sign(&key("p1"), &crate::signature::request_hash(&dom(), &e.root_hash));
        assert_eq!(check_submitters(&stale, "p1", &dom(), &t, 3).unwrap_err().code, ReasonCode::SubmitterAuthentication);
    }

    /// A party signature nobody asked for is refused, so nothing unchecked is
    /// kept: alice is local, and her signature is not carol's.
    #[test]
    fn a_party_signature_by_a_local_submitter_is_refused() {
        let alice = PartyId::with_fingerprint("alice", &crate::signature::public_key(&key("p1")));
        let extra = (alice, sign(&key("p1"), &crate::signature::party_hash(&dom(), &Hash([5; 32]))));
        let r = check_submitters(&external(vec![carol_signs(&carol_key(), &dom()), extra]), "p1", &dom(),
            &with_carol(), 1).unwrap_err();
        assert!(r.detail.contains("not an external submitter"), "{r}");
    }

    /// A sender admitted with no key cannot sign, so nothing it sends passes.
    #[test]
    fn a_keyless_sender_is_refused() {
        let e = envelope(&["alice"], "p1", &dom());
        let keyless = Topology::parse("alice=p1").unwrap();
        assert_eq!(code(check_submitters(&e, "p1", &dom(), &keyless, 0)), ReasonCode::SubmitterAuthentication);
    }

    /// L5's boundaries: exactly the tolerance away passes on both sides, one
    /// microsecond further fails on both sides.
    #[test]
    fn the_ledger_time_check_is_two_sided_and_inclusive() {
        let (rt, tol) = (1_000_000_000, 60_000_000);
        assert!(check_ledger_time(rt, rt, tol).is_ok());
        assert!(check_ledger_time(rt - tol, rt, tol).is_ok());
        assert!(check_ledger_time(rt + tol, rt, tol).is_ok());
        assert_eq!(check_ledger_time(rt - tol - 1, rt, tol).unwrap_err().code, ReasonCode::LedgerTime);
        assert_eq!(check_ledger_time(rt + tol + 1, rt, tol).unwrap_err().code, ReasonCode::LedgerTime);
    }

    /// No overflow and no panic at `i64`'s ends.
    #[test]
    fn the_ledger_time_check_saturates_at_the_ends() {
        assert!(check_ledger_time(i64::MIN, i64::MIN, 60).is_ok());
        assert!(check_ledger_time(i64::MAX, i64::MAX, 60).is_ok());
        assert!(check_ledger_time(i64::MIN, i64::MAX, 60).is_err());
        assert!(check_ledger_time(i64::MAX, i64::MIN, i64::MAX).is_err());
    }

    // ---- the ledger time design, L4 and L5: the inputs ----

    use super::check_input_contracts;
    use crate::view::{Anchor, InputContract, Subview, View};

    const LT: i64 = 1_764_000_123_456_789;

    /// An authentic input created at `created_at`.
    fn input(created_at: i64, n: i64) -> InputContract {
        let mut c = InputContract { contract_id: altcanton_model::ContractId(String::new()),
            salt: altcanton_model::Salt([n as u8; 32]), created_at,
            package: altcanton_model::PackageId([7; 32]), code_ref: altcanton_model::CodeRef::new("m", "T"),
            signatories: vec![PartyId("alice".into())], observers: vec![PartyId("bob".into())],
            arguments: altcanton_model::fm!{"n" => n} };
        c.contract_id = c.derived_id();
        c
    }

    fn view_with(inputs: Vec<InputContract>, below: Vec<InputContract>) -> View {
        let leaf = View { core: Vec::new(), inputs: below, informees: Vec::new(), threshold: 0, subviews: Vec::new() };
        View { core: Vec::new(), inputs, informees: Vec::new(), threshold: 0,
            subviews: vec![Subview { anchor: Anchor { core_index: 0, position: 0 }, view: leaf }] }
    }

    #[test]
    fn authentic_inputs_created_before_the_ledger_time_pass() {
        assert!(check_input_contracts(&view_with(vec![input(LT - 1, 1)], vec![input(0, 2)]), LT).is_ok());
    }

    /// Every field the id commits to, one at a time, on a copy in the view itself.
    #[test]
    fn an_input_changed_under_its_id_is_a_contract_id_fault() {
        type Tamper = fn(&mut InputContract);
        let tamperings: [(&str, Tamper); 8] = [
            ("salt", |c| c.salt.0[0] ^= 1),
            ("creation time", |c| c.created_at -= 1),
            ("package", |c| c.package.0[0] ^= 1),
            ("module", |c| c.code_ref.module.push('x')),
            ("name", |c| c.code_ref.name.push('x')),
            ("arguments", |c| c.arguments = altcanton_model::fm!{"n" => 9i64}),
            ("signatories", |c| c.signatories.push(PartyId("carol".into()))),
            ("observers", |c| c.observers.clear()),
        ];
        for (field, tamper) in tamperings {
            let mut c = input(LT - 1, 1);
            tamper(&mut c);
            let r = check_input_contracts(&view_with(vec![c], Vec::new()), LT);
            assert_eq!(code(r), ReasonCode::ContractId, "a changed {field}");
        }
    }

    /// L5's boundary: created at the ledger time passes, a microsecond later fails.
    /// A contract created earlier in the same transaction carries exactly its time.
    #[test]
    fn an_input_created_after_the_ledger_time_is_from_the_future() {
        assert!(check_input_contracts(&view_with(vec![input(LT, 1)], Vec::new()), LT).is_ok());
        let r = check_input_contracts(&view_with(vec![input(LT + 1, 1)], Vec::new()), LT);
        assert_eq!(code(r), ReasonCode::InputFromTheFuture);
    }

    /// The id comes first: a forged copy claiming a future time is refused as a forgery,
    /// because nothing an unauthenticated copy says is believed.
    #[test]
    fn a_forged_input_is_a_contract_id_fault_whatever_time_it_claims() {
        let mut c = input(LT - 1, 1);
        c.created_at = LT + 1;
        assert_eq!(code(check_input_contracts(&view_with(vec![c], Vec::new()), LT)), ReasonCode::ContractId);
    }

    /// Every copy, in every subview, duplicates included: an honest copy of an id in the
    /// view does not cover a forged copy of the same id below it, and a future input in a
    /// subview is found from the view above.
    #[test]
    fn a_subviews_copies_are_checked_from_the_view_above() {
        let honest = input(LT - 1, 1);
        let mut forged = honest.clone();
        forged.observers.clear();
        let r = check_input_contracts(&view_with(vec![honest], vec![forged]), LT);
        assert_eq!(code(r), ReasonCode::ContractId);
        let r = check_input_contracts(&view_with(Vec::new(), vec![input(LT + 1, 2)]), LT);
        assert_eq!(code(r), ReasonCode::InputFromTheFuture);
    }
}
