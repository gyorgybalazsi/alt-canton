//! ACS commitments, the pure half (the ACS commitments design, ACS-1).
//!
//! Two participants that host stakeholders of the same contract on a domain
//! exchange signed digests of their shared active contracts at every tick of a
//! record-time grid, and a difference is an alarm. This module holds what needs
//! no store and no network: the hash, the per-party and per-participant digests,
//! the grid, the periods and their matching, and the check a received
//! commitment passes before it is matched.
//!
//! **Derived from Canton's redesigned commitment pipeline**, Apache-2.0, at
//! `3694e3fb1cbb003008975ad4084381003e6e1af9`, read 2026-12-04, and
//! reimplemented, not ported:
//!
//! - [`LtHash`], from `community/common/src/main/scala/com/digitalasset/canton/crypto/LtHash16Blake3.scala`,
//!   `LtHash16Blake3`;
//! - [`party_deltas`], from `community/participant/src/main/scala/com/digitalasset/canton/participant/digest/DigestOps.scala`,
//!   `partyDeltasForSingleContractChange`, `singleDigestByteArray` and
//!   `orderedPartyPair`;
//! - [`Digests`], from the same file's `computeDeltas`, and the default
//!   accumulator, `participant/commitment/InMemoryDigestAccumulator.scala`:
//!   its `PartyHostingChange` case (lines 401-420), which skips an empty party
//!   digest, and `snapshotForUpdate` (line 868), which turns an empty digest
//!   into none, so an emptied digest is not sent; the local case of a hosting
//!   change is
//!   `participant/commitment/RunningDigestProcessor.scala`,
//!   `determineClassificationForLocalTopologyChange`;
//! - [`ContractEvent`], from `participant/event/AcsChangeListener.scala`, whose
//!   comment says an unassignment with counter `c` cancels an activation at
//!   `c - 1`;
//! - [`Digests::checkpoint`], from `participant/commitment/AcsCommitmentSender.scala`,
//!   `commitmentFromDigest`, and `makeInternalDigests`, which sends no
//!   commitment for a digest the accumulator reported as none;
//! - [`match_commitment`], from `participant/commitment/ReceivedAcsCommitmentMatcher.scala`,
//!   `matchPeriod`;
//! - [`check_received`], from `participant/commitment/ReceivedAcsCommitmentValidator.scala`,
//!   `validateEnvelope`;
//! - [`latest_clean`], from `participant/store/AcsCommitmentStore.scala`,
//!   `latestCleanPeriod` (lines 416-434), and [`commitment_bound`] and [`SafeToPrune`],
//!   from `participant/store/db/DbAcsCommitmentStore.scala`, `noOutstandingCommitments`
//!   (lines 416-475), and `admin/participant/v30/pruning_service.proto`,
//!   `SafeToPruneCommitmentState`, read 2026-12-09 (#254, the pruning gate).
//!
//! **Record times are microseconds since the Unix epoch**, as a
//! `SequencedMessage` stamps them (the ledger time design, L1).

use crate::hash::{Hash, ACS_DIGEST_DS, ACS_ELEMENT_DS};
use crate::signature::{commitment_hash, verify, Signature};
use altcanton_model::canon::{put_str, put_u64};
use altcanton_model::{ContractId, DomainId, PartyId};
use sha2::{Digest as _, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// The number of 16-bit lanes in an [`LtHash`], Canton's `VECTOR_LENGTH`.
pub const LANES: usize = 1024;

/// An [`LtHash`]'s bytes: every lane, little-endian, as Canton's
/// `ByteBuffer.order(LITTLE_ENDIAN)` lays them out.
pub const DIGEST_BYTES: usize = LANES * 2;

/// A lattice hash of a multiset of elements (H5): each element is expanded by
/// BLAKE3's XOF to [`LANES`] 16-bit lanes, and the lanes are added modulo 2^16.
/// So the digest of a set does not depend on the order its elements arrived
/// in, and removing an element cancels adding it.
///
/// The caller keeps the multiset a set, as Canton's does: adding one element
/// twice changes the digest.
#[derive(Clone, PartialEq, Eq)]
pub struct LtHash(Box<[u16; LANES]>);

impl LtHash {
    /// The digest of the empty set: every lane zero.
    pub fn empty() -> LtHash {
        LtHash(Box::new([0; LANES]))
    }

    /// The digest of one element, `element`'s bytes under H1's separator.
    pub fn of_element(element: &[u8]) -> LtHash {
        let mut h = blake3::Hasher::new();
        h.update(ACS_ELEMENT_DS);
        h.update(element);
        let mut bytes = [0u8; DIGEST_BYTES];
        h.finalize_xof().fill(&mut bytes);
        LtHash::of_le_bytes(&bytes)
    }

    /// Add every element of `other`, Canton's `union`.
    pub fn add(&mut self, other: &LtHash) {
        for (a, b) in self.0.iter_mut().zip(other.0.iter()) {
            *a = a.wrapping_add(*b);
        }
    }

    /// Remove every element of `other`, Canton's `removeAll`.
    pub fn sub(&mut self, other: &LtHash) {
        for (a, b) in self.0.iter_mut().zip(other.0.iter()) {
            *a = a.wrapping_sub(*b);
        }
    }

    /// Add `other` for an activation, remove it for a deactivation.
    pub fn apply(&mut self, other: &LtHash, activation: bool) {
        if activation { self.add(other) } else { self.sub(other) }
    }

    /// Whether every lane is zero, which is how Canton's `isEmpty` reads it.
    pub fn is_empty(&self) -> bool {
        self.0.iter().all(|l| *l == 0)
    }

    /// The [`DIGEST_BYTES`] bytes the store keeps.
    pub fn to_bytes(&self) -> Vec<u8> {
        self.0.iter().flat_map(|l| l.to_le_bytes()).collect()
    }

    /// The inverse of [`LtHash::to_bytes`]; `None` unless `bytes` is
    /// [`DIGEST_BYTES`] long.
    pub fn from_bytes(bytes: &[u8]) -> Option<LtHash> {
        if bytes.len() != DIGEST_BYTES {
            return None;
        }
        Some(LtHash::of_le_bytes(bytes))
    }

    /// Lanes from little-endian bytes; `bytes` is [`DIGEST_BYTES`] long.
    fn of_le_bytes(bytes: &[u8]) -> LtHash {
        let mut lanes = [0u16; LANES];
        for (lane, b) in lanes.iter_mut().zip(bytes.as_chunks::<2>().0) {
            *lane = u16::from_le_bytes(*b);
        }
        LtHash(Box::new(lanes))
    }

    /// What the wire carries and the periods keep: `sha256(acs-digest ‖
    /// bytes)` (H5), as Canton sends a hash of the digest rather than its 2 KiB.
    pub fn wire_digest(&self) -> Hash {
        let mut h = Sha256::new();
        h.update(ACS_DIGEST_DS);
        h.update(self.to_bytes());
        Hash(h.finalize().into())
    }
}

impl fmt::Debug for LtHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_empty() {
            return f.write_str("LtHash(empty)");
        }
        let w = self.wire_digest();
        write!(f, "LtHash(")?;
        for b in &w.0[..6] {
            write!(f, "{b:02x}")?;
        }
        write!(f, "…)")
    }
}

/// H1's element bytes, before the separator: `cid ‖ counter ‖ p1 ‖ p2`, with
/// `(p1, p2)` ordered.
fn element(contract: &ContractId, counter: u64, a: &PartyId, b: &PartyId) -> Vec<u8> {
    let (p1, p2) = if a <= b { (a, b) } else { (b, a) };
    let mut out = Vec::new();
    put_str(&mut out, &contract.0);
    put_u64(&mut out, counter);
    put_str(&mut out, &p1.0);
    put_str(&mut out, &p2.0);
    out
}

