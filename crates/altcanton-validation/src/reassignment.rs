//! Piece 2c: moving one contract from one domain to another.
//!
//! **A reassignment is its own request kind, and it is one view.** An
//! unassignment on the source and an assignment on the target are each a
//! confirmation request with a single view and no subviews. The mediator reads
//! that view as it reads any other — six hashes and the informees — so it needs
//! no reassignment branch, which is also true of Canton's mediator (the
//! reassignment reading, §3). The design is
//! `docs/superpowers/specs/2026-09-27-altcanton-2c-reassignment-design.md`, whose
//! decisions this file cites as R1 to R10.
//!
//! **Only a reassigning participant judges.** A participant is reassigning when
//! it hosts some stakeholder on both domains. Any other participant abstains for
//! the confirming parties it hosts (R6, R7). Since piece 6 an abstain counts
//! towards its party's threshold becoming unreachable (H4), and H11 makes sure
//! each signatory has enough reassigning hosts to reach it.

use crate::hash::{anchors_hash, hash_with, informee_hash, inputs_hash, reassignment_root_hash,
    reassignment_root_hash_from_parts, submitters_hash, view_hash_from_parts, FieldHashes, Hash,
    REASSIGNMENT_ID_DS, REASSIGN_CORE_DS};
use crate::informee::{InformeeTree, InformeeView};
use crate::locks::LockRegistry;
use crate::reason::{ReasonCode, ViewRejection};
use crate::store::ContractStatus;
use crate::view::{Informee, InputContract, Role};
use altcanton_model::canon::{put_bytes, put_seed, put_str};
use altcanton_model::{ContractId, DomainId, PartyId, Seed, Topology};
use std::collections::{BTreeMap, BTreeSet};

/// What distinguishes the two halves.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum ReassignmentKind {
    /// T12: the submitter's applied head on the target's stream. A reassigning
    /// participant reads the target's map at exactly this sequence (R8).
    Unassign { target_topology_seq: u64 },
    /// The sequence the unassignment request was ordered at on the source, and
    /// the id R4 derives from it. A recipient recomputes the id; a reassigning
    /// participant compares it with the one it stored.
    Assign { unassignment_seq: u64, reassignment_id: Hash },
}

/// One reassignment's single view.
#[derive(Clone, PartialEq, Debug)]
pub struct ReassignmentView {
    /// Makes a retry a new request. Without it a rejected request sent again
    /// has the same root, and the mediator answers it with the first reject.
    pub seed: Seed,
    pub kind: ReassignmentKind,
    /// The whole contract. An assignment's recipient that never held it learns
    /// it from this copy; every holder compares the copy with its own.
    pub contract: InputContract,
    /// R3. An unassignment's is the stored counter plus one, and its
    /// assignment carries the same value.
    pub counter: u64,
    pub source: DomainId,
    pub target: DomainId,
    /// The stakeholders, signatories confirming (R5).
    pub informees: Vec<Informee>,
    pub threshold: usize,
}

/// What a recipient participant receives. The root hash is not a field: it is
/// computed from the view and the submitter, so there is nothing to disagree.
#[derive(Clone, PartialEq, Debug)]
pub struct ReassignmentEnvelope {
    pub submitter: PartyId,
    pub view: ReassignmentView,
    /// Piece 5-3, K13: the submitting participant's signature over the request
    /// hash, on both halves, as a `ViewEnvelope` carries one.
    pub request_signature: crate::signature::Signature,
    /// K13: an external submitter's own signatures over the party hash, as many
    /// as its key set's threshold (A4b), on the unassignment only. The assignment
    /// is bound to it by `reassignment_id`, so a second set would add nothing.
    pub party_signatures: Vec<crate::signature::Signature>,
}

impl ReassignmentView {
    pub fn is_unassign(&self) -> bool { matches!(self.kind, ReassignmentKind::Unassign { .. }) }

