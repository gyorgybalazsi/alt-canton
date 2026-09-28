//! A domain's topology: which participants are members, and which participant
//! hosts each party, as of a sequence on that domain (piece 3, the topology
//! ledger design).
//!
//! **The state is a history, not a map.** Each unique key, `Member(id)` or
//! `Hosting(party)`, holds every transaction that ever touched it, with the
//! sequence it took effect from. `hosts(party, seq)` reads the entry active at
//! `seq`, so a request is judged against topology as of its own sequence, which
//! is what Canton does and what the argument was always there for.
//!
//! **A transaction ordered at `s` takes effect from `s + 1`** (T2): the state
//! at `s` holds every transaction ordered before `s`, which is Canton's "the
//! state at t excludes t". Genesis entries take effect from 0.
//!
//! **This module folds and checks content only.** The broadcast rule and the
//! signature need the envelope and a key, and `altcanton-validation::topology`
//! runs them before it calls [`Topology::fold`]. The checks here are the
//! design's section 4, checks 3 to 6.
//!
//! The accessors live here rather than in the synchronizer because
//! participants need the same state, to learn who else is an informee.

use crate::PartyId;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// What a topology transaction asserts (T4).
///
/// **`Member` admits a participant to the domain.** It replaces a
/// `--member-keys` entry, and `key` is its Solana public key on a chain domain.
/// A gRPC domain needs none, and [`Topology::fold`] requires one only where the
/// topology was built with `requires_keys`.
///
/// **`Hosting` places a party on one participant.** One host per party, with no
/// permissions and no threshold, because 3d assumes one host throughout.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Mapping {
    Member { id: String, key: Option<[u8; 32]> },
    Hosting { party: PartyId, participant: String },
}

/// The unique key of a mapping. At most one transaction per key is active.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum MappingKey {
    Member(String),
    Hosting(PartyId),
}

impl Mapping {
    pub fn key(&self) -> MappingKey {
        match self {
            Mapping::Member { id, .. } => MappingKey::Member(id.clone()),
            Mapping::Hosting { party, .. } => MappingKey::Hosting(party.clone()),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Op {
    Replace,
    Remove,
}

impl Op {
    pub fn as_str(self) -> &'static str {
        match self { Op::Replace => "replace", Op::Remove => "remove" }
    }
}

/// A topology transaction without its signature, which is everything the
/// signature covers apart from the domain.
///
/// **The serial starts at 1 and grows by exactly 1 per key.** It is what stops
/// a replay of an old signed transaction: once a key has moved past serial `n`,
/// no transaction carrying `n` folds again. Canton's docs state the rule and its
/// code leaves the first serial unchecked; this module checks both.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TopologyTransaction {
    pub op: Op,
    pub serial: u32,
    pub mapping: Mapping,
}

/// Why [`Topology::fold`] refused a transaction. A refused transaction changes
/// nothing (T11): it is logged and stored nowhere.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum TopologyRejection {
    /// An empty member id, party or participant. The empty id is the batch
    /// commitment's broadcast leaf, and an empty host is addressable by nobody.
    EmptyName,
    /// A transaction folded at a sequence below one already folded. The fold
    /// runs in sequence order, so this is the caller's fault, never the sender's.
    OutOfOrder { seq: u64, last: u64 },
    /// The serial is not the key's last serial plus one, or not 1 for a new key.
    BadSerial { expected: u32, got: u32 },
    /// A `Remove` whose mapping is not the active one, or of a key with none.
    RemoveMismatch,
    /// A `Hosting` naming a participant that is not an active member. Canton's
    /// `UnknownMembers`.
    UnknownMember { participant: String },
    /// A `Hosting` moving a party to another participant, now or after a
    /// removal (T5). Moving a party needs its contracts to move with it.
    HostChanged { party: PartyId, host: String },
    /// Removing a member that still hosts a party (T5). Canton leaves the
    /// dangling host; this refuses it.
    MemberHostsParty { member: String, party: PartyId },
    /// A `Member` with no key where the domain needs one.
    MissingKey { member: String },
    /// A `Member` whose key another active member already holds. `MemberKeys`'
    /// own `DuplicateKey` rule, which keeps the chain from attributing one
    /// member's order to another.
    DuplicateKey { member: String, holder: String },
}