/// What happened to a contract on this domain (H2). Each event activates or
/// deactivates the contract at one reassignment counter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContractEvent {
    /// A create, at counter 0.
    Create,
    /// An archive, at the counter the contract is active at.
    Archive { counter: u64 },
    /// An unassignment carrying the contract's next counter `counter`. It
    /// deactivates the contract on the source domain at `counter - 1`.
    Unassign { counter: u64 },
    /// An assignment carrying `counter`, which activates the contract on the
    /// target domain at `counter`.
    Assign { counter: u64 },
}

impl ContractEvent {
    /// The counter the event activates or deactivates at, and whether it
    /// activates. An unassignment carrying 0 is impossible (a counter starts
    /// at 1 on a move), and is read as 0 rather than underflowing.
    pub fn counter_and_activation(self) -> (u64, bool) {
        match self {
            ContractEvent::Create => (0, true),
            ContractEvent::Archive { counter } => (counter, false),
            ContractEvent::Unassign { counter } => (counter.saturating_sub(1), false),
            ContractEvent::Assign { counter } => (counter, true),
        }
    }
}

/// One contract change on one domain, as the participant that applies it sees
/// it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContractChange {
    pub contract: ContractId,
    pub event: ContractEvent,
    /// Every stakeholder: signatories and observers.
    pub stakeholders: BTreeSet<PartyId>,
    /// The stakeholders this participant hosts when the change is applied
    /// (`L` in H1). Empty for a contract it only witnessed, which then adds
    /// nothing.
    pub local: BTreeSet<PartyId>,
}

/// H1: for each stakeholder `s`, the sum of the elements `(l, s)` over every
/// local stakeholder `l`. Each is added to, or removed from, `s`'s digest. A
/// change with no local stakeholder yields nothing.
pub fn party_deltas(change: &ContractChange) -> BTreeMap<PartyId, LtHash> {
    let mut out = BTreeMap::new();
    if change.local.is_empty() {
        return out;
    }
    let (counter, _) = change.event.counter_and_activation();
    for s in &change.stakeholders {
        let mut d = LtHash::empty();
        for l in &change.local {
            d.add(&LtHash::of_element(&element(&change.contract, counter, l, s)));
        }
        out.insert(s.clone(), d);
    }
    out
}

/// A digest and the record time it last changed at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tracked {
    pub digest: LtHash,
    pub changed_at: i64,
}

impl Tracked {
    fn new() -> Tracked {
        Tracked { digest: LtHash::empty(), changed_at: 0 }
    }
}

/// A commitment this participant owes a counter-participant at a checkpoint,
/// and the outstanding period it stores for the reply.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Owed {
    pub peer: String,
    /// The commitment's period, `(changed⁻, E]`: from just before the digest
    /// last changed.
    pub from_exclusive: i64,
    pub to_inclusive: i64,
    /// The outstanding period's start, `max(changed⁻, E_prev)`.
    pub outstanding_from: i64,
    pub digest: Hash,
}

/// One domain's digests (S1): a digest per stakeholder party, and per
/// counter-participant the sum of the digests of the parties it hosts (H3).
///
/// Every method takes the record time `at` of the message whose processing
/// makes the change, and `peers`, the counter-participants that host a party
/// at the sequence that message is applied at, this participant excluded.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Digests {
    pub parties: BTreeMap<PartyId, Tracked>,
    pub participants: BTreeMap<String, Tracked>,
}

impl Digests {
    pub fn new() -> Digests {
        Digests::default()
    }

    /// Fold one contract change (H1, H2, H3).
    pub fn apply_change<F>(&mut self, change: &ContractChange, peers: F, at: i64)
    where F: Fn(&PartyId) -> BTreeSet<String>
    {
        let (_, activation) = change.event.counter_and_activation();
        for (s, d) in party_deltas(change) {
            let t = self.parties.entry(s.clone()).or_insert_with(Tracked::new);
            t.digest.apply(&d, activation);
            t.changed_at = at;
            for q in peers(&s) {
                let t = self.participants.entry(q).or_insert_with(Tracked::new);
                t.digest.apply(&d, activation);
                t.changed_at = at;
            }
        }
        self.drop_empty();
    }

    /// H4, the remote case: counter-participant `peer` gains (`gained`) or
    /// loses party `party`, so `party`'s digest moves into or out of `peer`'s.
    pub fn peer_hosting_change(&mut self, peer: &str, party: &PartyId, gained: bool, at: i64) {
        let Some(p) = self.parties.get(party) else { return };
        if p.digest.is_empty() {
            return;
        }
        let d = p.digest.clone();
        let t = self.participants.entry(peer.to_string()).or_insert_with(Tracked::new);
        t.digest.apply(&d, gained);
        t.changed_at = at;
        self.drop_empty();
    }

    /// H4, the local case: this participant gains (`gained`) or loses party
    /// `party`. `contracts` are `party`'s active contracts on the domain, each
    /// with its stakeholders and the event that last activated it. Each is
    /// re-emitted with `party` as the only local stakeholder: an activation for
    /// a gain, a deactivation for a loss.
    pub fn local_hosting_change<F>(&mut self, party: &PartyId, gained: bool,
        contracts: &[ActiveContract], peers: F, at: i64)
    where F: Fn(&PartyId) -> BTreeSet<String>
    {
        for c in contracts {
            let event = if gained { ContractEvent::Assign { counter: c.counter } }
                        else { ContractEvent::Archive { counter: c.counter } };
            let change = ContractChange {
                contract: c.contract.clone(),
                event,
                stakeholders: c.stakeholders.clone(),
                local: BTreeSet::from([party.clone()]),
            };
            self.apply_change(&change, &peers, at);
        }
    }

    /// H4, both cases, for every hosting change one topology delivery folds.
    /// `me` is this participant, and `peers_after` reads the hosting after the
    /// whole delivery. **Every remote case runs before any local case**, so
    /// every participant digest already follows the new hosting when a local
    /// case moves party digests through `peers_after`; interleaved per party,
    /// a later party's remote case would add a contract the local case had
    /// already added through `peers_after` a second time.
    pub fn hosting_changes<F>(&mut self, me: &str, moves: &[HostingMove], peers_after: F, at: i64)
    where F: Fn(&PartyId) -> BTreeSet<String>
    {
        for m in moves {
            for q in m.before.difference(&m.after).filter(|q| *q != me) {
                self.peer_hosting_change(q, &m.party, false, at);
            }
            for q in m.after.difference(&m.before).filter(|q| *q != me) {
                self.peer_hosting_change(q, &m.party, true, at);
            }
        }
        for m in moves {
            let (was, is) = (m.before.contains(me), m.after.contains(me));
            if was != is {
                self.local_hosting_change(&m.party, is, &m.contracts, &peers_after, at);
            }
        }
    }

    /// [`Digests::hosting_changes`] for a delivery that changes one party's hosts.
    #[allow(clippy::too_many_arguments)]
    pub fn hosting_change<F>(&mut self, me: &str, party: &PartyId,
        before: &BTreeSet<String>, after: &BTreeSet<String>,
        contracts: &[ActiveContract], peers_after: F, at: i64)
    where F: Fn(&PartyId) -> BTreeSet<String>
    {
        let m = HostingMove { party: party.clone(), before: before.clone(), after: after.clone(),
            contracts: contracts.to_vec() };
        self.hosting_changes(me, std::slice::from_ref(&m), peers_after, at);
    }

    /// The digests rebuilt from scratch from the active contracts, for S2's
    /// consistency check: what processing should have produced, apart from
    /// the change times.
    pub fn rebuild<F, G>(contracts: &[ActiveContract], local: G, peers: F) -> Digests
    where F: Fn(&PartyId) -> BTreeSet<String>, G: Fn(&PartyId) -> bool
    {
        let mut d = Digests::new();
        for c in contracts {
            let change = ContractChange {
                contract: c.contract.clone(),
                event: ContractEvent::Assign { counter: c.counter },
                stakeholders: c.stakeholders.clone(),
                local: c.stakeholders.iter().filter(|p| local(p)).cloned().collect(),
            };
            d.apply_change(&change, &peers, 0);
        }
        d
    }