    /// The domain this half is ordered on: the source for an unassignment, the
    /// target for an assignment.
    pub fn ordered_on(&self) -> &DomainId {
        if self.is_unassign() { &self.source } else { &self.target }
    }
}

/// The informees and threshold R5 gives a contract: every stakeholder, the
/// signatories confirming. Sorted by party, so a builder and a checker agree.
pub fn stakeholder_informees(c: &InputContract) -> (Vec<Informee>, usize) {
    let sigs: BTreeSet<&PartyId> = c.signatories.iter().collect();
    let all: BTreeSet<&PartyId> = c.signatories.iter().chain(c.observers.iter()).collect();
    let informees = all.into_iter().map(|p| Informee {
        party: p.clone(),
        role: if sigs.contains(p) { Role::Confirming } else { Role::Plain },
    }).collect();
    (informees, sigs.len())
}

/// The core hash: every field of the view the other three field hashes do not
/// cover. **The domains are here as content**, which is R2: a reassignment asks
/// to move a contract between two named domains, and the view hash covers what
/// a view asks. It is not a replay guard; the delivering-domain comparison in
/// `check_reassignment` is.
pub fn core_hash(v: &ReassignmentView) -> Hash {
    let mut out = Vec::new();
    put_seed(&mut out, &v.seed);
    match &v.kind {
        ReassignmentKind::Unassign { target_topology_seq } => {
            out.push(0x01);
            out.extend_from_slice(&target_topology_seq.to_be_bytes());
        }
        ReassignmentKind::Assign { unassignment_seq, reassignment_id } => {
            out.push(0x02);
            out.extend_from_slice(&unassignment_seq.to_be_bytes());
            put_bytes(&mut out, &reassignment_id.0);
        }
    }
    out.extend_from_slice(&v.counter.to_be_bytes());
    put_str(&mut out, v.source.as_str());
    put_str(&mut out, v.target.as_str());
    hash_with(REASSIGN_CORE_DS, &out)
}

/// The four field hashes. Three are a transaction view's own functions, over
/// one input contract and no subviews, so the mediator's recomputation reads a
/// reassignment exactly as it reads a transaction's view.
pub fn field_hashes(v: &ReassignmentView) -> FieldHashes {
    FieldHashes {
        core: core_hash(v),
        inputs: inputs_hash(std::slice::from_ref(&v.contract)),
        informees: informee_hash(&v.informees, v.threshold),
        anchors: anchors_hash(&[]),
    }
}

pub fn view_hash(v: &ReassignmentView) -> Hash { view_hash_from_parts(&field_hashes(v), &[]) }

/// The request's identity, over its one view and its one submitter.
pub fn root_hash_of(env: &ReassignmentEnvelope) -> Hash {
    reassignment_root_hash(&[view_hash(&env.view)], std::slice::from_ref(&env.submitter))
}

/// The tree the mediator receives: one view, no subviews.
pub fn informee_tree(env: &ReassignmentEnvelope) -> InformeeTree {
    let f = field_hashes(&env.view);
    let vh = view_hash_from_parts(&f, &[]);
    let subs = submitters_hash(std::slice::from_ref(&env.submitter));
    InformeeTree {
        root_hash: reassignment_root_hash_from_parts(&[vh], subs),
        ledger_time: None,
        submitters_hash: subs,
        root_view_hashes: vec![vh],
        views: vec![InformeeView {
            view_hash: vh,
            core_hash: f.core,
            inputs_hash: f.inputs,
            anchors_hash: f.anchors,
            informees: env.view.informees.clone(),
            threshold: env.view.threshold,
            subview_hashes: Vec::new(),
        }],
        request_signature: altcanton_model::Signature::unsigned(),
    }
}