impl fmt::Display for TopologyRejection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use TopologyRejection::*;
        match self {
            EmptyName => write!(f, "a member id, party or participant is empty"),
            OutOfOrder { seq, last } =>
                write!(f, "folded at sequence {seq}, below sequence {last} already folded"),
            BadSerial { expected, got } => write!(f, "serial {got}, expected {expected}"),
            RemoveMismatch => write!(f, "the removed mapping is not the active one"),
            UnknownMember { participant } =>
                write!(f, "participant {participant} is not an active member"),
            HostChanged { party, host } =>
                write!(f, "party {} is hosted by {host}, and a host never changes", party.0),
            MemberHostsParty { member, party } =>
                write!(f, "member {member} still hosts party {}", party.0),
            MissingKey { member } => write!(f, "member {member} has no key, and this domain needs one"),
            DuplicateKey { member, holder } =>
                write!(f, "member {member} names the key member {holder} already holds"),
        }
    }
}

impl std::error::Error for TopologyRejection {}

/// One transaction in a key's history, and the sequence it took effect from.
/// It ends where the key's next entry begins, which is Canton's
/// `validFrom`/`validUntil` with the end left implicit.
#[derive(Clone, Debug)]
struct Entry {
    from: u64,
    tx: TopologyTransaction,
}

#[derive(Clone, Default, Debug)]
pub struct Topology {
    history: BTreeMap<MappingKey, Vec<Entry>>,
    /// Whether a `Member` must carry a key, which a chain domain needs.
    requires_keys: bool,
    /// The highest sequence folded, so a fold out of order is refused.
    last: Option<u64>,
}

impl Topology {
    /// An empty domain: no member and no hosting. `requires_keys` is true on a
    /// chain domain, where every member needs the Solana key the reader
    /// attributes its orders by.
    pub fn genesis(requires_keys: bool) -> Topology {
        Topology { requires_keys, ..Topology::default() }
    }

    /// A domain whose genesis admits `members`, from sequence 0. A chain
    /// domain's synchronizer is one: its own key is the topology key, so its
    /// mediator's member entry is implied rather than ordered (T6).
    pub fn genesis_with_members(requires_keys: bool,
        members: impl IntoIterator<Item = (String, Option<[u8; 32]>)>) -> Topology
    {
        let mut t = Topology::genesis(requires_keys);
        for (id, key) in members {
            t.history.insert(MappingKey::Member(id.clone()), vec![Entry { from: 0,
                tx: TopologyTransaction { op: Op::Replace, serial: 1,
                    mapping: Mapping::Member { id, key } } }]);
        }
        t
    }

    /// A topology that holds `pairs` from sequence 0, with every participant
    /// they name admitted as a keyless member. The constructor tests and the
    /// Layer 1 path use, and the one every caller used before the ledger.
    pub fn from_pairs(pairs: impl IntoIterator<Item = (PartyId, String)>) -> Topology {
        // Last pair wins for a party named twice, as the map this replaced did.
        let pairs: BTreeMap<PartyId, String> = pairs.into_iter().collect();
        let mut t = Topology::default();
        let genesis = |mapping: Mapping| vec![Entry { from: 0,
            tx: TopologyTransaction { op: Op::Replace, serial: 1, mapping } }];
        for participant in pairs.values().collect::<BTreeSet<_>>() {
            t.history.insert(MappingKey::Member(participant.clone()),
                genesis(Mapping::Member { id: participant.clone(), key: None }));
        }
        for (party, participant) in pairs {
            t.history.insert(MappingKey::Hosting(party.clone()),
                genesis(Mapping::Hosting { party, participant }));
        }
        t
    }