    /// Whether `self` and `other` hold the same digests, ignoring when each
    /// last changed.
    pub fn same_digests(&self, other: &Digests) -> bool {
        fn strip<K: Clone + Ord>(m: &BTreeMap<K, Tracked>) -> BTreeMap<K, &LtHash> {
            m.iter().map(|(k, t)| (k.clone(), &t.digest)).collect()
        }
        strip(&self.parties) == strip(&other.parties)
            && strip(&self.participants) == strip(&other.participants)
    }

    /// The commitments owed at checkpoint `e`, the previous checkpoint being
    /// `e_prev` (A2): one per counter-participant whose digest is not empty.
    /// Canton's default accumulator reports an empty digest as none, and
    /// `makeInternalDigests` sends nothing for it.
    ///
    /// **Named accept, as in Canton's default path:** a fork that empties one
    /// side's digest (Q missed an archive P applied) makes P send nothing, so
    /// Q's commitment reaches P as unexpected and Q's periods stay outstanding,
    /// with no mismatch alarm on either side.
    pub fn checkpoint(&self, e_prev: Option<i64>, e: i64) -> Vec<Owed> {
        self.participants.iter()
            .filter(|(_, t)| !t.digest.is_empty())
            .map(|(peer, t)| {
                let from = (t.changed_at - 1).min(e - 1);
                Owed {
                    peer: peer.clone(),
                    from_exclusive: from,
                    to_inclusive: e,
                    outstanding_from: e_prev.map_or(from, |p| from.max(p)),
                    digest: t.digest.wire_digest(),
                }
            })
            .collect()
    }

    /// An entry whose digest returned to empty is no different from a missing
    /// one, so it is dropped, which keeps two equal states equal.
    fn drop_empty(&mut self) {
        self.parties.retain(|_, t| !t.digest.is_empty());
        self.participants.retain(|_, t| !t.digest.is_empty());
    }
}

/// A contract active on the domain, as the store reads it for H4's local case
/// and S2's check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveContract {
    pub contract: ContractId,
    /// The reassignment counter it is active at.
    pub counter: u64,
    pub stakeholders: BTreeSet<PartyId>,
}

/// A1 and A2: the checkpoint to close before applying a message stamped
/// `next`, if any. `interval_secs` is the interval in force at the grid point,
/// which the caller reads from the topology at the last applied sequence. It is the largest grid point strictly below `next`, so a
/// message stamped exactly on a grid point belongs to that point's
/// checkpoint, and it is closed only when it lies past the previous one,
/// `prev`. The grid is spaced `interval_secs` from the Unix epoch.
pub fn checkpoint_before(prev: Option<i64>, next: i64, interval_secs: u64) -> Option<i64> {
    let iv = i64::try_from(interval_secs).ok()?.checked_mul(1_000_000)?;
    if iv <= 0 {
        return None;
    }
    let e = next.saturating_sub(1).div_euclid(iv) * iv;
    match prev {
        Some(p) if e <= p => None,
        _ => Some(e),
    }
}

/// Where a period stands (item 10).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PeriodState {
    Outstanding,
    Matched,
    Mismatched,
}

/// A period `(from_exclusive, to_inclusive]` of one counter-participant, with
/// this participant's own wire digest for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Period {
    pub from_exclusive: i64,
    pub to_inclusive: i64,
    pub digest: Hash,
    pub state: PeriodState,
}

impl Period {
    fn overlaps(&self, from: i64, to: i64) -> bool {
        self.from_exclusive < to && from < self.to_inclusive
    }

    /// The parts of `self` outside `(from, to]`, and the part inside.
    fn split(&self, from: i64, to: i64) -> (Vec<Period>, Period) {
        let mut outside = Vec::new();
        if self.from_exclusive < from {
            outside.push(Period { to_inclusive: from, ..self.clone() });
        }
        if to < self.to_inclusive {
            outside.push(Period { from_exclusive: to, ..self.clone() });
        }
        let inside = Period { from_exclusive: self.from_exclusive.max(from),
            to_inclusive: self.to_inclusive.min(to), ..self.clone() };
        (outside, inside)
    }
}

/// What matching one received commitment against a peer's periods produced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatchOutcome {
    /// The peer's periods afterwards, sorted by start.
    pub periods: Vec<Period>,
    /// The parts that became matched.
    pub matched: Vec<Period>,
    /// The outstanding parts that became mismatched, each with this
    /// participant's digest, for the alarm.
    pub mismatched: Vec<Period>,
    /// Whether the commitment overlapped no outstanding or mismatched period. A
    /// commitment resent after a restart overlaps only matched periods, so it
    /// reads as unexpected too, which is noise rather than an error.
    /// Canton leaves this case open (`ReceivedAcsCommitmentMatcher.scala:253`),
    /// so it is only reported.
    pub unexpected: bool,
}

/// Item 10: match a commitment for `(from, to]` with wire digest `digest`
/// against the periods stored for its sender. An outstanding period it
/// overlaps splits: the part inside becomes matched if the digests are equal,
/// and mismatched otherwise. A mismatched period whose digest equals
/// `digest` has its inside part turned matched, as a later, correct commitment
/// does in Canton. A matched period is never changed.
pub fn match_commitment(periods: &[Period], from: i64, to: i64, digest: &Hash) -> MatchOutcome {
    let mut out = Vec::new();
    let mut matched = Vec::new();
    let mut mismatched = Vec::new();
    let mut touched = false;
    for p in periods {
        let relevant = match p.state {
            PeriodState::Outstanding => true,
            PeriodState::Mismatched => true,
            PeriodState::Matched => false,
        };
        if !relevant || !p.overlaps(from, to) {
            out.push(p.clone());
            continue;
        }
        touched = true;
        if p.state == PeriodState::Mismatched && p.digest != *digest {
            out.push(p.clone());
            continue;
        }
        let (outside, inside) = p.split(from, to);
        out.extend(outside);
        if inside.digest == *digest {
            let m = Period { state: PeriodState::Matched, ..inside };
            matched.push(m.clone());
            out.push(m);
        } else {
            let m = Period { state: PeriodState::Mismatched, ..inside };
            mismatched.push(m.clone());
            out.push(m);
        }
    }
    out.sort_by_key(|p| (p.from_exclusive, p.to_inclusive));
    MatchOutcome { periods: out, matched, mismatched, unexpected: !touched }
}

/// One party's hosting change within a topology delivery, for
/// [`Digests::hosting_changes`]: its hosts before and after, and, when this
/// participant gains or loses it, its active contracts on the domain.
#[derive(Clone, Debug)]
pub struct HostingMove {
    pub party: PartyId,
    pub before: BTreeSet<String>,
    pub after: BTreeSet<String>,
    pub contracts: Vec<ActiveContract>,
}

/// Drop the matched periods nothing can change any more, so a peer's periods
/// stay bounded on a long-running node: every matched period that ends at or
/// before the start of the earliest one still outstanding or mismatched. With
/// none of those, the latest matched period stays, as the last word on the peer.
/// Matching never reads a matched period, so dropping one changes no outcome;
/// a commitment that overlapped only dropped periods reads as unexpected, as
/// one overlapping only matched periods already does.
pub fn compact_periods(periods: &mut Vec<Period>) {
    let open = periods.iter().filter(|p| p.state != PeriodState::Matched)
        .map(|p| p.from_exclusive).min();
    match open {
        Some(start) => periods.retain(|p| p.state != PeriodState::Matched || p.to_inclusive > start),
        None => {
            let last = periods.iter().map(|p| p.to_inclusive).max();
            periods.retain(|p| Some(p.to_inclusive) == last);
        }
    }
}