/// R4: `H(DS ‖ source ‖ target ‖ unassignment sequence ‖ contract id ‖ counter)`.
/// Canton's formula with this repository's request sequence in place of its
/// sequencing timestamp.
pub fn reassignment_id(source: &DomainId, target: &DomainId, unassignment_seq: u64,
    contract: &ContractId, counter: u64) -> Hash
{
    let mut out = Vec::new();
    put_str(&mut out, source.as_str());
    put_str(&mut out, target.as_str());
    out.extend_from_slice(&unassignment_seq.to_be_bytes());
    put_str(&mut out, &contract.0);
    out.extend_from_slice(&counter.to_be_bytes());
    hash_with(REASSIGNMENT_ID_DS, &out)
}

/// The confirming informees `hosted` holds: the parties a participant answers for.
pub fn confirming_hosted(v: &ReassignmentView, hosted: &BTreeSet<PartyId>) -> Vec<PartyId> {
    v.informees.iter()
        .filter(|i| i.role == Role::Confirming && hosted.contains(&i.party))
        .map(|i| i.party.clone()).collect()
}

/// Every confirming informee, hosted here or not. §11's audit reads it.
pub fn confirming(v: &ReassignmentView) -> Vec<PartyId> {
    v.informees.iter().filter(|i| i.role == Role::Confirming).map(|i| i.party.clone()).collect()
}

/// What this participant's store says about the contract, read before the
/// checks run so they stay a pure function.
#[derive(Clone, PartialEq, Debug)]
pub struct ReassignmentState {
    /// `Unknown` when the store does not hold the contract.
    pub status: ContractStatus,
    /// The domain the contract sits on, as the store recorded it.
    pub domain: Option<DomainId>,
    /// The stored counter, 0 for a contract never reassigned.
    pub counter: u64,
    /// The stored contract, for the copy comparison.
    pub stored: Option<InputContract>,
    /// The id of the unassignment that put the contract in transit, when it is.
    pub unassignment_id: Option<Hash>,
}

impl ReassignmentState {
    /// A contract this store does not hold.
    pub fn unknown() -> ReassignmentState {
        ReassignmentState { status: ContractStatus::Unknown, domain: None, counter: 0,
            stored: None, unassignment_id: None }
    }
}

/// Who is judging, and on what.
pub struct Judge<'a> {
    /// This participant's identifier, which topology names.
    pub node: &'a str,
    /// The domain that delivered the request, and the sequence it was ordered at.
    pub delivering: &'a DomainId,
    pub seq: u64,
    /// The participant that ordered the request, off the sequenced message.
    pub sender: &'a str,
    /// The last sequence this participant has read on the half's target, `None` when
    /// it has read none. Issue #256's check reads the target at the sequence an
    /// unassignment names, and a node behind it would judge an older topology.
    pub target_seen: Option<u64>,
    /// Every domain's map this participant reads. R7's rule reads two.
    pub maps: &'a BTreeMap<DomainId, Topology>,
    pub locks: &'a LockRegistry,
}

fn reject(detail: impl Into<String>) -> ViewRejection {
    ViewRejection::new(ReasonCode::Reassignment, detail)
}

/// Two copies of one contract agree, parties compared as sets. The package counts:
/// a copy naming another build would otherwise be stored under it by a target that
/// never held the contract.
fn same_contract(a: &InputContract, b: &InputContract) -> bool {
    let set = |v: &[PartyId]| v.iter().cloned().collect::<BTreeSet<_>>();
    a.contract_id == b.contract_id && a.salt == b.salt && a.created_at == b.created_at
        && a.package == b.package && a.code_ref == b.code_ref
        && a.arguments == b.arguments
        && set(&a.signatories) == set(&b.signatories) && set(&a.observers) == set(&b.observers)
}