    /// The transaction active for `key` at `seq`: the last one that took effect
    /// at or before `seq`, unless that one is a removal.
    fn active_at(&self, key: &MappingKey, seq: u64) -> Option<&TopologyTransaction> {
        let entry = self.history.get(key)?.iter().rev().find(|e| e.from <= seq)?;
        (entry.tx.op == Op::Replace).then_some(&entry.tx)
    }

    /// The transaction active for `key` once every fold so far takes effect.
    /// The fold's checks read this, so two transactions ordered in one batch see
    /// each other in envelope order.
    fn active_latest(&self, key: &MappingKey) -> Option<&TopologyTransaction> {
        let entry = self.history.get(key)?.last()?;
        (entry.tx.op == Op::Replace).then_some(&entry.tx)
    }

    /// The participant hosting `party`, as of `seq`. **No caller caches the
    /// answer for the process lifetime**: it moves with the sequence.
    pub fn hosts(&self, party: &PartyId, seq: u64) -> Option<&str> {
        match &self.active_at(&MappingKey::Hosting(party.clone()), seq)?.mapping {
            Mapping::Hosting { participant, .. } => Some(participant.as_str()),
            Mapping::Member { .. } => None,
        }
    }

    /// The parties hosted by `participant`, as of `seq`. The inverse of `hosts`.
    ///
    /// **A `BTreeSet`, because the comparison that reads it is over sets.**
    /// `--parties` is a comma-split string that neither sorts nor
    /// deduplicates, so a list comparison would refuse a correctly configured
    /// node that wrote its parties in another order.
    pub fn parties_of(&self, participant: &str, seq: u64) -> BTreeSet<PartyId> {
        self.history.keys()
            .filter_map(|k| match self.active_at(k, seq)?.mapping {
                Mapping::Hosting { ref party, participant: ref p } if p == participant =>
                    Some(party.clone()),
                _ => None,
            })
            .collect()
    }

    /// Every active member and its key, as of `seq`. The chain reader
    /// attributes an order by it, and the batch commitment's member list is its
    /// keys.
    pub fn members(&self, seq: u64) -> BTreeMap<String, Option<[u8; 32]>> {
        self.history.keys()
            .filter_map(|k| match self.active_at(k, seq)?.mapping {
                Mapping::Member { ref id, key } => Some((id.clone(), key)),
                Mapping::Hosting { .. } => None,
            })
            .collect()
    }

    /// Whether no party has ever been hosted here, as of any sequence.
    pub fn is_empty(&self) -> bool {
        !self.history.keys().any(|k| matches!(k, MappingKey::Hosting(_)))
    }

    /// The serial of the last transaction folded for `key`, active or removed.
    /// The next one for that key must carry this plus one.
    pub fn last_serial(&self, key: &MappingKey) -> Option<u32> {
        self.history.get(key)?.last().map(|e| e.tx.serial)
    }

    /// The highest sequence folded, or `None` when only genesis is held.
    pub fn head(&self) -> Option<u64> { self.last }

    /// Check `tx` against the state and, if it passes, record it as taking
    /// effect from `seq + 1`. The design's section 4, checks 3 to 6, after an
    /// empty-name guard; the broadcast rule and the signature ran before this.
    ///
    /// **The checks read the latest state, not the state at `seq`**, so a batch
    /// that admits a member and then hosts a party on it folds both. The two
    /// agree for every transaction ordered after the last one folded.
    pub fn fold(&mut self, seq: u64, tx: TopologyTransaction) -> Result<(), TopologyRejection> {
        self.check(seq, &tx)?;
        self.last = Some(seq);
        self.history.entry(tx.mapping.key()).or_default()
            .push(Entry { from: seq.saturating_add(1), tx });
        Ok(())
    }