/// Which period states a prune treats as clean: Canton's `SafeToPruneCommitmentState`
/// (#254, the pruning design's Q5). `Match` is the default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SafeToPrune {
    /// Only matched periods are clean.
    #[default]
    Match,
    /// Matched and mismatched periods are clean; an outstanding one is not.
    MatchMismatch,
    /// Every period is clean, whatever its state.
    All,
}

impl SafeToPrune {
    /// Whether a period in `state` is clean under this setting.
    pub fn accepts(self, state: PeriodState) -> bool {
        match self {
            SafeToPrune::Match => state == PeriodState::Matched,
            SafeToPrune::MatchMismatch => state != PeriodState::Outstanding,
            SafeToPrune::All => true,
        }
    }
}

/// Canton's `latestCleanPeriod`: the latest time at or before `before_or_at` that no
/// unclean period covers, a period `(from_exclusive, to_inclusive]` covering every time
/// inside it. The walk takes the periods latest end first, stops at the first that ends
/// before the clean point found so far, and otherwise lowers that point to the period's
/// start. Like Canton's (its `TODO(#30039)`), it does not treat a period as cleared by a
/// later one.
pub fn latest_clean(before_or_at: i64, unclean: impl IntoIterator<Item = (i64, i64)>) -> i64 {
    let mut periods: Vec<(i64, i64)> = unclean.into_iter().collect();
    periods.sort_by_key(|p| std::cmp::Reverse(p.1));
    let mut clean = before_or_at;
    for (from_exclusive, to_inclusive) in periods {
        if to_inclusive < clean {
            break;
        }
        if from_exclusive < clean {
            clean = from_exclusive;
        }
    }
    clean
}

/// The pruning design's commitment bound (section 4.2, item 1), as Canton's
/// `noOutstandingCommitments` computes it: the latest time at or before `e_prev`, the
/// domain's last checkpoint closed, below which every period of every peer that is not on
/// `no_wait` is clean under `accepted`. Only periods that start before `e_prev` count, as
/// Canton's query selects them; the walk would skip the others anyway, since such a period
/// cannot lower a clean point at or below its start, so the filter only saves work. A peer
/// with no period shares no contract with this participant, and never blocks.
pub fn commitment_bound(e_prev: i64, periods: &BTreeMap<String, Vec<Period>>, no_wait: &BTreeSet<String>,
    accepted: SafeToPrune) -> i64
{
    latest_clean(e_prev, periods.iter()
        .filter(|(peer, _)| !no_wait.contains(*peer))
        .flat_map(|(_, ps)| ps.iter())
        .filter(|p| !accepted.accepts(p.state) && p.from_exclusive < e_prev)
        .map(|p| (p.from_exclusive, p.to_inclusive)))
}

/// A signed commitment, as one participant sends it to one
/// counter-participant (section 4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AcsCommitment {
    pub domain: DomainId,
    pub sender: String,
    pub counter_participant: String,
    pub from_exclusive: i64,
    pub to_inclusive: i64,
    /// The sender's wire digest of its participant digest for the receiver.
    pub digest: Hash,
    /// The sender's member key over [`commitment_hash`].
    pub signature: Signature,
}

/// Why a received commitment is refused before matching (item 9).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CommitmentRefusal {
    #[error("the commitment is for domain {0}, not this one")]
    WrongDomain(String),
    #[error("the commitment names {0}, not this participant")]
    NotForMe(String),
    #[error("the commitment's period ({0}, {1}] is empty")]
    EmptyPeriod(i64, i64),
    #[error("the commitment's period ends at {0}, after it was received at {1}")]
    PeriodInFuture(i64, i64),
    #[error("the sender {0} has no member key at the period's end")]
    UnknownSender(String),
    #[error("the commitment's signature does not verify against {0}'s key")]
    BadSignature(String),
}