/// Piece 5-3, K13: check 0 for one reassignment half, delivered on `domain` at
/// `seq` by `sender`, whose map there is `topo`.
///
/// The participant's signature is checked on both halves. An external
/// submitter's own signature is checked on the unassignment only, against its
/// key on the source at the unassignment's sequence, and a party signature
/// anywhere else is refused, so nothing is kept that nobody checked. The
/// sender hosting the submitter stays `check_reassignment`'s.
pub fn check_reassignment_signatures(env: &ReassignmentEnvelope, root: Hash, sender: &str,
    domain: &DomainId, topo: &Topology, seq: u64) -> Result<(), ViewRejection>
{
    use crate::signature::{party_hash, request_hash, verify};
    let reject = |detail: String| Err(ViewRejection::new(ReasonCode::SubmitterAuthentication, detail));
    let Some(key) = topo.member_key(sender, seq) else {
        return reject(format!("sender {sender} has no member key at sequence {seq}"));
    };
    // A3: a key signs only under a scheme the domain accepts at the request's sequence.
    if !topo.accepts(key.scheme(), seq) {
        return reject(format!("sender {sender}'s key is {}, which the domain does not accept \
            at sequence {seq}", key.scheme()));
    }
    if !verify(&key, &request_hash(domain, &root), &env.request_signature) {
        return reject(format!("the request signature does not verify against {sender}'s key \
            at sequence {seq}"));
    }
    let party_keys = if env.view.is_unassign() { topo.party_keys(&env.submitter, seq) } else { None };
    match party_keys {
        None if env.party_signatures.is_empty() => Ok(()),
        None => reject(format!("party {} signed, and only an external submitter's \
            unassignment carries a party signature", env.submitter.0)),
        Some(_) if env.party_signatures.is_empty() => reject(format!("external submitter {} did not sign \
            the unassignment", env.submitter.0)),
        Some(keys) => {
            let signatures: Vec<_> = env.party_signatures.iter().collect();
            crate::checks::check_party_quorum(&env.submitter, &keys, &signatures, &party_hash(domain, &root), topo, seq)
                .or_else(reject)
        }
    }
}

/// Piece 6, H11, Canton's `ReassigningParticipantsComputation`
/// (`participant/.../reassignment/ReassigningParticipantsComputation.scala`,
/// read 2026-11-30 at c548c9ba): **a stakeholder's reassigning participants are
/// its hosts on both domains, and every stakeholder needs at least one.** Every
/// confirming informee, a signatory, needs `t` of them that confirm on each
/// domain, its threshold there, or that side's vote could never settle it.
/// Piece 2c's "the same host on both domains" is the `n = 1, t = 1` case.
///
/// The `Err` names no party, for the reason `check_reassignment` gives.
pub fn check_reassigning_participants(informees: &[Informee], (src, source_seq): (&Topology, u64),
    (tgt, target_seq): (&Topology, u64)) -> Result<(), &'static str>
{
    for i in informees {
        let (Some(on_src), Some(on_tgt)) = (src.hosts_of(&i.party, source_seq), tgt.hosts_of(&i.party, target_seq))
        else {
            return Err("a stakeholder has no participant hosting it on both domains");
        };
        let both: Vec<&String> = on_src.keys().filter(|h| on_tgt.contains_key(*h)).collect();
        if both.is_empty() {
            return Err("a stakeholder has no participant hosting it on both domains");
        }
        if i.role != Role::Confirming { continue; }
        for (hosts, map, seq) in [(on_src, src, source_seq), (on_tgt, tgt, target_seq)] {
            let confirming = both.iter().filter(|h| hosts[h.as_str()].can_confirm()).count();
            if confirming < map.threshold_of(&i.party, seq).unwrap_or(1) as usize {
                return Err("a signatory has fewer confirming participants on both domains than its threshold");
            }
        }
    }
    Ok(())
}