    fn check(&self, seq: u64, tx: &TopologyTransaction) -> Result<(), TopologyRejection> {
        use TopologyRejection::*;
        let empty = match &tx.mapping {
            Mapping::Member { id, .. } => id.is_empty(),
            Mapping::Hosting { party, participant } => party.0.is_empty() || participant.is_empty(),
        };
        if empty { return Err(EmptyName); }
        if let Some(last) = self.last
            && seq < last
        {
            return Err(OutOfOrder { seq, last });
        }
        let key = tx.mapping.key();
        let expected = self.history.get(&key).and_then(|h| h.last())
            .map_or(1, |e| e.tx.serial.saturating_add(1));
        if tx.serial != expected { return Err(BadSerial { expected, got: tx.serial }); }
        match tx.op {
            Op::Remove => {
                if self.active_latest(&key).map(|a| &a.mapping) != Some(&tx.mapping) {
                    return Err(RemoveMismatch);
                }
                if let Mapping::Member { id, .. } = &tx.mapping
                    && let Some(party) = self.hosted_latest(id).into_iter().next()
                {
                    return Err(MemberHostsParty { member: id.clone(), party });
                }
            }
            Op::Replace => match &tx.mapping {
                Mapping::Hosting { party, participant } => {
                    if self.active_latest(&MappingKey::Member(participant.clone())).is_none() {
                        return Err(UnknownMember { participant: participant.clone() });
                    }
                    let earlier = self.history.get(&key).into_iter().flatten()
                        .find_map(|e| match &e.tx.mapping {
                            Mapping::Hosting { participant: p, .. } if p != participant => Some(p),
                            _ => None,
                        });
                    if let Some(host) = earlier {
                        return Err(HostChanged { party: party.clone(), host: host.clone() });
                    }
                }
                Mapping::Member { id, key: member_key } => {
                    let Some(k) = member_key else {
                        if self.requires_keys { return Err(MissingKey { member: id.clone() }); }
                        return Ok(());
                    };
                    let holder = self.history.keys().find_map(|other| match self.active_latest(other)?.mapping {
                        Mapping::Member { id: ref o, key: Some(ok) } if o != id && ok == *k => Some(o.clone()),
                        _ => None,
                    });
                    if let Some(holder) = holder {
                        return Err(DuplicateKey { member: id.clone(), holder });
                    }
                }
            },
        }
        Ok(())
    }

    /// The parties `member` hosts once every fold so far takes effect.
    fn hosted_latest(&self, member: &str) -> BTreeSet<PartyId> {
        self.history.keys()
            .filter_map(|k| match self.active_latest(k)?.mapping {
                Mapping::Hosting { ref party, ref participant } if participant == member =>
                    Some(party.clone()),
                _ => None,
            })
            .collect()
    }