/// Item 9: a commitment is matched only if it is for this domain, names this
/// participant, has a non-empty period that ends at or before the record time
/// it was received at, and is signed by `sender_key`, the sender's member key
/// at the sequence of the period's end.
pub fn check_received(c: &AcsCommitment, domain: &DomainId, me: &str, received_at: i64,
    sender_key: Option<&altcanton_model::PublicKey>) -> Result<(), CommitmentRefusal>
{
    if c.domain != *domain {
        return Err(CommitmentRefusal::WrongDomain(c.domain.as_str().to_string()));
    }
    if c.counter_participant != me {
        return Err(CommitmentRefusal::NotForMe(c.counter_participant.clone()));
    }
    if c.from_exclusive >= c.to_inclusive {
        return Err(CommitmentRefusal::EmptyPeriod(c.from_exclusive, c.to_inclusive));
    }
    if c.to_inclusive > received_at {
        return Err(CommitmentRefusal::PeriodInFuture(c.to_inclusive, received_at));
    }
    let key = sender_key.ok_or_else(|| CommitmentRefusal::UnknownSender(c.sender.clone()))?;
    if !verify(key, &commitment_hash(c), &c.signature) {
        return Err(CommitmentRefusal::BadSignature(c.sender.clone()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::signature::sign_commitment;
    use crate::signature::SigningKey;
    use proptest::prelude::*;

    fn p(s: &str) -> PartyId { PartyId(s.to_string()) }
    fn ps(v: &[&str]) -> BTreeSet<PartyId> { v.iter().map(|s| p(s)).collect() }
    fn cid(s: &str) -> ContractId { ContractId(s.to_string()) }

    fn change(c: &str, event: ContractEvent, stake: &[&str], local: &[&str]) -> ContractChange {
        ContractChange { contract: cid(c), event, stakeholders: ps(stake), local: ps(local) }
    }

    /// A participant's view of the hosting: party → hosts, and the
    /// participant's own name, which is never a peer.
    struct Net { hosts: BTreeMap<PartyId, BTreeSet<String>> }
    impl Net {
        fn new(v: &[(&str, &[&str])]) -> Net {
            Net { hosts: v.iter().map(|(party, hs)|
                (p(party), hs.iter().map(|h| h.to_string()).collect())).collect() }
        }
        fn local(&self, me: &str) -> impl Fn(&PartyId) -> bool + '_ {
            let me = me.to_string();
            move |party| self.hosts.get(party).is_some_and(|h| h.contains(&me))
        }
        fn peers(&self, me: &str) -> impl Fn(&PartyId) -> BTreeSet<String> + '_ {
            let me = me.to_string();
            move |party| self.hosts.get(party).map(|h| h.iter().filter(|q| **q != me)
                .cloned().collect()).unwrap_or_default()
        }
        fn local_of(&self, me: &str, stake: &BTreeSet<PartyId>) -> BTreeSet<PartyId> {
            stake.iter().filter(|s| self.local(me)(s)).cloned().collect()
        }
        /// Apply a change as participant `me` sees it, unless `me` hosts none
        /// of its stakeholders (it would not receive it).
        fn apply(&self, d: &mut Digests, me: &str, c: &str, event: ContractEvent,
            stake: &[&str], at: i64)
        {
            let stake = ps(stake);
            let local = self.local_of(me, &stake);
            let ch = ContractChange { contract: cid(c), event, stakeholders: stake, local };
            d.apply_change(&ch, self.peers(me), at);
        }
    }

    fn digest_for(d: &Digests, peer: &str) -> Option<Hash> {
        d.participants.get(peer).map(|t| t.digest.wire_digest())
    }

    // ---- LtHash ----

    #[test]
    fn an_element_expands_to_2048_bytes_and_removing_it_cancels_adding_it() {
        let e = LtHash::of_element(b"x");
        assert_eq!(e.to_bytes().len(), DIGEST_BYTES);
        assert!(!e.is_empty());
        let mut d = LtHash::empty();
        d.add(&e);
        d.sub(&e);
        assert!(d.is_empty());
        assert_eq!(LtHash::from_bytes(&e.to_bytes()), Some(e.clone()));
        assert_eq!(LtHash::from_bytes(&[0; 7]), None);
    }

    /// The XOF reads the element under H1's separator, so an element's lanes
    /// are not plain BLAKE3 of its bytes.
    #[test]
    fn an_element_is_hashed_under_its_separator() {
        let mut plain = [0u8; DIGEST_BYTES];
        blake3::Hasher::new().update(b"x").finalize_xof().fill(&mut plain);
        assert_ne!(LtHash::of_element(b"x").to_bytes(), plain.to_vec());
        let mut sep = [0u8; DIGEST_BYTES];
        blake3::Hasher::new().update(ACS_ELEMENT_DS).update(b"x").finalize_xof().fill(&mut sep);
        assert_eq!(LtHash::of_element(b"x").to_bytes(), sep.to_vec());
    }

    proptest! {
        /// Order independence: any order of adding the same elements gives
        /// one digest, and removing them in any order empties it.
        #[test]
        fn the_digest_ignores_order(mut xs in prop::collection::vec(any::<u32>(), 0..12), seed in any::<u64>()) {
            xs.sort(); xs.dedup();
            let mut a = LtHash::empty();
            for x in &xs { a.add(&LtHash::of_element(&x.to_be_bytes())); }
            let mut shuffled = xs.clone();
            let n = shuffled.len();
            if n > 1 { for i in 0..n { shuffled.swap(i, (seed as usize).wrapping_add(i * 7) % n); } }
            let mut b = LtHash::empty();
            for x in &shuffled { b.add(&LtHash::of_element(&x.to_be_bytes())); }
            prop_assert_eq!(&a, &b);
            for x in &xs { b.sub(&LtHash::of_element(&x.to_be_bytes())); }
            prop_assert!(b.is_empty());
        }
    }

    // ---- elements and party digests ----

    /// Item 2's symmetry: P hosts `a`, Q hosts `b`, the contract is `{a, b}`.
    /// P's digest for Q and Q's digest for P hold the same element.
    #[test]
    fn two_participants_sharing_a_contract_agree() {
        let net = Net::new(&[("a", &["P"]), ("b", &["Q"])]);
        let (mut dp, mut dq) = (Digests::new(), Digests::new());
        net.apply(&mut dp, "P", "c1", ContractEvent::Create, &["a", "b"], 10);
        net.apply(&mut dq, "Q", "c1", ContractEvent::Create, &["a", "b"], 10);
        assert!(digest_for(&dp, "Q").is_some());
        assert_eq!(digest_for(&dp, "Q"), digest_for(&dq, "P"));
        assert_eq!(digest_for(&dp, "P"), None, "a participant's own id is never a key");
    }

    /// A participant hosting two of three stakeholders still agrees with the
    /// one hosting the third (section 7's symmetry test, at unit level).
    #[test]
    fn hosting_two_stakeholders_of_three_still_agrees() {
        let net = Net::new(&[("a", &["P"]), ("b", &["P"]), ("c", &["Q"])]);
        let (mut dp, mut dq) = (Digests::new(), Digests::new());
        net.apply(&mut dp, "P", "c1", ContractEvent::Create, &["a", "b", "c"], 10);
        net.apply(&mut dq, "Q", "c1", ContractEvent::Create, &["a", "b", "c"], 10);
        assert_eq!(digest_for(&dp, "Q"), digest_for(&dq, "P"));
    }

    /// Sabotage row "drop the party pair": two sides that disagree on a
    /// stakeholder must disagree. Q hosts `b` and `c`; P sees the contract as
    /// `{a, b}` and Q as `{a, c}`. Each counts one element, so without the
    /// pair in it both would hash `cid ‖ counter` once and agree.
    ///
    /// A stakeholder that neither side hosts cannot tell them apart: P's
    /// digest for Q holds only pairs of P's and Q's parties, as Canton's does.
    #[test]
    fn sides_that_disagree_on_a_stakeholder_disagree() {
        let net = Net::new(&[("a", &["P"]), ("b", &["Q"]), ("c", &["Q"])]);
        let (mut dp, mut dq) = (Digests::new(), Digests::new());
        net.apply(&mut dp, "P", "c1", ContractEvent::Create, &["a", "b"], 10);
        net.apply(&mut dq, "Q", "c1", ContractEvent::Create, &["a", "c"], 10);
        assert_ne!(digest_for(&dp, "Q"), digest_for(&dq, "P"));
    }

    /// Archive cancels create, and a contract only witnessed adds nothing.
    #[test]
    fn an_archive_cancels_its_create_and_a_witnessed_contract_adds_nothing() {
        let net = Net::new(&[("a", &["P"]), ("b", &["Q"])]);
        let mut d = Digests::new();
        net.apply(&mut d, "P", "c1", ContractEvent::Create, &["a", "b"], 10);
        net.apply(&mut d, "P", "c1", ContractEvent::Archive { counter: 0 }, &["a", "b"], 20);
        assert_eq!(d, Digests::new());
        d.apply_change(&change("c2", ContractEvent::Create, &["x", "y"], &[]), net.peers("P"), 30);
        assert_eq!(d, Digests::new());
    }

    /// Sabotage row "deactivate an unassignment at `c`": a create followed by
    /// an unassignment carrying counter 1 leaves the source domain's digests
    /// empty. Dropping the counter from the element leaves this green, since
    /// both events then hash one element; the next test catches that.
    #[test]
    fn a_create_then_an_unassignment_empties_the_source_domain() {
        let net = Net::new(&[("a", &["P"]), ("b", &["Q"])]);
        let mut d = Digests::new();
        net.apply(&mut d, "P", "c1", ContractEvent::Create, &["a", "b"], 10);
        net.apply(&mut d, "P", "c1", ContractEvent::Unassign { counter: 1 }, &["a", "b"], 20);
        assert_eq!(d, Digests::new());
    }

    /// Sabotage row "drop the counter from H1". The counter is in the element:
    /// the contract assigned at 1 hashes
    /// differently from the one created at 0, so a target domain that missed
    /// the assignment cannot match by holding the create.
    #[test]
    fn an_assigned_contract_differs_from_a_created_one() {
        let net = Net::new(&[("a", &["P"]), ("b", &["Q"])]);
        let (mut created, mut assigned) = (Digests::new(), Digests::new());
        net.apply(&mut created, "P", "c1", ContractEvent::Create, &["a", "b"], 10);
        net.apply(&mut assigned, "P", "c1", ContractEvent::Assign { counter: 1 }, &["a", "b"], 10);
        assert_ne!(digest_for(&created, "Q"), digest_for(&assigned, "Q"));
        net.apply(&mut assigned, "P", "c1", ContractEvent::Unassign { counter: 2 }, &["a", "b"], 20);
        assert_eq!(assigned, Digests::new());
    }

    /// H4's remote case: a peer that loses a party loses that party's digest.
    #[test]
    fn a_peer_losing_a_party_loses_its_digest() {
        let net = Net::new(&[("a", &["P"]), ("b", &["Q"])]);
        let mut d = Digests::new();
        net.apply(&mut d, "P", "c1", ContractEvent::Create, &["a", "b"], 10);
        d.peer_hosting_change("Q", &p("b"), false, 20);
        assert_eq!(digest_for(&d, "Q"), None);
        d.peer_hosting_change("Q", &p("b"), true, 30);
        assert!(digest_for(&d, "Q").is_some());
        assert_eq!(d.participants["Q"].changed_at, 30);
    }

    /// H4's local case, section 7's removed-host scenario: P hosts `a` and
    /// `c`, Q hosts `b`, contracts `{a,b}` and `{c,b}` exist, and `a` is
    /// removed from P. P and Q still agree once both have folded the change.
    #[test]
    fn a_removed_local_party_leaves_both_sides_agreeing() {
        let before = Net::new(&[("a", &["P"]), ("b", &["Q"]), ("c", &["P"])]);
        let (mut dp, mut dq) = (Digests::new(), Digests::new());
        for (me, d) in [("P", &mut dp), ("Q", &mut dq)] {
            before.apply(d, me, "k1", ContractEvent::Create, &["a", "b"], 10);
            before.apply(d, me, "k2", ContractEvent::Create, &["c", "b"], 10);
        }
        assert_eq!(digest_for(&dp, "Q"), digest_for(&dq, "P"));
        let after = Net::new(&[("a", &[]), ("b", &["Q"]), ("c", &["P"])]);
        let k1 = ActiveContract { contract: cid("k1"), counter: 0, stakeholders: ps(&["a", "b"]) };
        dp.local_hosting_change(&p("a"), false, std::slice::from_ref(&k1), after.peers("P"), 20);
        dq.peer_hosting_change("P", &p("a"), false, 20);
        assert_eq!(digest_for(&dp, "Q"), digest_for(&dq, "P"));
        // Both now equal what a fresh build from the active contracts gives.
        let all = [k1, ActiveContract { contract: cid("k2"), counter: 0, stakeholders: ps(&["c", "b"]) }];
        assert!(dp.same_digests(&Digests::rebuild(&all, after.local("P"), after.peers("P"))));
        assert!(dq.same_digests(&Digests::rebuild(&all, after.local("Q"), after.peers("Q"))));
    }

    /// Without the local case, P keeps `a`'s elements and disagrees. This is
    /// the unit-level form of the sabotage row "remove H4's local case".
    #[test]
    fn without_the_local_case_the_sides_disagree() {
        let before = Net::new(&[("a", &["P"]), ("b", &["Q"]), ("c", &["P"])]);
        let (mut dp, mut dq) = (Digests::new(), Digests::new());
        for (me, d) in [("P", &mut dp), ("Q", &mut dq)] {
            before.apply(d, me, "k1", ContractEvent::Create, &["a", "b"], 10);
            before.apply(d, me, "k2", ContractEvent::Create, &["c", "b"], 10);
        }
        dq.peer_hosting_change("P", &p("a"), false, 20);
        assert_ne!(digest_for(&dp, "Q"), digest_for(&dq, "P"));
    }

    /// H4's local case for a gain: the party's contracts enter with it as the
    /// local side, and the result equals a fresh build.
    #[test]
    fn a_gained_local_party_brings_its_contracts() {
        let after = Net::new(&[("a", &["P"]), ("b", &["Q"])]);
        let k = ActiveContract { contract: cid("k"), counter: 3, stakeholders: ps(&["a", "b"]) };
        let mut dp = Digests::new();
        dp.local_hosting_change(&p("a"), true, std::slice::from_ref(&k), after.peers("P"), 5);
        assert!(dp.same_digests(&Digests::rebuild(&[k], after.local("P"), after.peers("P"))));
    }

    /// Sabotage row "run the local case before the remote one": `x` moves
    /// from P to Q. P must move `x`'s digest out of its digest for Q only
    /// after Q holds it, or P's digest for Q ends one `(x, x)` short.
    #[test]
    fn a_party_moving_between_participants_keeps_them_agreeing() {
        let before = Net::new(&[("x", &["P"]), ("b", &["Q"])]);
        let after = Net::new(&[("x", &["Q"]), ("b", &["Q"])]);
        let (mut dp, mut dq) = (Digests::new(), Digests::new());
        for (me, d) in [("P", &mut dp), ("Q", &mut dq)] {
            before.apply(d, me, "k1", ContractEvent::Create, &["x", "b"], 10);
            before.apply(d, me, "k2", ContractEvent::Create, &["x"], 10);
        }
        let all = [ActiveContract { contract: cid("k1"), counter: 0, stakeholders: ps(&["x", "b"]) },
            ActiveContract { contract: cid("k2"), counter: 0, stakeholders: ps(&["x"]) }];
        let (b, a) = (&before.hosts[&p("x")], &after.hosts[&p("x")]);
        dp.hosting_change("P", &p("x"), b, a, &all, after.peers("P"), 20);
        dq.hosting_change("Q", &p("x"), b, a, &all, after.peers("Q"), 20);
        assert_eq!(digest_for(&dp, "Q"), digest_for(&dq, "P"));
        assert!(dp.same_digests(&Digests::rebuild(&all, after.local("P"), after.peers("P"))));
        assert!(dq.same_digests(&Digests::rebuild(&all, after.local("Q"), after.peers("Q"))));
    }

    proptest! {
        /// Section 5's proptest: random contracts over four parties hosted on
        /// three participants, some archived; every pair of participants
        /// agrees, and each equals its fresh build.
        #[test]
        fn every_pair_agrees_whatever_each_hosts(
            hosting in prop::collection::vec(0usize..3, 4),
            contracts in prop::collection::vec((prop::collection::btree_set(0usize..4, 1..4), any::<bool>()), 0..8),
        ) {
            let names = ["a", "b", "c", "d"];
            let parts = ["P", "Q", "R"];
            let hosts: Vec<(&str, Vec<&str>)> = names.iter().zip(&hosting)
                .map(|(n, h)| (*n, vec![parts[*h]])).collect();
            let net = Net { hosts: hosts.iter().map(|(n, h)| (p(n), h.iter().map(|s| s.to_string()).collect())).collect() };
            let mut ds: BTreeMap<&str, Digests> = parts.iter().map(|q| (*q, Digests::new())).collect();
            let mut alive = Vec::new();
            for (i, (stake, archived)) in contracts.iter().enumerate() {
                let c = format!("c{i}");
                let stake: Vec<&str> = stake.iter().map(|j| names[*j]).collect();
                for q in parts {
                    let d = ds.get_mut(q).unwrap();
                    net.apply(d, q, &c, ContractEvent::Create, &stake, i as i64);
                    if *archived {
                        net.apply(d, q, &c, ContractEvent::Archive { counter: 0 }, &stake, i as i64 + 100);
                    }
                }
                if !archived {
                    alive.push(ActiveContract { contract: cid(&c), counter: 0, stakeholders: ps(&stake) });
                }
            }
            for x in parts {
                for y in parts {
                    if x != y {
                        prop_assert_eq!(digest_for(&ds[x], y), digest_for(&ds[y], x));
                    }
                }
                prop_assert!(ds[x].same_digests(&Digests::rebuild(&alive, net.local(x), net.peers(x))));
            }
        }
    }

    proptest! {
        /// H4 over multi-host parties: after random contracts, one party's
        /// whole host set is replaced by another (a removal, an addition, or a
        /// move such as `{P}` to `{Q}`, where one participant runs the remote
        /// case and the local case in one call). Folded on every participant,
        /// it leaves every pair agreeing and every participant equal to its
        /// fresh build under the new hosting.
        /// Several parties' hosts change in one delivery: every pair still
        /// agrees and every participant equals its rebuild. Run per party,
        /// remote and local interleaved, this fails.
        #[test]
        fn hosting_changes_in_one_delivery_keep_every_pair_agreeing(
            hosting in prop::collection::vec(prop::collection::btree_set(0usize..3, 1..3), 4),
            contracts in prop::collection::vec(prop::collection::btree_set(0usize..4, 1..4), 0..6),
            new_hosting in prop::collection::vec(prop::collection::btree_set(0usize..3, 0..3), 4),
        ) {
            let names = ["a", "b", "c", "d"];
            let parts = ["P", "Q", "R"];
            let mk = |h: &Vec<BTreeSet<usize>>| Net { hosts: names.iter().zip(h)
                .map(|(n, hs)| (p(n), hs.iter().map(|i| parts[*i].to_string()).collect())).collect() };
            let before = mk(&hosting);
            let after = mk(&new_hosting);
            let mut ds: BTreeMap<&str, Digests> = parts.iter().map(|q| (*q, Digests::new())).collect();
            let mut alive = Vec::new();
            for (i, stake) in contracts.iter().enumerate() {
                let c = format!("c{i}");
                let stake: Vec<&str> = stake.iter().map(|j| names[*j]).collect();
                for q in parts {
                    before.apply(ds.get_mut(q).unwrap(), q, &c, ContractEvent::Create, &stake, 1);
                }
                alive.push(ActiveContract { contract: cid(&c), counter: 0, stakeholders: ps(&stake) });
            }
            let moves: Vec<HostingMove> = names.iter().map(|n| p(n))
                .filter(|x| before.hosts[x] != after.hosts[x])
                .map(|x| HostingMove { contracts: alive.iter().filter(|c| c.stakeholders.contains(&x)).cloned().collect(),
                    before: before.hosts[&x].clone(), after: after.hosts[&x].clone(), party: x })
                .collect();
            for q in parts {
                ds.get_mut(q).unwrap().hosting_changes(q, &moves, after.peers(q), 2);
            }
            for a in parts {
                for b in parts {
                    if a != b {
                        prop_assert_eq!(digest_for(&ds[a], b), digest_for(&ds[b], a));
                    }
                }
                prop_assert!(ds[a].same_digests(&Digests::rebuild(&alive, after.local(a), after.peers(a))));
            }
        }

        #[test]
        fn a_hosting_change_keeps_every_pair_agreeing(
            hosting in prop::collection::vec(prop::collection::btree_set(0usize..3, 1..3), 4),
            contracts in prop::collection::vec(prop::collection::btree_set(0usize..4, 1..4), 0..6),
            which in 0usize..4, new_hosts in prop::collection::btree_set(0usize..3, 0..3),
        ) {
            let names = ["a", "b", "c", "d"];
            let parts = ["P", "Q", "R"];
            let mk = |h: &Vec<BTreeSet<usize>>| Net { hosts: names.iter().zip(h)
                .map(|(n, hs)| (p(n), hs.iter().map(|i| parts[*i].to_string()).collect())).collect() };
            let before = mk(&hosting);
            let mut changed = hosting.clone();
            changed[which] = new_hosts;
            let after = mk(&changed);
            let mut ds: BTreeMap<&str, Digests> = parts.iter().map(|q| (*q, Digests::new())).collect();
            let mut alive = Vec::new();
            for (i, stake) in contracts.iter().enumerate() {
                let c = format!("c{i}");
                let stake: Vec<&str> = stake.iter().map(|j| names[*j]).collect();
                for q in parts {
                    before.apply(ds.get_mut(q).unwrap(), q, &c, ContractEvent::Create, &stake, 1);
                }
                alive.push(ActiveContract { contract: cid(&c), counter: 0, stakeholders: ps(&stake) });
            }
            let x = p(names[which]);
            let of_x: Vec<ActiveContract> = alive.iter().filter(|c| c.stakeholders.contains(&x)).cloned().collect();
            for q in parts {
                ds.get_mut(q).unwrap().hosting_change(q, &x, &before.hosts[&x], &after.hosts[&x],
                    &of_x, after.peers(q), 2);
            }
            for a in parts {
                for b in parts {
                    if a != b {
                        prop_assert_eq!(digest_for(&ds[a], b), digest_for(&ds[b], a));
                    }
                }
                prop_assert!(ds[a].same_digests(&Digests::rebuild(&alive, after.local(a), after.peers(a))));
            }
        }
    }

    // ---- the grid ----

    const S: i64 = 1_000_000;

    #[test]
    fn the_checkpoint_is_the_last_grid_point_strictly_below_the_next_stamp() {
        assert_eq!(checkpoint_before(None, 125 * S, 60), Some(120 * S));
        assert_eq!(checkpoint_before(Some(60 * S), 125 * S, 60), Some(120 * S));
        assert_eq!(checkpoint_before(Some(120 * S), 125 * S, 60), None);
        // Two grid points passed: only the last is closed.
        assert_eq!(checkpoint_before(Some(60 * S), 300 * S + 1, 60), Some(300 * S));
        assert_eq!(checkpoint_before(Some(0), 5 * S, 0), None);
    }

    /// Sabotage row "flip `≤ E` to `< E`": a message stamped exactly on a grid
    /// point, as Solana's whole-second stamps produce, belongs to that point's
    /// checkpoint, so it does not close it; the next message past it does.
    #[test]
    fn a_stamp_on_a_grid_point_belongs_to_that_checkpoint() {
        assert_eq!(checkpoint_before(Some(0), 60 * S, 60), None);
        assert_eq!(checkpoint_before(Some(0), 60 * S + 1, 60), Some(60 * S));
    }

    #[test]
    fn a_commitment_runs_from_just_before_the_last_change() {
        let net = Net::new(&[("a", &["P"]), ("b", &["Q"])]);
        let mut d = Digests::new();
        net.apply(&mut d, "P", "c1", ContractEvent::Create, &["a", "b"], 30 * S);
        let owed = d.checkpoint(Some(0), 60 * S);
        assert_eq!(owed.len(), 1);
        assert_eq!((owed[0].from_exclusive, owed[0].outstanding_from, owed[0].to_inclusive),
            (30 * S - 1, 30 * S - 1, 60 * S));
        let owed = d.checkpoint(Some(60 * S), 120 * S);
        assert_eq!((owed[0].from_exclusive, owed[0].outstanding_from), (30 * S - 1, 60 * S));
        net.apply(&mut d, "P", "c1", ContractEvent::Archive { counter: 0 }, &["a", "b"], 130 * S);
        assert!(d.checkpoint(Some(120 * S), 180 * S).is_empty(), "an empty digest is not sent");
    }

    // ---- matching ----

    fn period(f: i64, t: i64, d: u8, state: PeriodState) -> Period {
        Period { from_exclusive: f, to_inclusive: t, digest: Hash([d; 32]), state }
    }
    use PeriodState::*;

    /// The boundary is `>`: a matched period ending exactly where the
    /// earliest open one starts goes, one ending after it stays.
    #[test]
    fn compaction_drops_only_the_matched_periods_before_the_earliest_open_one() {
        let mut ps = vec![period(0, 60, 1, Matched), period(60, 120, 2, Matched),
            period(120, 180, 3, Outstanding), period(100, 200, 4, Matched), period(180, 240, 5, Mismatched)];
        compact_periods(&mut ps);
        assert_eq!(ps, vec![period(120, 180, 3, Outstanding), period(100, 200, 4, Matched),
            period(180, 240, 5, Mismatched)]);
        let mut all = vec![period(0, 60, 1, Matched), period(60, 120, 2, Matched)];
        compact_periods(&mut all);
        assert_eq!(all, vec![period(60, 120, 2, Matched)]);
        let mut none: Vec<Period> = Vec::new();
        compact_periods(&mut none);
        assert!(none.is_empty());
    }

    #[test]
    fn a_commitment_splits_the_outstanding_periods_it_overlaps() {
        let ps = [period(0, 60, 1, Outstanding), period(60, 120, 2, Outstanding)];
        let o = match_commitment(&ps, 30, 90, &Hash([1; 32]));
        assert!(!o.unexpected);
        assert_eq!(o.periods, vec![period(0, 30, 1, Outstanding), period(30, 60, 1, Matched),
            period(60, 90, 2, Mismatched), period(90, 120, 2, Outstanding)]);
        assert_eq!(o.matched, vec![period(30, 60, 1, Matched)]);
        assert_eq!(o.mismatched, vec![period(60, 90, 2, Mismatched)]);
    }

    #[test]
    fn a_later_correct_commitment_turns_a_mismatch_matched() {
        let ps = [period(0, 60, 1, Mismatched)];
        let wrong = match_commitment(&ps, 0, 60, &Hash([9; 32]));
        assert_eq!(wrong.periods, ps.to_vec());
        assert!(wrong.mismatched.is_empty() && wrong.matched.is_empty() && !wrong.unexpected);
        let right = match_commitment(&ps, 0, 30, &Hash([1; 32]));
        assert_eq!(right.periods, vec![period(0, 30, 1, Matched), period(30, 60, 1, Mismatched)]);
    }

    #[test]
    fn a_matched_period_never_changes_and_a_disjoint_commitment_is_unexpected() {
        let ps = [period(0, 60, 1, Matched)];
        let o = match_commitment(&ps, 0, 60, &Hash([9; 32]));
        assert_eq!(o.periods, ps.to_vec());
        assert!(o.unexpected);
        // The boundaries are exclusive-inclusive: (60, 120] does not overlap (0, 60].
        let o = match_commitment(&[period(0, 60, 1, Outstanding)], 60, 120, &Hash([1; 32]));
        assert!(o.unexpected);
        let o = match_commitment(&[period(60, 120, 1, Outstanding)], 0, 60, &Hash([1; 32]));
        assert!(o.unexpected);
    }

    // ---- receiving ----

    fn signed(key: &SigningKey) -> AcsCommitment {
        let mut c = AcsCommitment { domain: DomainId::default_domain(), sender: "P".into(),
            counter_participant: "Q".into(), from_exclusive: 10, to_inclusive: 60,
            digest: Hash([4; 32]), signature: altcanton_model::Signature::unsigned() };
        sign_commitment(key, &mut c);
        c
    }

    #[test]
    fn a_received_commitment_is_checked_before_matching() {
        let key = SigningKey::from_bytes(&[7; 32]);
        let pk = Some(crate::signature::public_key(&key));
        let dom = DomainId::default_domain();
        let c = signed(&key);
        assert_eq!(check_received(&c, &dom, "Q", 60, pk.as_ref()), Ok(()));
        assert!(matches!(check_received(&c, &DomainId::new("other").unwrap(), "Q", 60, pk.as_ref()),
            Err(CommitmentRefusal::WrongDomain(_))));
        assert!(matches!(check_received(&c, &dom, "R", 60, pk.as_ref()), Err(CommitmentRefusal::NotForMe(_))));
        assert!(matches!(check_received(&c, &dom, "Q", 59, pk.as_ref()),
            Err(CommitmentRefusal::PeriodInFuture(60, 59))));
        assert!(matches!(check_received(&c, &dom, "Q", 60, None), Err(CommitmentRefusal::UnknownSender(_))));
        let other = Some(crate::signature::public_key(&SigningKey::from_bytes(&[8; 32])));
        assert!(matches!(check_received(&c, &dom, "Q", 60, other.as_ref()), Err(CommitmentRefusal::BadSignature(_))));
        let mut empty = c.clone();
        empty.from_exclusive = 60;
        assert!(matches!(check_received(&empty, &dom, "Q", 60, pk.as_ref()), Err(CommitmentRefusal::EmptyPeriod(60, 60))));
    }

    /// Every field is under the signature: changing any one fails it.
    #[test]
    fn the_signature_covers_every_field() {
        let key = SigningKey::from_bytes(&[7; 32]);
        let pk = crate::signature::public_key(&key);
        let c = signed(&key);
        let edits: [fn(&mut AcsCommitment); 6] = [
            |c| c.domain = DomainId::new("other").unwrap(),
            |c| c.sender = "R".into(),
            |c| c.counter_participant = "R".into(),
            |c| c.from_exclusive += 1,
            |c| c.to_inclusive += 1,
            |c| c.digest = Hash([5; 32]),
        ];
        for (i, e) in edits.iter().enumerate() {
            let mut x = c.clone();
            e(&mut x);
            assert!(!verify(&pk, &commitment_hash(&x), &x.signature), "edit {i} still verifies");
        }
    }

    // ---- #254, the pruning gate's commitment bound

    #[test]
    fn latest_clean_walks_back_through_overlapping_and_nested_periods() {
        // Nothing unclean: the time itself is clean.
        assert_eq!(latest_clean(100, []), 100);
        // A period that ends before the time leaves it clean, one ending at it does not.
        assert_eq!(latest_clean(100, [(10, 99)]), 100);
        assert_eq!(latest_clean(100, [(10, 100)]), 10);
        // Overlapping: (60, 100] lowers to 60, (40, 70] reaches past it and lowers to 40.
        assert_eq!(latest_clean(100, [(40, 70), (60, 100)]), 40);
        // Nested: (50, 80] inside (20, 100] changes nothing after (20, 100] lowered to 20.
        assert_eq!(latest_clean(100, [(50, 80), (20, 100)]), 20);
        // A gap: (60, 100] lowers to 60, and (10, 50] ends before it, so the walk stops.
        assert_eq!(latest_clean(100, [(10, 50), (60, 100)]), 60);
        // Touching: (30, 60] ends exactly at the clean point 60, which it covers.
        assert_eq!(latest_clean(100, [(30, 60), (60, 100)]), 30);
        // A period reaching past the time still lowers it.
        assert_eq!(latest_clean(100, [(70, 150)]), 70);
    }

    #[test]
    fn the_commitment_bound_skips_no_wait_peers_and_honours_the_safe_state() {
        use PeriodState::*;
        let mut periods = BTreeMap::new();
        periods.insert("p2".to_string(), vec![period(0, 40, 0, Matched), period(40, 80, 0, Mismatched)]);
        periods.insert("p3".to_string(), vec![period(0, 10, 0, Matched), period(10, 50, 0, Outstanding),
            period(50, 80, 0, Matched)]);
        // A period starting at or after the last checkpoint does not count.
        periods.insert("p4".to_string(), vec![period(80, 100, 0, Outstanding)]);
        let set = |ps: &[&str]| ps.iter().map(|p| p.to_string()).collect::<BTreeSet<String>>();
        // MATCH: p2's mismatch (40, 80] lowers 80 to 40, and p3's outstanding (10, 50]
        // covers 40, so it lowers to 10.
        assert_eq!(commitment_bound(80, &periods, &set(&[]), SafeToPrune::Match), 10);
        // MATCH_MISMATCH passes the mismatch, and p3's (10, 50] ends before 80.
        assert_eq!(commitment_bound(80, &periods, &set(&[]), SafeToPrune::MatchMismatch), 80);
        // ALL passes every state.
        assert_eq!(commitment_bound(80, &periods, &set(&[]), SafeToPrune::All), 80);
        // A peer on the no-wait list never blocks; the other still does.
        assert_eq!(commitment_bound(80, &periods, &set(&["p3"]), SafeToPrune::Match), 40);
        assert_eq!(commitment_bound(80, &periods, &set(&["p2"]), SafeToPrune::Match), 80);
        // p4's period counts once the checkpoint passes its start.
        assert_eq!(commitment_bound(90, &periods, &set(&["p2", "p3"]), SafeToPrune::Match), 80);
    }

    /// A commitment is a digest of the shared ACS at its period's end, so a matched later
    /// period makes its end clean even after an earlier mismatch, as in Canton's walk.
    #[test]
    fn a_later_matched_snapshot_is_clean_after_an_earlier_mismatch() {
        use PeriodState::*;
        let mut periods = BTreeMap::new();
        periods.insert("p2".to_string(), vec![period(0, 40, 0, Mismatched), period(40, 80, 0, Matched)]);
        assert_eq!(commitment_bound(80, &periods, &BTreeSet::new(), SafeToPrune::Match), 80);
    }

    #[test]
    fn the_safe_states_accept_what_canton_s_do() {
        use PeriodState::*;
        let table = [(SafeToPrune::Match, [true, false, false]),
            (SafeToPrune::MatchMismatch, [true, true, false]),
            (SafeToPrune::All, [true, true, true])];
        for (s, want) in table {
            assert_eq!([s.accepts(Matched), s.accepts(Mismatched), s.accepts(Outstanding)], want, "{s:?}");
        }
        assert_eq!(SafeToPrune::default(), SafeToPrune::Match);
    }
}