/// Issues #256 and #280, after Canton's `ReassignmentValidation.checkPackagesVetted` and
/// `UsableSynchronizers.checkPackagesVetted` (read 2026-12-05 at canton `3694e3f`):
/// **every participant that hosts a stakeholder on `domain`, as of `seq`, has vetted the
/// package the contract records, under the module it runs as.** Otherwise
/// `unvetted_package`. It reads either side of a move.
///
/// - **The target** (#256). Canton runs it in three places: the submitter's
///   `UnassignmentRequest`, each reassigning participant's
///   `ReassigningParticipantUnassignmentValidator`, at the target timestamp the
///   unassignment names, and every assignment's `AssignmentValidation`, at its own.
///   Without it a contract could arrive where a stakeholder's host will not run its code,
///   and every later transaction on it there would be rejected as `unvetted_package`.
/// - **The source** (#280). The submitter's `UnassignmentRequest`, and every
///   unassignment recipient's `UnassignmentValidation.checkSourcePackagesVetted`, at the
///   unassignment's own sequence, before the voting split.
///
/// **The detail names no party or participant**, for the reason `check_reassignment`
/// gives: it reaches every recipient of the view.
pub fn check_vetting(contract: &InputContract, informees: &[Informee], domain: &DomainId,
    topology: &Topology, seq: u64) -> Result<(), ViewRejection>
{
    let module = contract.code_ref.module.as_str();
    let unvetted = informees.iter()
        .filter_map(|i| topology.hosts_of(&i.party, seq))
        .any(|hosts| hosts.keys().any(|h| !topology.vets(h, module, &contract.package, seq)));
    if unvetted {
        return Err(ViewRejection::new(ReasonCode::UnvettedPackage, format!(
            "a stakeholder's participant on domain {domain} has not vetted package {} as module {module}",
            contract.package.to_hex())));
    }
    Ok(())
}

/// The stakeholders `node` hosts on both domains, each side read at the
/// sequence that side names, given the delivering domain's `seq`. Empty when
/// `node` is not reassigning, or does not read both domains.
///
/// **Piece 6: a reassigning participant approves only for these**, and
/// abstains for any other confirming party it hosts, so a host on the source
/// alone never counts towards a signatory's threshold there (H11), even when
/// another stakeholder makes it reassigning.
pub fn reassigning_for(v: &ReassignmentView, seq: u64, maps: &BTreeMap<DomainId, Topology>, node: &str)
    -> BTreeSet<PartyId>
{
    let (source_seq, target_seq) = match &v.kind {
        ReassignmentKind::Unassign { target_topology_seq } => (seq, *target_topology_seq),
        ReassignmentKind::Assign { unassignment_seq, .. } => (*unassignment_seq, seq),
    };
    let (Some(src), Some(tgt)) = (maps.get(&v.source), maps.get(&v.target)) else { return BTreeSet::new() };
    let on = |map: &Topology, seq: u64, party: &PartyId| map.hosts_of(party, seq)
        .is_some_and(|h| h.contains_key(node));
    v.informees.iter().filter(|i| on(src, source_seq, &i.party) && on(tgt, target_seq, &i.party))
        .map(|i| i.party.clone()).collect()
}