    /// Parse `alice=p1,bob=p2`. **The error names the pair and never a flag**:
    /// the synchronizer and the participant both read this map, and they spell
    /// their flags differently, so each caller prefixes its own name.
    ///
    /// **Neither half may be empty, and the failure it prevents is silent.** A
    /// submitter resolves a recipient through this map and addresses one
    /// envelope to the name it reads. No subscriber registers under `""`, and
    /// `addressed_to` treats an empty *recipient list* as a broadcast rather
    /// than an empty *name*, so `alice=` sends alice's view to nobody and the
    /// transaction only ends at the mediator's deadline. `=p1` is the same
    /// fault seen from the other side: an informee named `""`.
    pub fn parse(spec: &str) -> Result<Topology, String> {
        let pairs: Result<Vec<(PartyId, String)>, String> = spec
            .split(',')
            .map(|pair| {
                let (party, participant) = pair
                    .split_once('=')
                    .ok_or_else(|| format!("expected party=participant, got: {pair}"))?;
                if party.is_empty() {
                    return Err(format!("the party is empty in pair: {pair}"));
                }
                if participant.is_empty() {
                    return Err(format!("the participant is empty in pair: {pair}"));
                }
                Ok((PartyId(party.to_string()), participant.to_string()))
            })
            .collect();
        Ok(Topology::from_pairs(pairs?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn topo() -> Topology {
        Topology::from_pairs([
            (PartyId("alice".into()), "participant-a".to_string()),
            (PartyId("bob".into()), "participant-b".to_string()),
        ])
    }

    #[test]
    fn a_party_maps_to_the_participant_hosting_it() {
        assert_eq!(topo().hosts(&PartyId("alice".into()), 0), Some("participant-a"));
    }

    #[test]
    fn a_party_the_map_does_not_name_has_no_host() {
        assert_eq!(topo().hosts(&PartyId("carol".into()), 0), None);
    }

    #[test]
    fn parties_of_reads_the_row_a_participant_is_assigned() {
        let t = Topology::parse("alice=p1,bob=p2,carol=p1").unwrap();
        assert_eq!(
            t.parties_of("p1", 0),
            BTreeSet::from([PartyId("alice".into()), PartyId("carol".into())])
        );
    }

    /// A participant the map never names is assigned nothing. It is not an
    /// error: `--parties` is optional, and 3a's transport-only node declares
    /// no parties at all.
    #[test]
    fn a_participant_the_map_does_not_name_is_assigned_no_party() {
        let t = Topology::parse("alice=p1").unwrap();
        assert!(t.parties_of("p2", 0).is_empty());
    }

    #[test]
    fn parse_reads_every_pair() {
        let t = Topology::parse("alice=p1,bob=p2").unwrap();
        assert_eq!(t.hosts(&PartyId("alice".into()), 0), Some("p1"));
        assert_eq!(t.hosts(&PartyId("bob".into()), 0), Some("p2"));
    }

    /// The error names the pair and not the flag. Two binaries read this
    /// parser and they spell their flags differently, so each caller prefixes
    /// its own name.
    #[test]
    fn parse_refuses_a_pair_with_no_equals_sign() {
        let err = Topology::parse("alice=p1,bob").unwrap_err();
        assert!(err.contains("bob"), "{err}");
    }

    /// A participant named `""` is addressable by nobody, so the envelope a
    /// submitter builds from it reaches nobody and the transaction ends at the
    /// mediator's deadline with nothing saying why. The parser refuses it here
    /// instead, where the message can name the pair.
    #[test]
    fn parse_refuses_a_pair_whose_participant_is_empty() {
        let err = Topology::parse("alice=p1,bob=").unwrap_err();
        assert!(err.contains("bob="), "{err}");
    }

    /// The same fault seen from the other side: an informee named `""`.
    #[test]
    fn parse_refuses_a_pair_whose_party_is_empty() {
        let err = Topology::parse("=p1").unwrap_err();
        assert!(err.contains("=p1"), "{err}");
    }

    fn p(s: &str) -> PartyId { PartyId(s.into()) }

    fn member(serial: u32, id: &str, key: Option<[u8; 32]>) -> TopologyTransaction {
        TopologyTransaction { op: Op::Replace, serial, mapping: Mapping::Member { id: id.into(), key } }
    }

    fn hosting(serial: u32, party: &str, participant: &str) -> TopologyTransaction {
        TopologyTransaction { op: Op::Replace, serial,
            mapping: Mapping::Hosting { party: p(party), participant: participant.into() } }
    }

    fn remove(tx: TopologyTransaction, serial: u32) -> TopologyTransaction {
        TopologyTransaction { op: Op::Remove, serial, ..tx }
    }

    /// A domain with member `p1` from sequence 3 and alice on it from 5.
    fn ledger() -> Topology {
        let mut t = Topology::genesis(false);
        t.fold(2, member(1, "p1", None)).unwrap();
        t.fold(4, hosting(1, "alice", "p1")).unwrap();
        t
    }

    /// T2: a transaction ordered at 4 takes effect from 5, so the state at 4
    /// excludes it. This is the test the old "the answer does not move with the
    /// sequence yet" asked to be rewritten into.
    #[test]
    fn a_hosting_takes_effect_from_the_sequence_after_its_own() {
        let t = ledger();
        assert_eq!(t.hosts(&p("alice"), 4), None);
        assert_eq!(t.hosts(&p("alice"), 5), Some("p1"));
        assert_eq!(t.hosts(&p("alice"), 9_999), Some("p1"));
        assert!(t.parties_of("p1", 4).is_empty());
        assert_eq!(t.parties_of("p1", 5), BTreeSet::from([p("alice")]));
    }

    #[test]
    fn a_removed_hosting_answers_none_from_the_sequence_after_the_removal() {
        let mut t = ledger();
        t.fold(7, remove(hosting(1, "alice", "p1"), 2)).unwrap();
        assert_eq!(t.hosts(&p("alice"), 7), Some("p1"));
        assert_eq!(t.hosts(&p("alice"), 8), None);
        // T5: re-added only for the same participant, under the next serial.
        t.fold(9, hosting(3, "alice", "p1")).unwrap();
        assert_eq!(t.hosts(&p("alice"), 10), Some("p1"));
    }

    #[test]
    fn members_reads_the_active_members_and_their_keys() {
        let mut t = Topology::genesis(true);
        t.fold(0, member(1, "p1", Some([7; 32]))).unwrap();
        t.fold(3, member(1, "p2", Some([8; 32]))).unwrap();
        assert!(t.members(0).is_empty());
        assert_eq!(t.members(1), BTreeMap::from([("p1".to_string(), Some([7; 32]))]));
        assert_eq!(t.members(4).len(), 2);
    }

    /// The serial boundary: exactly the last serial plus one, from 1. A replay
    /// of the transaction already folded carries the old serial and fails.
    #[test]
    fn the_serial_must_be_the_last_one_plus_one() {
        let mut t = ledger();
        assert_eq!(t.fold(5, hosting(1, "alice", "p1")),
            Err(TopologyRejection::BadSerial { expected: 2, got: 1 }));
        assert_eq!(t.fold(5, hosting(3, "alice", "p1")),
            Err(TopologyRejection::BadSerial { expected: 2, got: 3 }));
        assert_eq!(t.fold(5, hosting(2, "bob", "p1")),
            Err(TopologyRejection::BadSerial { expected: 1, got: 2 }));
        assert_eq!(t.fold(5, hosting(0, "bob", "p1")),
            Err(TopologyRejection::BadSerial { expected: 1, got: 0 }));
        t.fold(5, hosting(2, "alice", "p1")).unwrap();
    }

    #[test]
    fn a_rejected_transaction_changes_nothing() {
        let mut t = ledger();
        let _ = t.fold(5, hosting(1, "bob", "p9")).unwrap_err();
        assert_eq!(t.hosts(&p("bob"), 100), None);
        assert_eq!(t.head(), Some(4));
        // Bob's key is untouched, so serial 1 is still the one expected.
        t.fold(6, member(1, "p9", None)).unwrap();
        t.fold(6, hosting(1, "bob", "p9")).unwrap();
    }

    #[test]
    fn a_hosting_needs_an_active_member() {
        let mut t = ledger();
        assert_eq!(t.fold(5, hosting(1, "bob", "p2")),
            Err(TopologyRejection::UnknownMember { participant: "p2".into() }));
    }

    /// T5, both halves: a host never changes, and a removal does not open a
    /// way round that.
    #[test]
    fn a_party_never_moves_to_another_participant() {
        let mut t = ledger();
        t.fold(5, member(1, "p2", None)).unwrap();
        let moved = TopologyRejection::HostChanged { party: p("alice"), host: "p1".into() };
        assert_eq!(t.fold(6, hosting(2, "alice", "p2")), Err(moved.clone()));
        t.fold(6, remove(hosting(1, "alice", "p1"), 2)).unwrap();
        assert_eq!(t.fold(7, hosting(3, "alice", "p2")), Err(moved));
    }

    /// T5's second rule, and the refusal names the party.
    #[test]
    fn a_member_that_hosts_a_party_cannot_be_removed() {
        let mut t = ledger();
        assert_eq!(t.fold(5, remove(member(1, "p1", None), 2)),
            Err(TopologyRejection::MemberHostsParty { member: "p1".into(), party: p("alice") }));
        t.fold(5, remove(hosting(1, "alice", "p1"), 2)).unwrap();
        t.fold(6, remove(member(1, "p1", None), 2)).unwrap();
        assert!(t.members(7).is_empty());
    }

    #[test]
    fn a_removal_must_name_the_active_mapping() {
        let mut t = ledger();
        t.fold(5, member(1, "p2", None)).unwrap();
        assert_eq!(t.fold(6, remove(hosting(1, "alice", "p2"), 2)),
            Err(TopologyRejection::RemoveMismatch));
        assert_eq!(t.fold(6, remove(hosting(1, "bob", "p1"), 1)),
            Err(TopologyRejection::RemoveMismatch));
        t.fold(6, remove(hosting(1, "alice", "p1"), 2)).unwrap();
        assert_eq!(t.fold(7, remove(hosting(1, "alice", "p1"), 3)),
            Err(TopologyRejection::RemoveMismatch));
    }

    #[test]
    fn a_chain_domain_needs_every_member_keyed_and_no_key_shared() {
        let mut t = Topology::genesis(true);
        assert_eq!(t.fold(0, member(1, "p1", None)),
            Err(TopologyRejection::MissingKey { member: "p1".into() }));
        t.fold(0, member(1, "p1", Some([1; 32]))).unwrap();
        assert_eq!(t.fold(1, member(1, "p2", Some([1; 32]))),
            Err(TopologyRejection::DuplicateKey { member: "p2".into(), holder: "p1".into() }));
        // A member keeps its own key when it rotates to the same one.
        t.fold(1, member(2, "p1", Some([1; 32]))).unwrap();
        // And a removed member's key is free again.
        t.fold(2, remove(member(1, "p1", Some([1; 32])), 3)).unwrap();
        t.fold(3, member(1, "p2", Some([1; 32]))).unwrap();
    }

    #[test]
    fn a_grpc_domain_takes_a_member_without_a_key() {
        Topology::genesis(false).fold(0, member(1, "p1", None)).unwrap();
    }

    #[test]
    fn an_empty_name_is_refused() {
        let mut t = ledger();
        assert_eq!(t.fold(5, member(1, "", None)), Err(TopologyRejection::EmptyName));
        assert_eq!(t.fold(5, hosting(1, "", "p1")), Err(TopologyRejection::EmptyName));
        assert_eq!(t.fold(5, hosting(1, "bob", "")), Err(TopologyRejection::EmptyName));
    }

    #[test]
    fn a_fold_below_the_last_sequence_is_refused() {
        let mut t = ledger();
        assert_eq!(t.fold(3, member(1, "p2", None)),
            Err(TopologyRejection::OutOfOrder { seq: 3, last: 4 }));
    }

    /// Genesis pairs hold from 0, and their participants are members, so a
    /// later hosting on one of them folds.
    #[test]
    fn from_pairs_admits_every_participant_it_names() {
        let mut t = topo();
        assert_eq!(t.hosts(&p("alice"), 0), Some("participant-a"));
        assert_eq!(t.members(0).keys().cloned().collect::<Vec<_>>(),
            vec!["participant-a".to_string(), "participant-b".to_string()]);
        t.fold(0, hosting(1, "carol", "participant-b")).unwrap();
        assert_eq!(t.hosts(&p("carol"), 1), Some("participant-b"));
    }
}