/// The design's §6, over one delivered reassignment. `Ok` approves; an `Err`
/// whose code `is_abstain` abstains; any other `Err` rejects.
///
/// **The order is the design's**: every recipient's own checks first, so a
/// malformed request is rejected by everyone who sees it, then the voting rule,
/// then the reassigning participant's checks against its own unassignment. A
/// non-reassigning participant therefore rejects what it can judge and abstains
/// on the rest, which is Canton's split (the reading, §3).
///
/// **A rejection here names no party**, for the reason `check_tree` gives: the
/// detail reaches every recipient of the view.
pub fn check_reassignment(env: &ReassignmentEnvelope, root: Hash, j: &Judge<'_>,
    state: &ReassignmentState) -> Result<(), ViewRejection>
{
    let v = &env.view;
    let cid = &v.contract.contract_id;
    // A move needs two domains, and a counter starts at 1.
    if v.source == v.target {
        return Err(reject(format!("source and target are both {}", v.source)));
    }
    if v.counter == 0 {
        return Err(reject("a reassignment counter starts at 1"));
    }
    // The carried contract is authentic (the ledger time design, L4): its id derives
    // from its own salt, creation time and fields. An assignment's recipient that never
    // held it stores this copy, so nothing else vouches for it there.
    if v.contract.derived_id() != *cid {
        return Err(ViewRejection::new(ReasonCode::ContractId,
            "the carried contract's id does not derive from its salt, creation time and fields"));
    }
    // The delivering domain is the one this half is ordered on. This is the
    // replay guard R2 leaves in place.
    if v.ordered_on() != j.delivering {
        return Err(ViewRejection::new(ReasonCode::WrongDomain, format!(
            "this {} is ordered on domain {} and was delivered on {}",
            if v.is_unassign() { "unassignment" } else { "assignment" },
            v.ordered_on(), j.delivering)));
    }
    // The informees are exactly the stakeholders, R5.
    let (expected, threshold) = stakeholder_informees(&v.contract);
    let mut declared = v.informees.clone();
    declared.sort_by(|a, b| a.party.cmp(&b.party));
    if declared != expected || v.threshold != threshold {
        return Err(ViewRejection::new(ReasonCode::Informees,
            "the informees are not the contract's stakeholders with its signatories confirming"));
    }
    // The submitter is a stakeholder, placed on the sender. An empty map
    // places no one and checks nothing, as the submission router's does.
    if !v.informees.iter().any(|i| i.party == env.submitter) {
        return Err(reject("the submitter is not a stakeholder of the contract"));
    }
    if let Some(map) = j.maps.get(j.delivering)
        && !map.is_empty()
        && !map.may_submit(&env.submitter, j.sender, j.seq)
    {
        return Err(reject(format!("the submitter is not hosted by the sender on domain {}",
            j.delivering)));
    }
    // An assignment's id recomputes from its own fields.
    if let ReassignmentKind::Assign { unassignment_seq, reassignment_id: id } = &v.kind
        && reassignment_id(&v.source, &v.target, *unassignment_seq, cid, v.counter) != *id
    {
        return Err(reject("the reassignment id does not recompute from its fields"));
    }
    // Not locked by another request in flight on the delivering domain. A lock
    // the contract holds on another domain, such as its unassignment's on the
    // source while this node has not applied that verdict, is not a conflict
    // here (issue #419): the checks below judge it from the stored state, and
    // abstain while the contract is still active on the source at the counter
    // before.
    if let Some(other) = j.locks.holder(j.delivering, cid)
        && other != root
    {
        return Err(ViewRejection::new(ReasonCode::Conflict,
            format!("contract {} is locked by root {other}", cid.0)));
    }
    // A holder compares the carried copy with its own.
    if let Some(stored) = &state.stored
        && !same_contract(stored, &v.contract)
    {
        return Err(reject("the carried contract differs from this participant's copy"));
    }
    // An unassignment's holder checks the contract is active on the source at
    // counter − 1. A recipient that does not hold it concedes, as check 4 does.
    if v.is_unassign() && state.status != ContractStatus::Unknown {
        match &state.status {
            ContractStatus::Active => {}
            ContractStatus::Archived => return Err(reject("the contract is archived")),
            ContractStatus::ReassignedAway { target, .. } => return Err(reject(format!(
                "the contract is already being reassigned to {target}"))),
            ContractStatus::Unknown => unreachable!("excluded by the guard above"),
        }
        if state.domain.as_ref() != Some(&v.source) {
            return Err(ViewRejection::new(ReasonCode::WrongDomain,
                "the contract does not sit on this unassignment's source"));
        }
        if state.counter + 1 != v.counter {
            return Err(reject(format!("the counter is {} and the stored counter is {}",
                v.counter, state.counter)));
        }
    }

    // Issue #280: an unassignment's source still runs the contract's code for every
    // stakeholder's host, read at the unassignment's own sequence, by every recipient,
    // reassigning or not, before the voting split, as Canton's
    // `UnassignmentValidation.checkSourcePackagesVetted`. A rejection: the topology says no.
    if v.is_unassign()
        && let Some(src) = j.maps.get(&v.source)
    {
        check_vetting(&v.contract, &v.informees, &v.source, src, j.seq)?;
    }

    // The voting rule, R7. Each side's map is read at the sequence that side
    // names: T12's for an unassignment's target, the unassignment's own for an
    // assignment's source.
    let (source_seq, target_seq) = match &v.kind {
        ReassignmentKind::Unassign { target_topology_seq } => (j.seq, *target_topology_seq),
        ReassignmentKind::Assign { unassignment_seq, .. } => (*unassignment_seq, j.seq),
    };
    let (Some(src), Some(tgt)) = (j.maps.get(&v.source), j.maps.get(&v.target)) else {
        return Err(ViewRejection::new(ReasonCode::NotReassigning,
            "this participant does not read both of the reassignment's domains"));
    };
    if reassigning_for(v, j.seq, j.maps, j.node).is_empty() {
        return Err(ViewRejection::new(ReasonCode::NotReassigning,
            "this participant hosts no stakeholder on both domains"));
    }
    // Piece 6, H11: every stakeholder has a reassigning participant, and every
    // signatory enough confirming ones on each side. A target-side failure, so
    // an abstain, as Canton's is.
    if let Err(detail) = check_reassigning_participants(&v.informees, (src, source_seq), (tgt, target_seq)) {
        return Err(ViewRejection::new(ReasonCode::NotReassigning, detail));
    }
    // Issue #256: every stakeholder's host on the target has vetted the contract's
    // package, read at the target's side of the move. A reassigning participant's check,
    // as Canton's is for an unassignment; Canton runs it for every assignment's
    // recipient, where here any other abstains above. A rejection, not an abstain:
    // the topology says no, so waiting changes nothing.
    //
    // **A participant that has not read the target that far abstains**, rather than
    // reject on a topology older than the one the submitter read: a vetting ordered
    // just before the unassignment would otherwise draw a rejection here, and an
    // outvoted host discards a half it rejected (found by independent review). The
    // map at `target_seq` holds every fold before it, so reading `target_seq − 1` is
    // enough. An assignment is delivered on the target, so it is never ahead.
    if v.is_unassign() && j.target_seen.map_or(target_seq > 0, |s| s.saturating_add(1) < target_seq) {
        return Err(ViewRejection::new(ReasonCode::NotReassigning, format!(
            "this participant has not read domain {} up to the sequence the unassignment names", v.target)));
    }
    check_vetting(&v.contract, &v.informees, &v.target, tgt, target_seq)?;

    // An assignment at a reassigning participant needs its own unassignment.
    if let ReassignmentKind::Assign { reassignment_id: id, .. } = &v.kind {
        match &state.status {
            ContractStatus::ReassignedAway { target, counter }
                if *target == v.target && *counter == v.counter =>
            {
                if state.unassignment_id != Some(*id) {
                    return Err(reject("the reassignment id differs from the stored unassignment's"));
                }
            }
            ContractStatus::Active
                if state.domain.as_ref() == Some(&v.target) && state.counter == v.counter =>
            {
                return Err(reject("this reassignment is already assigned"));
            }
            // It may simply not have processed the unassignment yet, which is
            // Canton's own reason for abstaining here.
            ContractStatus::Unknown => return Err(ViewRejection::new(
                ReasonCode::UnassignmentUnknown, "this participant does not hold the contract")),
            ContractStatus::Active
                if state.counter + 1 == v.counter && state.domain.as_ref() == Some(&v.source) =>
            {
                return Err(ViewRejection::new(ReasonCode::UnassignmentUnknown,
                    "this participant has not applied the unassignment yet"));
            }
            _ => return Err(reject(format!(
                "the contract's stored state at counter {} does not match this assignment",
                state.counter))),
        }
    }
    Ok(())
}
