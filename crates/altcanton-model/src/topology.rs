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

use crate::schema::Version;
use crate::{PackageId, PartyId, PublicKey, SigningScheme, SourceId};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// What a topology transaction asserts (T4).
///
/// **`Member` admits a participant to the domain.** It replaces a
/// `--member-keys` entry, and `key` is its ed25519 public key: its Solana key
/// on a chain domain, and its signing key on every domain (piece 5, K2).
/// [`Topology::fold`] refuses a `Member` without one. The type keeps the
/// `Option` so that an old transaction still decodes and is then refused,
/// rather than failing to decode.
///
/// **`Hosting` places a party on a set of participants** (piece 6, H1): every
/// host with its [`Permission`], and the party's confirmation `threshold`, the
/// number of its confirming hosts that must agree before the mediator counts
/// the party's vote. Canton's `PartyToParticipant`. One transaction carries the
/// whole set, so a threshold check never races a host change.
///
/// **`PartyKey` makes a party external on this domain** (piece 5, K4 and K6):
/// its own keys, held outside every participant. Since the crypto agility design's
/// A4b they are a set with a threshold, Canton's `PartyToKeyMapping`: a request
/// needs `threshold` of them, and a set of keys of different schemes whose
/// threshold is its size is a hybrid, safe while either scheme holds.
///
/// **`VettedPackage` says a participant will run one build of a module** (code
/// identity, C5). It is keyed by participant and package, so a participant can
/// vet several builds of one module at once: contracts keep running the build
/// that created them, and a new create uses the build its submitting participant
/// vetted most recently (C4(b)). Canton's `VettedPackages`, one package per entry.
///
/// **`source` names the source bundle the package was rebuilt from** (the overflow
/// guarantee design, O2). The operator's tool rebuilds the bundle and vets only a
/// package whose bytes it reproduced, so anyone can see which source a participant
/// checked and check the same bundle. The fold refuses a vetting whose source is
/// all zeros, the value an absent one would take (O-Q5).
///
/// **`version` is the build's version, as its `version()` export declares it** (the smart
/// contract upgrading design, U1), signed with the rest, so a module's builds order by version
/// from the topology alone. The fold refuses a vetting that repeats the version of another
/// active vetting of the same participant and module, Canton's `UpgradeVersion` check
/// (`PackageUpgradeValidator.validateVersion` in `digital-asset/canton` at `3694e3f`, read
/// 2026-12-07), and one that vets a package at another version than the same participant's
/// earlier vetting of it (#315 R16: the pin is per participant, since a participant signs its
/// vettings alone). A participant refuses to run a build whose own
/// `version()` differs from its vetting's.
///
/// **`DomainParameters` holds the domain's dynamic parameters** (the ledger time
/// design, L7): today only the ledger-time/record-time tolerance, in microseconds.
/// One entry per domain, under the topology key alone. Every confirmer reads it as
/// of the request's sequence, so all of them judge one view by one tolerance.
/// With no entry, [`DEFAULT_LEDGER_TIME_TOLERANCE_MICROS`] holds, as genesis.
/// Canton's `DynamicSynchronizerParameters.ledgerTimeRecordTimeTolerance`.
///
/// **`DomainKey` rotates the domain's topology key** (the crypto agility design,
/// A4a). The key in force signs it and the new key co-signs it, and from the next
/// sequence on the new key signs every topology transaction, verdict and settlement
/// notice. Before the first one, the key a node is configured with holds: the
/// genesis key. One entry per domain, and it is never removed, because a removal
/// would hand the domain back to the genesis key, which a rotation has retired.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Mapping {
    Member { id: String, key: Option<PublicKey> },
    Hosting { party: PartyId, threshold: u32, hosts: BTreeMap<String, Permission> },
    PartyKey { party: PartyId, keys: PartyKeys },
    VettedPackage { participant: String, module: String, package: PackageId, version: Version, source: SourceId },
    /// The ACS commitments design adds `reconciliation_interval_secs`: the spacing of the
    /// record-time grid commitments are exchanged on, Canton's
    /// `DynamicSynchronizerParameters.reconciliationInterval`. Positive, in whole seconds.
    ///
    /// The crypto agility design's A3 adds `signing_schemes`: the schemes a key on this
    /// domain may use, as of each sequence. Never empty. A scheme taken out of the set is
    /// retired, and the fold never lets it back in.
    DomainParameters { ledger_time_tolerance_micros: i64, reconciliation_interval_secs: u64,
        signing_schemes: BTreeSet<SigningScheme> },
    DomainKey { key: PublicKey },
}

/// An external party's keys and how many of them must sign (A4b). The fold keeps
/// `threshold` between 1 and the number of keys, and the set never empty.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct PartyKeys {
    pub threshold: u32,
    pub keys: BTreeSet<PublicKey>,
}

impl PartyKeys {
    /// One key at threshold 1: every external party before A4b.
    pub fn single(key: PublicKey) -> PartyKeys { PartyKeys { threshold: 1, keys: BTreeSet::from([key]) } }

    /// The keys as a quorum a consent can ask for.
    pub fn quorum(&self) -> Quorum { Quorum { threshold: self.threshold, keys: self.keys.clone() } }
}

/// Whether `key` may be a domain's genesis topology key (#285, stage B): its scheme is one
/// the domain accepts before any `DomainParameters` names a set. The genesis key is
/// configured, not folded, so no fold check reaches it; a domain moves its topology key to
/// ML-DSA-65 by accepting that scheme and then rotating the key (A4a).
pub fn check_genesis_key(key: &PublicKey) -> Result<(), String> {
    let schemes = default_signing_schemes();
    if schemes.contains(&key.scheme()) { return Ok(()); }
    let accepted: Vec<&str> = schemes.iter().map(|s| s.as_str()).collect();
    Err(format!("a {} topology key, but a domain accepts only {} at genesis: start on one of \
        those and rotate the topology key once the domain accepts {}",
        key.scheme(), accepted.join(", "), key.scheme()))
}

/// The signing schemes a domain accepts before any `DomainParameters` names them, and
/// again after one is removed (the crypto agility design, A3): Ed25519 alone, the only
/// scheme that verified before the set existed.
pub fn default_signing_schemes() -> BTreeSet<SigningScheme> {
    BTreeSet::from([SigningScheme::Ed25519])
}

/// What a host may do for a party (piece 6, H2), Canton's
/// `ParticipantPermission`. **Ordered from least to most**, so an upgrade is
/// `old < new`, as Canton orders it.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Hash)]
pub enum Permission {
    /// Receives and stores the party's views, and never votes.
    Observation,
    /// Votes for the party, and never submits for it.
    Confirmation,
    /// Votes, and submits for the party while its threshold is 1 (H5).
    Submission,
}

impl Permission {
    /// Whether a host with this permission votes for the party (Canton's
    /// `canConfirm`, without the onboarding flag, which H6 leaves out).
    pub fn can_confirm(self) -> bool { self >= Permission::Confirmation }

    pub fn as_str(self) -> &'static str {
        match self {
            Permission::Observation => "observe",
            Permission::Confirmation => "confirm",
            Permission::Submission => "submit",
        }
    }

    /// The inverse of [`Permission::as_str`]: `observe`, `confirm`, `submit`.
    pub fn parse(s: &str) -> Option<Permission> {
        match s {
            "observe" => Some(Permission::Observation),
            "confirm" => Some(Permission::Confirmation),
            "submit" => Some(Permission::Submission),
            _ => None,
        }
    }
}

/// The ledger-time/record-time tolerance a domain has before any
/// `DomainParameters`: 60 s, Canton's default (`SynchronizerParameters.scala`,
/// `DynamicSynchronizerParameters.defaultLedgerTimeRecordTimeTolerance`, read 2026-12-03
/// at `3694e3f`).
pub const DEFAULT_LEDGER_TIME_TOLERANCE_MICROS: i64 = 60_000_000;

/// The reconciliation interval a domain has before any `DomainParameters`: 60 s, Canton's
/// default (`SynchronizerParameters.scala:1002`, `DynamicSynchronizerParameters
/// .defaultReconciliationInterval`, read 2026-12-04 at `3694e3f`).
pub const DEFAULT_RECONCILIATION_INTERVAL_SECS: u64 = 60;

/// The longest reconciliation interval the fold accepts: the most whole seconds whose
/// microseconds fit the `i64` a record time is. A longer one would overflow the grid's
/// arithmetic and silently close no checkpoint at all. The bound is this repository's
/// representation, not a Canton rule.
pub const MAX_RECONCILIATION_INTERVAL_SECS: u64 = (i64::MAX / 1_000_000) as u64;

/// The unique key of a mapping. At most one transaction per key is active.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum MappingKey {
    Member(String),
    Hosting(PartyId),
    PartyKey(PartyId),
    VettedPackage(String, PackageId),
    DomainParameters,
    DomainKey,
}

impl Mapping {
    /// A party on one participant that may submit for it, at threshold 1:
    /// every hosting before piece 6, and the one Layer 1 and genesis use.
    pub fn single_host(party: PartyId, participant: impl Into<String>) -> Mapping {
        Mapping::Hosting { party, threshold: 1,
            hosts: BTreeMap::from([(participant.into(), Permission::Submission)]) }
    }

    /// The participant of a hosting `single_host` builds, and `None` for any
    /// other mapping.
    pub fn sole_host(&self) -> Option<&str> {
        match self {
            Mapping::Hosting { threshold: 1, hosts, .. } if hosts.len() == 1 =>
                hosts.iter().find(|(_, p)| **p == Permission::Submission).map(|(h, _)| h.as_str()),
            _ => None,
        }
    }

    /// Whether the domain's topology key must sign this mapping (#315 R1, Canton's rule): the
    /// domain's own mappings, `Member`, `DomainParameters` and `DomainKey`. A `Hosting`, a
    /// `PartyKey` and a `VettedPackage` belong to their owners, whose consent
    /// [`Topology::consent`] computes, and need no topology key, as Canton's
    /// `PartyToParticipant.requiredAuthInternal` and `VettedPackages.requiredAuth`
    /// (`community/base/src/main/scala/com/digitalasset/canton/topology/transaction/TopologyMapping.scala`
    /// in `digital-asset/canton` at `3694e3f`, read 2026-12-08) ask no synchronizer key.
    /// **`DomainKey` is the domain's too**, though R1 names only the other two: the key in force
    /// signs its own rotation, and without it the new key's holder could rotate alone.
    pub fn domain_owned(&self) -> bool {
        matches!(self, Mapping::Member { .. } | Mapping::DomainParameters { .. } | Mapping::DomainKey { .. })
    }

    pub fn key(&self) -> MappingKey {
        match self {
            Mapping::Member { id, .. } => MappingKey::Member(id.clone()),
            Mapping::Hosting { party, .. } => MappingKey::Hosting(party.clone()),
            Mapping::PartyKey { party, .. } => MappingKey::PartyKey(party.clone()),
            Mapping::VettedPackage { participant, package, .. } =>
                MappingKey::VettedPackage(participant.clone(), *package),
            Mapping::DomainParameters { .. } => MappingKey::DomainParameters,
            Mapping::DomainKey { .. } => MappingKey::DomainKey,
        }
    }
}

/// The keys whose co-signatures a transaction needs besides the topology key's
/// (piece 5, K6 and K7), read off the state before it folds.
///
/// **`all` must each sign, and each clause in `any` needs one of its quorums met.**
/// A clause is an either-or: a removed host or a downgrade is consented by the
/// owner *or* that host (piece 6, H7), so one hosting change can carry several.
/// A quorum is `threshold` of its keys (A4b): an external party's key set, or one
/// key at threshold 1. A key outside `all` and every clause may not sign at all (K8).
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Consent {
    pub all: BTreeSet<PublicKey>,
    pub any: Vec<BTreeSet<Quorum>>,
}

/// `threshold` of `keys` (A4b).
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Quorum {
    pub threshold: u32,
    pub keys: BTreeSet<PublicKey>,
}

impl Quorum {
    /// One key at threshold 1.
    pub fn one(key: PublicKey) -> Quorum { Quorum { threshold: 1, keys: BTreeSet::from([key]) } }

    /// Whether the keys present meet it.
    pub fn met_by(&self, present: impl Fn(&PublicKey) -> bool) -> bool {
        self.keys.iter().filter(|k| present(k)).count() as u64 >= u64::from(self.threshold)
    }
}

impl Consent {
    /// Every key that may sign: `all` and every key of every clause.
    pub fn allowed(&self) -> BTreeSet<PublicKey> {
        let mut out = self.all.clone();
        for clause in &self.any {
            for q in clause { out.extend(q.keys.iter().cloned()); }
        }
        out
    }

    /// Ask for `q`: every key into `all` when all of them must sign, which is one key
    /// or a hybrid, otherwise a clause of its own.
    pub fn require(&mut self, q: Quorum) {
        if q.threshold as usize >= q.keys.len() { self.all.extend(q.keys); } else { self.any.push(BTreeSet::from([q])); }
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
    /// A `Hosting` that adds `host` to a party that already has hosts, now or
    /// after a removal (T5, widened by piece 6's H6). A new host would lack the
    /// party's contracts, and nothing replicates them.
    HostChanged { party: PartyId, host: String },
    /// A `Hosting` that names no host. Removing a party's last host is the
    /// `Remove` of its mapping.
    NoHosts { party: PartyId },
    /// A `Hosting` whose threshold is 0. Canton's threshold is a `PositiveInt`.
    ZeroThreshold { party: PartyId },
    /// A threshold above the party's confirming hosts, set by a transaction
    /// that does more than remove or downgrade (H8). The party could never
    /// approve anything.
    ThresholdUnreachable { party: PartyId, threshold: u32, confirming: u32 },
    /// A `Submission` host on a party whose threshold exceeds 1 (H5). Such a
    /// party cannot submit through a participant, so no host may hold the
    /// permission.
    SubmissionAboveThresholdOne { party: PartyId, host: String },
    /// A change that needs the party's owner to consent, for a local party
    /// whose owner (the member its fingerprint names) is no longer a member.
    NoOwner { party: PartyId },
    /// Removing a member that still hosts a party (T5). Canton leaves the
    /// dangling host; this refuses it.
    MemberHostsParty { member: String, party: PartyId },
    /// A member removal while the member still vets a package. Its vettings could not be
    /// removed afterwards, since only its key may, and an id admitted again under a new key
    /// would inherit vettings that key never signed.
    MemberVetsPackage { member: String, package: PackageId },
    /// A `Member` with no key. Every domain needs one (piece 5, K2).
    MissingKey { member: String },
    /// A consent is needed from a member that has no key. Only a genesis built
    /// from pairs holds one, and nothing it hosts can change.
    UnkeyedMember { member: String },
    /// A party's first key, or a key after its removal, while the party is or
    /// was hosted here (K6's last rule). A local party never turns external
    /// under a host that did not agree to it.
    PartyKeyAfterHosting { party: PartyId },
    /// A `Member` whose key another active member already holds. `MemberKeys`'
    /// own `DuplicateKey` rule, which keeps the chain from attributing one
    /// member's order to another.
    DuplicateKey { member: String, holder: String },
    /// A party hosted or keyed here whose id is not `name::fingerprint` (K12).
    BadPartyId { party: PartyId },
    /// A party id whose fingerprint does not name the key that creates it
    /// (K12): a local party's first hosting under another member's key, or an
    /// external party's first key under another key.
    FingerprintMismatch { party: PartyId },
    /// A `VettedPackage` naming a package the same participant already vetted under
    /// another module (#315 R16: per participant, not domain-wide). A package's module is a property of its bytes, which
    /// `module()` reports, so one package never serves two modules.
    PackageModuleChanged { package: PackageId, module: String },
    /// A `VettedPackage` naming a package the same participant already vetted at
    /// another version (R16). A version is a property of the bytes, as a module is.
    PackageVersionChanged { package: PackageId, version: Version },
    /// A `VettedPackage` whose version another active vetting of the same
    /// participant and module already holds (U1, Canton's `UpgradeVersion`, from
    /// `PackageUpgradeValidator.validateVersion` at `3694e3f`, read 2026-12-07).
    DuplicateVersion { module: String, version: Version, other: PackageId },
    /// A `VettedPackage` whose source is all zeros: no bundle was named (O-Q5).
    MissingSource { package: PackageId },
    /// A `DomainParameters` whose tolerance is not positive. A zero tolerance
    /// would reject every request whose ledger time is not its record time to
    /// the microsecond, and a negative one every request.
    BadTolerance { micros: i64 },
    /// A reconciliation interval of zero seconds would put every instant on the
    /// commitment grid (the ACS commitments design, A1).
    BadReconciliationInterval,
    /// A `DomainParameters` whose `signing_schemes` is empty: no key could sign anything (A3).
    NoSigningSchemes,
    /// A key whose scheme the domain does not accept (A3).
    UnacceptedScheme { scheme: SigningScheme },
    /// A `DomainParameters` that takes out a scheme an active member's key still uses (A3).
    /// The member can rotate its key first, as it can stop hosting before it leaves.
    SchemeInUse { scheme: SigningScheme, member: String },
    /// A `DomainParameters` that puts back a scheme the domain has retired (A3). A retirement
    /// is final, so a leaked topology key alone cannot bring back a broken scheme.
    RetiredScheme { scheme: SigningScheme },
    /// A `DomainKey` removal (A4a). Removing the rotated key would put the genesis key
    /// back in force, and a domain rotates away from a key it no longer trusts.
    DomainKeyRemoved,
    /// A `PartyKey` with no key (A4b).
    NoPartyKeys { party: PartyId },
    /// A `PartyKey` whose threshold is 0 or above its number of keys (A4b).
    BadPartyThreshold { party: PartyId, threshold: u32, keys: u32 },
    /// A `DomainKey` that names a key an active member holds (A4a), so a rotation cannot
    /// hand the topology key to a participant. The separate signing domains already keep the
    /// two kinds of signature apart, and a chain domain's genesis makes its mediator a member
    /// under the topology key, so the rule runs in this direction only.
    DomainKeyHeldByMember { member: String },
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
                write!(f, "party {} cannot gain host {host}: a party's hosts are named when it is created", party.0),
            NoHosts { party } => write!(f, "the hosting of party {} names no host", party.0),
            ZeroThreshold { party } => write!(f, "the threshold of party {} is 0", party.0),
            ThresholdUnreachable { party, threshold, confirming } => write!(f,
                "party {} has threshold {threshold} and only {confirming} confirming hosts", party.0),
            SubmissionAboveThresholdOne { party, host } => write!(f,
                "host {host} may not submit for party {}, whose threshold exceeds 1", party.0),
            NoOwner { party } => write!(f,
                "party {}'s owner is no longer a member, so it cannot consent", party.0),
            MemberHostsParty { member, party } =>
                write!(f, "member {member} still hosts party {}", party.0),
            MemberVetsPackage { member, package } =>
                write!(f, "member {member} still vets package {package}"),
            MissingKey { member } => write!(f, "member {member} has no key, and every member needs one"),
            UnkeyedMember { member } =>
                write!(f, "member {member} has no key, so it cannot consent to this transaction"),
            PartyKeyAfterHosting { party } =>
                write!(f, "party {} has been hosted here, and a key must precede its first hosting", party.0),
            DuplicateKey { member, holder } =>
                write!(f, "member {member} names the key member {holder} already holds"),
            BadPartyId { party } => write!(f, "party {} is not name::fingerprint", party.0),
            FingerprintMismatch { party } =>
                write!(f, "party {}'s fingerprint does not name the key that creates it", party.0),
            PackageModuleChanged { package, module } =>
                write!(f, "package {package} was vetted here for module {module}, and a package's module never changes"),
            PackageVersionChanged { package, version } =>
                write!(f, "package {package} was vetted here at version {version}, and a package's version never changes"),
            DuplicateVersion { module, version, other } =>
                write!(f, "package {other} is already vetted as {module} {version}, and two active builds of a module never share a version"),
            MissingSource { package } => write!(f, "package {package} is vetted with no source bundle"),
            BadTolerance { micros } =>
                write!(f, "a ledger time tolerance of {micros} µs, and it must be positive"),
            BadReconciliationInterval => write!(f, "a reconciliation interval outside 1 s to {MAX_RECONCILIATION_INTERVAL_SECS} s"),
            NoSigningSchemes => write!(f, "a domain must accept at least one signing scheme"),
            UnacceptedScheme { scheme } => write!(f, "the domain does not accept {scheme} keys"),
            SchemeInUse { scheme, member } =>
                write!(f, "member {member}'s key still uses {scheme}, so the domain cannot retire it"),
            RetiredScheme { scheme } => write!(f, "{scheme} is retired here, and a retired scheme never comes back"),
            DomainKeyRemoved => write!(f, "the topology key rotates and is never removed"),
            NoPartyKeys { party } => write!(f, "party {} is given no key", party.0),
            BadPartyThreshold { party, threshold, keys } =>
                write!(f, "party {} has threshold {threshold} over {keys} keys", party.0),
            DomainKeyHeldByMember { member } =>
                write!(f, "member {member} holds that key, and the topology key is no member's"),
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
    /// The position of this entry among every entry folded, genesis first. Two
    /// vettings of one module that take effect at one sequence are told apart by it.
    order: u64,
    tx: TopologyTransaction,
}

#[derive(Clone, Default, Debug)]
pub struct Topology {
    history: BTreeMap<MappingKey, Vec<Entry>>,
    /// The highest sequence folded, so a fold out of order is refused.
    last: Option<u64>,
    /// How many entries this topology holds, genesis included: the next entry's
    /// `order`.
    entries: u64,
    /// The member that created each local party (A4b): the host whose key its
    /// fingerprint named at its first hosting. The owner of a local party is this
    /// member's **current** key, so a host can rotate its key and keep its parties.
    /// `None` once that member is removed: the party is orphaned for good, so a
    /// member later admitted under the same id, with another key, never owns it.
    owners: BTreeMap<PartyId, Option<String>>,
    /// Every party any hosting entry has ever named `host` a host of, active or not (#315
    /// R7). **A superset, never the answer**: every read checks the party's entry at its own
    /// sequence, so a delivery costs the parties its member ever hosted, not every party on
    /// the domain.
    by_host: BTreeMap<String, BTreeSet<PartyId>>,
    /// Every member id any `Member` entry has ever keyed under a key of this fingerprint
    /// (hex), active or not (R7). A superset as `by_host` is: every read checks the member's
    /// latest entry.
    by_fingerprint: BTreeMap<String, BTreeSet<String>>,
}

impl Topology {
    /// An empty domain: no member and no hosting. Every member it admits
    /// needs a key (piece 5, K2).
    pub fn genesis() -> Topology {
        Topology::default()
    }

    /// A domain whose genesis admits `members`, from sequence 0. A chain
    /// domain's synchronizer is one: its own key is the topology key, so its
    /// mediator's member entry is implied rather than ordered (T6).
    pub fn genesis_with_members(
        members: impl IntoIterator<Item = (String, Option<PublicKey>)>) -> Topology
    {
        let mut t = Topology::genesis();
        for (id, key) in members {
            let order = t.next_order();
            let tx = TopologyTransaction { op: Op::Replace, serial: 1, mapping: Mapping::Member { id, key } };
            t.index(&tx);
            t.history.insert(tx.mapping.key(), vec![Entry { from: 0, order, tx }]);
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
        for participant in pairs.values().collect::<BTreeSet<_>>() {
            t.insert_genesis(Mapping::Member { id: participant.clone(), key: None });
        }
        for (party, participant) in pairs {
            t.insert_genesis(Mapping::single_host(party, participant));
        }
        t
    }

    /// A topology that holds every hosting in `hostings` from sequence 0, with
    /// every participant they name admitted as a keyless member: piece 6's
    /// [`Topology::from_pairs`], for a genesis or a test with multi-host
    /// parties. **The fold's checks do not run**, as they do not for a pair.
    pub fn from_hostings(hostings: impl IntoIterator<Item = Mapping>) -> Topology {
        let mut t = Topology::default();
        for mapping in hostings {
            let Mapping::Hosting { hosts, .. } = &mapping else { continue };
            for participant in hosts.keys() {
                if !t.history.contains_key(&MappingKey::Member(participant.clone())) {
                    t.insert_genesis(Mapping::Member { id: participant.clone(), key: None });
                }
            }
            t.insert_genesis(mapping);
        }
        t
    }

    /// This topology with `participant` vetting `package` for `module`, built
    /// from `source`, from sequence 0, as genesis holds it. Tests and fixtures use
    /// it: a participant runs a new create only under a package its topology says
    /// it vetted.
    /// A genesis skips the fold, so this asserts the fold's O-Q5 rule itself: `source` is no zero hash.
    pub fn with_vetting(mut self, participant: &str, module: &str, package: PackageId, version: Version,
        source: SourceId) -> Topology
    {
        assert!(source != SourceId([0; 32]), "package {package} is vetted with no source bundle");
        self.insert_genesis(Mapping::VettedPackage { participant: participant.to_string(),
            module: module.to_string(), package, version, source });
        self
    }

    /// This topology with a genesis `DomainParameters` that sets the
    /// reconciliation interval to `secs` and keeps the default ledger time
    /// tolerance. Tests and demos use it to tick the ACS commitment check
    /// faster than the 60 s default. A genesis skips the fold, so this asserts
    /// the fold's bounds itself.
    pub fn with_reconciliation_interval(mut self, secs: u64) -> Topology {
        assert!((1..=MAX_RECONCILIATION_INTERVAL_SECS).contains(&secs), "a reconciliation interval of {secs} s");
        self.insert_genesis(Mapping::DomainParameters {
            ledger_time_tolerance_micros: DEFAULT_LEDGER_TIME_TOLERANCE_MICROS,
            reconciliation_interval_secs: secs, signing_schemes: default_signing_schemes() });
        self
    }

    /// This topology with a genesis `DomainParameters` that sets the ledger time tolerance
    /// to `micros` and the reconciliation interval to `secs`. Tests use it to bring the
    /// pruning gate's ledger time bound (#254) within a test's run. A genesis skips the
    /// fold, so this asserts the fold's bounds itself.
    pub fn with_domain_parameters(mut self, micros: i64, secs: u64) -> Topology {
        assert!(micros > 0, "a ledger time tolerance of {micros} µs");
        assert!((1..=MAX_RECONCILIATION_INTERVAL_SECS).contains(&secs), "a reconciliation interval of {secs} s");
        self.insert_genesis(Mapping::DomainParameters { ledger_time_tolerance_micros: micros,
            reconciliation_interval_secs: secs, signing_schemes: default_signing_schemes() });
        self
    }

    /// `mapping` as a genesis entry, from sequence 0 at serial 1, replacing any
    /// genesis entry for its key.
    fn insert_genesis(&mut self, mapping: Mapping) {
        let tx = TopologyTransaction { op: Op::Replace, serial: 1, mapping };
        self.note_owner(&tx);
        self.index(&tx);
        let order = self.next_order();
        self.history.insert(tx.mapping.key(), vec![Entry { from: 0, order, tx }]);
    }

    /// Add `tx` to the indexes (R7). Every entry that joins `history` passes through here, so
    /// no index ever misses one; an entry replaced or removed stays indexed, which costs a
    /// read only the check of its own state.
    fn index(&mut self, tx: &TopologyTransaction) {
        match &tx.mapping {
            Mapping::Hosting { party, hosts, .. } => for host in hosts.keys() {
                self.by_host.entry(host.clone()).or_default().insert(party.clone());
            },
            Mapping::Member { id, key: Some(k) } => {
                self.by_fingerprint.entry(crate::fingerprint(k)).or_default().insert(id.clone());
            }
            _ => {}
        }
    }

    /// Every `Member` key's history, in id order: `Member` is `MappingKey`'s first variant, so
    /// they all sort below the least `Hosting` key. A domain's members are few beside its
    /// parties, so this costs the members, never the parties.
    fn member_entries(&self) -> impl Iterator<Item = (&MappingKey, &Vec<Entry>)> {
        self.history.range(..MappingKey::Hosting(PartyId(String::new())))
    }

    /// Every `VettedPackage` key of `participant`'s, in package order: one range of the map.
    fn vettings_of<'a>(&'a self, participant: &str) -> impl Iterator<Item = (&'a MappingKey, &'a Vec<Entry>)> {
        self.history.range(MappingKey::VettedPackage(participant.to_string(), PackageId([0; 32]))
            ..=MappingKey::VettedPackage(participant.to_string(), PackageId([0xff; 32])))
    }

    /// The active members, once every fold so far takes effect, whose key has fingerprint `fp`
    /// (hex), in id order.
    fn members_with_fingerprint<'a>(&'a self, fp: &'a str) -> impl Iterator<Item = (&'a str, &'a PublicKey)> {
        self.by_fingerprint.get(fp).into_iter().flatten().filter_map(move |id| {
            match &self.active_latest(&MappingKey::Member(id.clone()))?.mapping {
                Mapping::Member { key: Some(k), .. } if crate::fingerprint(k) == fp => Some((id.as_str(), k)),
                _ => None,
            }
        })
    }

    fn next_order(&mut self) -> u64 {
        let order = self.entries;
        self.entries += 1;
        order
    }

    /// Every member this topology holds, given the key `key_of` names for it,
    /// in every transaction that admitted it. Piece 5-2's tests use it: a
    /// request is signed by its sender's member key, so a topology of keyless
    /// members verifies nothing.
    pub fn with_member_keys(mut self, key_of: impl Fn(&str) -> PublicKey) -> Topology {
        for entries in self.history.values_mut() {
            for e in entries {
                if let Mapping::Member { id, key } = &mut e.tx.mapping {
                    *key = Some(key_of(id));
                }
            }
        }
        let members: Vec<TopologyTransaction> = self.member_entries()
            .flat_map(|(_, es)| es.iter().map(|e| e.tx.clone())).collect();
        for tx in &members { self.index(tx); }
        // A4b: with keys in place, a genesis party's creator is known, so its owner
        // survives its host's rotation as a folded party's does.
        let genesis: Vec<(PartyId, BTreeMap<String, Permission>)> = self.history.values()
            .filter_map(|es| match &es.first()?.tx.mapping {
                Mapping::Hosting { party, hosts, .. } => Some((party.clone(), hosts.clone())),
                _ => None,
            }).collect();
        for (party, hosts) in genesis {
            if self.owners.contains_key(&party) { continue; }
            if let Some(h) = self.creator(&party, &hosts) { self.owners.insert(party, Some(h)); }
        }
        self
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

    /// The participant hosting `party`, as of `seq`, **when it is the party's
    /// only host, submits for it, and the threshold is 1**: the one shape
    /// every hosting had before piece 6 ([`Mapping::sole_host`]). `None` for
    /// any other party. Every production path reads [`Topology::hosts_of`]
    /// since piece 6 (6-3 moved reassignment); tests read this for the
    /// one-host shape. **No caller caches the answer for the process
    /// lifetime**: it moves with the sequence.
    pub fn hosts(&self, party: &PartyId, seq: u64) -> Option<&str> {
        self.active_at(&MappingKey::Hosting(party.clone()), seq)?.mapping.sole_host()
    }

    /// Every host of `party` and its permission, as of `seq` (piece 6).
    pub fn hosts_of(&self, party: &PartyId, seq: u64) -> Option<&BTreeMap<String, Permission>> {
        match &self.active_at(&MappingKey::Hosting(party.clone()), seq)?.mapping {
            Mapping::Hosting { hosts, .. } => Some(hosts),
            _ => None,
        }
    }

    /// `party`'s confirmation threshold, as of `seq` (piece 6).
    pub fn threshold_of(&self, party: &PartyId, seq: u64) -> Option<u32> {
        match &self.active_at(&MappingKey::Hosting(party.clone()), seq)?.mapping {
            Mapping::Hosting { threshold, .. } => Some(*threshold),
            _ => None,
        }
    }

    /// `party`'s own keys and their threshold, as of `seq`, when the party is
    /// external on this domain (K4, A4b). `None` is a local party, whose host
    /// speaks for it.
    pub fn party_keys(&self, party: &PartyId, seq: u64) -> Option<PartyKeys> {
        match self.active_at(&MappingKey::PartyKey(party.clone()), seq)?.mapping {
            Mapping::PartyKey { ref keys, .. } => Some(keys.clone()),
            _ => None,
        }
    }

    /// The member recorded as `party`'s creator (A4b), when it is a local party
    /// whose creator is still a member. `None` otherwise: an external party, a party
    /// whose creator was removed, or one no hosting recorded, whose owner is then
    /// the active member its fingerprint names.
    pub fn owner_member(&self, party: &PartyId) -> Option<&str> {
        self.owners.get(party)?.as_deref()
    }

    /// The topology key in force at `seq` (A4a): the last `DomainKey` that took effect
    /// at or before it, or `genesis`, the key a node is configured with, before any.
    /// Every topology transaction, verdict and settlement notice is checked against it.
    pub fn topology_key(&self, genesis: &PublicKey, seq: u64) -> PublicKey {
        match self.active_at(&MappingKey::DomainKey, seq).map(|t| &t.mapping) {
            Some(Mapping::DomainKey { key }) => key.clone(),
            _ => genesis.clone(),
        }
    }

    /// The topology key once every fold so far takes effect, or `genesis` before any
    /// rotation. The synchronizer signs its next topology transaction with it, and the
    /// scheme checks read it.
    pub fn topology_key_latest(&self, genesis: &PublicKey) -> PublicKey {
        match self.active_latest(&MappingKey::DomainKey).map(|t| &t.mapping) {
            Some(Mapping::DomainKey { key }) => key.clone(),
            _ => genesis.clone(),
        }
    }

    /// `member`'s key, as of `seq`. `None` for a member that is not active
    /// then, and for one admitted without a key. Piece 5-2 verifies every
    /// request and response signature against it.
    pub fn member_key(&self, member: &str, seq: u64) -> Option<PublicKey> {
        match self.active_at(&MappingKey::Member(member.to_string()), seq)?.mapping {
            Mapping::Member { ref key, .. } => key.clone(),
            _ => None,
        }
    }

    /// The parties hosted by `participant`, as of `seq`. The inverse of `hosts`.
    ///
    /// **A `BTreeSet`, because the comparison that reads it is over sets.**
    /// `--parties` is a comma-split string that neither sorts nor
    /// deduplicates, so a list comparison would refuse a correctly configured
    /// node that wrote its parties in another order.
    ///
    /// **Every permission counts** (piece 6): an observer receives its parties'
    /// views, so it subscribes for them and the gap rule reads them (H13).
    pub fn parties_of(&self, participant: &str, seq: u64) -> BTreeSet<PartyId> {
        self.parties_with(participant, seq, |_| true)
    }

    /// The parties `participant` hosts with a confirming permission, as of
    /// `seq`: the ones it answers the mediator for (piece 6, H2).
    pub fn confirming_parties_of(&self, participant: &str, seq: u64) -> BTreeSet<PartyId> {
        self.parties_with(participant, seq, Permission::can_confirm)
    }

    /// Whether `participant` may submit for `party` as of `seq` (piece 6, H5):
    /// it hosts the party with `Submission`, or with any permission when the
    /// party is external and signs for itself. **The threshold is not read
    /// here**: the fold refuses `Submission` above threshold 1, so a party with
    /// a submitting host has threshold 1.
    pub fn may_submit(&self, party: &PartyId, participant: &str, seq: u64) -> bool {
        let Some(permission) = self.hosts_of(party, seq).and_then(|h| h.get(participant)) else {
            return false;
        };
        *permission == Permission::Submission || self.party_keys(party, seq).is_some()
    }

    fn parties_with(&self, participant: &str, seq: u64, keep: impl Fn(Permission) -> bool)
        -> BTreeSet<PartyId>
    {
        // R7: the parties this participant ever hosted, each checked at `seq`, rather than
        // every mapping on the domain.
        self.by_host.get(participant).into_iter().flatten()
            .filter(|party| self.active_at(&MappingKey::Hosting((*party).clone()), seq)
                .is_some_and(|tx| matches!(&tx.mapping, Mapping::Hosting { hosts, .. }
                    if hosts.get(participant).is_some_and(|p| keep(*p)))))
            .cloned()
            .collect()
    }

    /// The parties with an active hosting as of `seq`, in id order, each with its hosts: those
    /// after `after` whose id starts with `prefix`, at most `limit` of them (#315 R8, a
    /// participant's `ListKnownParties` page). **A key-range read**: it starts at the first
    /// hosting key past `after` and the prefix, and stops at the first key outside the prefix,
    /// so a page costs its own entries and the removed parties between them, never the domain.
    pub fn hosted_parties(&self, after: Option<&PartyId>, prefix: &str, seq: u64, limit: usize)
        -> Vec<(PartyId, BTreeMap<String, Permission>)>
    {
        use std::ops::Bound;
        let from_prefix = MappingKey::Hosting(PartyId(prefix.to_string()));
        let start = match after {
            Some(a) if a.0.as_str() >= prefix => Bound::Excluded(MappingKey::Hosting(a.clone())),
            _ => Bound::Included(from_prefix),
        };
        self.history.range((start, Bound::Unbounded))
            .map_while(|(k, _)| match k {
                MappingKey::Hosting(p) if p.0.starts_with(prefix) => Some(k),
                _ => None,
            })
            .filter_map(|k| match &self.active_at(k, seq)?.mapping {
                Mapping::Hosting { party, hosts, .. } => Some((party.clone(), hosts.clone())),
                _ => None,
            })
            .take(limit)
            .collect()
    }

    /// Every active member and its key, as of `seq`. The chain reader
    /// attributes an order by it, and the batch commitment's member list is its
    /// keys.
    pub fn members(&self, seq: u64) -> BTreeMap<String, Option<PublicKey>> {
        self.member_entries()
            .filter_map(|(k, _)| match self.active_at(k, seq)?.mapping {
                Mapping::Member { ref id, ref key } => Some((id.clone(), key.clone())),
                _ => None,
            })
            .collect()
    }

    /// Every build `participant` vets for `module` as of `seq`, with its version: the
    /// participant's lineage of the module, which `vet` checks a new build against (the smart
    /// contract upgrading design, U3).
    pub fn lineage(&self, participant: &str, module: &str, seq: u64) -> Vec<(PackageId, Version)> {
        self.vettings_of(participant)
            .filter_map(|(k, _)| self.active_at(k, seq))
            .filter_map(|tx| match &tx.mapping {
                Mapping::VettedPackage { module: m, package, version, .. } if m == module =>
                    Some((*package, version.clone())),
                _ => None,
            })
            .collect()
    }

    /// **Every member's latest membership**: the sequence it last took effect from, and the
    /// sequence a removal after that took effect from, if one did (issue #128's design, §5.2).
    /// A key rotation continues a membership; only a `Replace` after a `Remove`, or the first
    /// one, starts one. A genesis member starts at 0.
    pub fn member_spans(&self) -> BTreeMap<String, (u64, Option<u64>)> {
        let mut spans = BTreeMap::new();
        for (key, entries) in self.member_entries() {
            let MappingKey::Member(id) = key else { continue };
            let mut span: Option<(u64, Option<u64>)> = None;
            for e in entries {
                span = match (e.tx.op, span) {
                    (Op::Replace, Some((from, None))) => Some((from, None)),
                    (Op::Replace, _) => Some((e.from, None)),
                    (Op::Remove, Some((from, None))) => Some((from, Some(e.from))),
                    (Op::Remove, other) => other,
                };
            }
            if let Some(span) = span { spans.insert(id.clone(), span); }
        }
        spans
    }

    /// Whether `participant` vets `package` as `module` as of `seq` (C5). A package vetted
    /// under another module's name does not count for this one.
    pub fn vets(&self, participant: &str, module: &str, package: &PackageId, seq: u64) -> bool {
        matches!(self.active_at(&MappingKey::VettedPackage(participant.to_string(), *package), seq),
            Some(TopologyTransaction { mapping: Mapping::VettedPackage { module: m, .. }, .. }) if m == module)
    }

    /// The package each module's new contracts are created under when
    /// `participant` submits, as of `seq` (C4(b)): of the packages it vets for a
    /// module, the one it vetted most recently. A module it vets nothing for is
    /// absent, and a create of it is refused.
    pub fn vetted_modules(&self, participant: &str, seq: u64) -> BTreeMap<String, PackageId> {
        self.vetted_builds(participant, seq).into_iter().map(|(m, (p, _))| (m, p)).collect()
    }

    /// The version of every package `participant` has vetted at or before `seq`, active or
    /// removed (U1). The fold keeps one version per package for each participant (#315 R16),
    /// so this is the version a package's own `version()` must report when this participant
    /// runs it. Another participant's claim binds only that participant.
    pub fn package_versions(&self, participant: &str, seq: u64) -> BTreeMap<PackageId, Version> {
        let mut out = BTreeMap::new();
        for (k, entries) in self.vettings_of(participant) {
            let MappingKey::VettedPackage(_, package) = k else { continue };
            for e in entries.iter().filter(|e| e.from <= seq) {
                if let Mapping::VettedPackage { version, .. } = &e.tx.mapping {
                    out.insert(*package, version.clone());
                }
            }
        }
        out
    }

    /// [`vetted_modules`](Self::vetted_modules), with the version each package is vetted at
    /// (the smart contract upgrading design, U1), so a participant refuses to run a build whose
    /// own `version()` says otherwise.
    pub fn vetted_builds(&self, participant: &str, seq: u64) -> BTreeMap<String, (PackageId, Version)> {
        let mut newest: BTreeMap<String, ((u64, u64, PackageId), Version)> = BTreeMap::new();
        for (_, entries) in self.vettings_of(participant) {
            let Some(entry) = entries.iter().rev().find(|e| e.from <= seq) else { continue };
            let Mapping::VettedPackage { module, package, version, .. } = &entry.tx.mapping else { continue };
            if entry.tx.op != Op::Replace { continue; }
            // When it took effect, then its place in the fold, so a vetting that
            // lands in the same batch as another still has a well-defined rank.
            let rank = (entry.from, entry.order, *package);
            if newest.get(module).is_none_or(|(n, _)| rank > *n) {
                newest.insert(module.clone(), (rank, version.clone()));
            }
        }
        newest.into_iter().map(|(m, ((_, _, p), v))| (m, (p, v))).collect()
    }

    /// The ledger-time/record-time tolerance as of `seq`, in microseconds
    /// (the ledger time design, L5 and L7). The default until a
    /// `DomainParameters` takes effect, and again after one is removed.
    pub fn ledger_time_tolerance(&self, seq: u64) -> i64 {
        match self.active_at(&MappingKey::DomainParameters, seq).map(|t| &t.mapping) {
            Some(Mapping::DomainParameters { ledger_time_tolerance_micros, .. }) => *ledger_time_tolerance_micros,
            _ => DEFAULT_LEDGER_TIME_TOLERANCE_MICROS,
        }
    }

    /// The reconciliation interval as of `seq`, in seconds (the ACS commitments design, A1). The
    /// default until a `DomainParameters` takes effect, and again after one is removed.
    pub fn reconciliation_interval(&self, seq: u64) -> u64 {
        match self.active_at(&MappingKey::DomainParameters, seq).map(|t| &t.mapping) {
            Some(Mapping::DomainParameters { reconciliation_interval_secs, .. }) => *reconciliation_interval_secs,
            _ => DEFAULT_RECONCILIATION_INTERVAL_SECS,
        }
    }

    /// The signing schemes the domain accepts as of `seq` (the crypto agility design, A3).
    /// [`default_signing_schemes`] until a `DomainParameters` takes effect, and again after
    /// one is removed. Every signature check reads it at its own sequence.
    pub fn signing_schemes(&self, seq: u64) -> BTreeSet<SigningScheme> {
        match self.active_at(&MappingKey::DomainParameters, seq).map(|t| &t.mapping) {
            Some(Mapping::DomainParameters { signing_schemes, .. }) => signing_schemes.clone(),
            _ => default_signing_schemes(),
        }
    }

    /// Whether the domain accepts `scheme` as of `seq`.
    pub fn accepts(&self, scheme: SigningScheme, seq: u64) -> bool {
        match self.active_at(&MappingKey::DomainParameters, seq).map(|t| &t.mapping) {
            Some(Mapping::DomainParameters { signing_schemes, .. }) => signing_schemes.contains(&scheme),
            _ => scheme == SigningScheme::Ed25519,
        }
    }

    /// The signing schemes once every fold so far takes effect. The fold's checks and
    /// the co-signature check read this.
    pub fn signing_schemes_latest(&self) -> BTreeSet<SigningScheme> {
        Self::schemes_of(self.active_latest(&MappingKey::DomainParameters))
    }

    /// The set a `DomainParameters` transaction leaves in force: its own on a replace,
    /// the default on a remove.
    fn schemes_of(tx: Option<&TopologyTransaction>) -> BTreeSet<SigningScheme> {
        match tx {
            Some(TopologyTransaction { op: Op::Replace,
                mapping: Mapping::DomainParameters { signing_schemes, .. }, .. }) => signing_schemes.clone(),
            _ => default_signing_schemes(),
        }
    }

    /// The set `tx` leaves in force once folded: `None` when it is no `DomainParameters`.
    /// The topology key's check reads it, because only that check knows the key.
    pub fn signing_schemes_after(tx: &TopologyTransaction) -> Option<BTreeSet<SigningScheme>> {
        matches!(tx.mapping, Mapping::DomainParameters { .. }).then(|| Self::schemes_of(Some(tx)))
    }

    /// Every scheme this domain has retired: each one a `DomainParameters` took out of the
    /// set in force before it, genesis's default included.
    fn retired_schemes(&self) -> BTreeSet<SigningScheme> {
        let mut retired = BTreeSet::new();
        let mut before = default_signing_schemes();
        for e in self.history.get(&MappingKey::DomainParameters).into_iter().flatten() {
            let after = Self::schemes_of(Some(&e.tx));
            retired.extend(before.difference(&after).copied());
            before = after;
        }
        retired
    }

    /// Whether no party has ever been hosted here, as of any sequence.
    pub fn is_empty(&self) -> bool {
        !self.history.range(MappingKey::Hosting(PartyId(String::new()))..).next()
            .is_some_and(|(k, _)| matches!(k, MappingKey::Hosting(_)))
    }

    /// The serial of the last transaction folded for `key`, active or removed.
    /// The next one for that key must carry this plus one.
    pub fn last_serial(&self, key: &MappingKey) -> Option<u32> {
        self.history.get(key)?.last().map(|e| e.tx.serial)
    }

    /// The last transaction folded for `key`, active or removed, and the sequence it took effect
    /// from. The admin call reads it to learn whether the transaction it ordered is the one that
    /// folded, and not another at the same serial (#315 P1).
    pub fn last_entry(&self, key: &MappingKey) -> Option<(u64, &TopologyTransaction)> {
        self.history.get(key)?.last().map(|e| (e.from, &e.tx))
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
        self.note_owner(&tx);
        self.index(&tx);
        self.last = Some(seq);
        let order = self.next_order();
        self.history.entry(tx.mapping.key()).or_default()
            .push(Entry { from: seq.saturating_add(1), order, tx });
        Ok(())
    }

    /// Record `tx` from `seq + 1` **without the fold's checks**, behind the `testing`
    /// feature, for a test that wants a state in one step which the fold reaches only
    /// through several, such as a domain that retired Ed25519 (since stage B, the
    /// participant's `ml_dsa_migration.rs` reaches it through the real fold). Never
    /// enabled by a binary.
    #[cfg(feature = "testing")]
    pub fn fold_unchecked(&mut self, seq: u64, tx: TopologyTransaction) {
        self.note_owner(&tx);
        self.index(&tx);
        self.last = Some(seq);
        let order = self.next_order();
        self.history.entry(tx.mapping.key()).or_default()
            .push(Entry { from: seq.saturating_add(1), order, tx });
    }

    /// A4b, before `tx` joins the history: a local party's first hosting records
    /// the host that created it, and a member's removal orphans every party it
    /// created, for good.
    fn note_owner(&mut self, tx: &TopologyTransaction) {
        match tx {
            TopologyTransaction { op: Op::Replace, mapping: Mapping::Hosting { party, hosts, .. }, .. } => {
                if self.history.contains_key(&MappingKey::Hosting(party.clone()))
                    || self.party_key_latest(party).is_some()
                {
                    return;
                }
                if let Some(h) = self.creator(party, hosts) { self.owners.insert(party.clone(), Some(h)); }
            }
            TopologyTransaction { op: Op::Remove, mapping: Mapping::Member { id, .. }, .. } => {
                for owner in self.owners.values_mut() {
                    if owner.as_deref() == Some(id.as_str()) { *owner = None; }
                }
            }
            _ => {}
        }
    }

    /// The host among `hosts` whose current member key `party`'s fingerprint names.
    fn creator(&self, party: &PartyId, hosts: &BTreeMap<String, Permission>) -> Option<String> {
        let (_, fp) = party.split()?;
        hosts.keys().find(|h| matches!(self.member_key_latest(h),
            Some(Some(ref k)) if crate::fingerprint(k) == fp)).cloned()
    }

    /// The co-signatures `tx` needs, read off the latest state, as the fold's
    /// checks read it (piece 5, K6 and K7). `altcanton-validation` compares the
    /// co-signatures present against it before [`Topology::fold`] runs.
    ///
    /// **A requirement this cannot compute is a rejection**, and the fold
    /// would refuse the same transaction: a hosting on a participant that is
    /// not an active member, or a `Member` with no key.
    pub fn consent(&self, tx: &TopologyTransaction) -> Result<Consent, TopologyRejection> {
        use TopologyRejection::*;
        let mut c = Consent::default();
        match (&tx.mapping, tx.op) {
            // A member consents to its admission with its new key, and to a
            // rotation with its old key too.
            (Mapping::Member { id, key }, Op::Replace) => {
                let new = key.clone().ok_or_else(|| MissingKey { member: id.clone() })?;
                c.all.insert(new);
                if let Some(Some(old)) = self.member_key_latest(id) { c.all.insert(old); }
            }
            // The topology key alone removes a member, and T5 keeps it from
            // removing one that hosts a party.
            (Mapping::Member { .. }, Op::Remove) => {}
            // Piece 6, H7: Canton's `requiredAuthInternal`, read off the
            // difference between the active hosting and this one.
            (Mapping::Hosting { party, threshold, hosts }, Op::Replace) => {
                let prev = match self.active_latest(&tx.mapping.key()).map(|a| &a.mapping) {
                    Some(Mapping::Hosting { threshold: t, hosts: h, .. }) => Some((*t, h)),
                    _ => None,
                };
                let owner = self.owner_latest(party);
                let need_owner = |c: &mut Consent| -> Result<(), TopologyRejection> {
                    c.require(owner.clone().ok_or_else(|| NoOwner { party: party.clone() })?);
                    Ok(())
                };
                let either = |host: &str| -> Result<BTreeSet<Quorum>, TopologyRejection> {
                    let mut clause = BTreeSet::from([Quorum::one(self.consenting_member(host)?)]);
                    clause.extend(owner.clone());
                    Ok(clause)
                };
                match prev {
                    // A party's first hosting: every host it names, and the
                    // owner, which for an external party is its key. A
                    // hosting after a remove needs the owner as well, local or
                    // not: K12's check runs only at creation, so without it a
                    // remaining host could re-create the party on itself.
                    None => {
                        for host in hosts.keys() { c.all.insert(self.consenting_member(host)?); }
                        if let Some(k) = self.party_key_latest(party) { c.require(k.quorum()); }
                        if self.history.contains_key(&MappingKey::Hosting(party.clone())) { need_owner(&mut c)?; }
                    }
                    Some((old_t, old)) => {
                        let mut changed = false;
                        if *threshold != old_t { need_owner(&mut c)?; changed = true; }
                        for (host, perm) in hosts {
                            match old.get(host) {
                                // An added host: the owner and the host. H6's
                                // fold refuses it, so this arm never folds.
                                None => {
                                    need_owner(&mut c)?;
                                    c.all.insert(self.consenting_member(host)?);
                                    changed = true;
                                }
                                Some(was) if perm > was => {
                                    need_owner(&mut c)?;
                                    c.all.insert(self.consenting_member(host)?);
                                    changed = true;
                                }
                                Some(was) if perm < was => { c.any.push(either(host)?); changed = true; }
                                Some(_) => {}
                            }
                        }
                        for host in old.keys().filter(|h| !hosts.contains_key(*h)) {
                            c.any.push(either(host)?);
                            changed = true;
                        }
                        // A replace that changes nothing: Canton's fallback,
                        // the party.
                        if !changed { need_owner(&mut c)?; }
                    }
                }
            }
            // Removing the mapping: the owner, or the party's host when it has
            // only one, as H7 reads since its 2026-12-03 amendment. It keeps
            // piece 5's K7, "either side unhosts alone", and Canton's own
            // reason that a participant can unilaterally unhost a party
            // (`TopologyMapping.scala`, finding 9), for a sole host, which
            // cannot leave with a replace because a hosting needs a host. The
            // host cannot then re-create the party on itself: a hosting after
            // a remove needs the owner. A host of several leaves with a
            // replace instead.
            (Mapping::Hosting { party, hosts, .. }, Op::Remove) => {
                let mut clause: BTreeSet<Quorum> = self.owner_latest(party).into_iter().collect();
                if hosts.len() == 1
                    && let Some(host) = hosts.keys().next()
                {
                    clause.insert(Quorum::one(self.consenting_member(host)?));
                }
                if clause.is_empty() { return Err(NoOwner { party: party.clone() }); }
                c.any.push(clause);
            }
            // Every new key proves possession, and a rotation needs the current set's
            // threshold as well, so a leaked topology key alone cannot re-key a party
            // (A4b, Canton's `PartyToKeyMapping` rule). A key the current set already
            // holds proved possession when it joined.
            (Mapping::PartyKey { party, keys }, Op::Replace) => {
                let current = self.party_key_latest(party);
                for k in &keys.keys {
                    if !current.as_ref().is_some_and(|cur| cur.keys.contains(k)) { c.all.insert(k.clone()); }
                }
                if let Some(cur) = current { c.require(cur.quorum()); }
            }
            (Mapping::PartyKey { keys, .. }, Op::Remove) => { c.require(keys.quorum()); }
            // Only a participant says what it runs, so its own key signs a vetting
            // and an unvetting both. Canton's `VettedPackages` is the participant's
            // alone in the same way, so a leaked topology key cannot change it.
            (Mapping::VettedPackage { participant, .. }, _) => {
                c.all.insert(self.consenting_member(participant)?);
            }
            // The domain's own parameters: the topology key alone, as Canton's
            // synchronizer owners set them.
            (Mapping::DomainParameters { .. }, _) => {}
            // A4a: the new topology key proves possession. The key in force signs
            // the transaction itself, so it needs no co-signature here.
            (Mapping::DomainKey { key }, Op::Replace) => { c.all.insert(key.clone()); }
            // The fold refuses every removal.
            (Mapping::DomainKey { .. }, Op::Remove) => {}
        }
        Ok(c)
    }

    /// Whether any `Member` transaction for `member` was ever folded, a removed one included.
    /// The sequencer's member authentication refuses such a name as a candidate (issue #387).
    pub fn ever_member(&self, member: &str) -> bool {
        self.history.contains_key(&MappingKey::Member(member.to_string()))
    }

    /// The key of `member` once every fold so far takes effect: `None` when it
    /// is not an active member, `Some(None)` when it is one without a key.
    pub fn member_key_latest(&self, member: &str) -> Option<Option<PublicKey>> {
        match self.active_latest(&MappingKey::Member(member.to_string()))?.mapping {
            Mapping::Member { ref key, .. } => Some(key.clone()),
            _ => None,
        }
    }

    /// The key a consent from `member` is checked against.
    fn consenting_member(&self, member: &str) -> Result<PublicKey, TopologyRejection> {
        match self.member_key_latest(member) {
            None => Err(TopologyRejection::UnknownMember { participant: member.to_string() }),
            Some(None) => Err(TopologyRejection::UnkeyedMember { member: member.to_string() }),
            Some(Some(k)) => Ok(k),
        }
    }

    /// The keys that speak for `party` itself (piece 6, H7): its own key set when
    /// it is external, otherwise the **current** key of the member recorded as its
    /// creator (A4b), so a host's key rotation keeps its parties, and nobody's once
    /// that member is removed. A party nothing recorded, one whose genesis hosting
    /// named no keyed creator, falls back to the active member its fingerprint names
    /// (K12). `None` when neither exists any more.
    fn owner_latest(&self, party: &PartyId) -> Option<Quorum> {
        if let Some(k) = self.party_key_latest(party) { return Some(k.quorum()); }
        if let Some(recorded) = self.owners.get(party) {
            return match self.member_key_latest(recorded.as_deref()?) {
                Some(Some(k)) => Some(Quorum::one(k)),
                _ => None,
            };
        }
        let (_, fp) = party.split()?;
        self.members_with_fingerprint(fp).next().map(|(_, key)| Quorum::one(key.clone()))
    }

    fn party_key_latest(&self, party: &PartyId) -> Option<PartyKeys> {
        match self.active_latest(&MappingKey::PartyKey(party.clone()))?.mapping {
            Mapping::PartyKey { ref keys, .. } => Some(keys.clone()),
            _ => None,
        }
    }

    /// [`Topology::fold`]'s checks alone: whether `tx` would fold at `seq`, changing nothing.
    /// The synchronizer's admin call dry-runs against its live state with it, rather than a
    /// copy of the whole topology per call (#315 R7).
    pub fn check_fold(&self, seq: u64, tx: &TopologyTransaction) -> Result<(), TopologyRejection> {
        self.check(seq, tx)
    }

    fn check(&self, seq: u64, tx: &TopologyTransaction) -> Result<(), TopologyRejection> {
        use TopologyRejection::*;
        let empty = match &tx.mapping {
            Mapping::Member { id, .. } => id.is_empty(),
            Mapping::Hosting { party, hosts, .. } =>
                party.0.is_empty() || hosts.keys().any(|h| h.is_empty()),
            Mapping::PartyKey { party, .. } => party.0.is_empty(),
            Mapping::VettedPackage { participant, module, .. } => participant.is_empty() || module.is_empty(),
            Mapping::DomainParameters { .. } | Mapping::DomainKey { .. } => false,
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
                if let Mapping::DomainKey { .. } = &tx.mapping { return Err(DomainKeyRemoved); }
                if self.active_latest(&key).map(|a| &a.mapping) != Some(&tx.mapping) {
                    return Err(RemoveMismatch);
                }
                if let Mapping::Member { id, .. } = &tx.mapping
                    && let Some(party) = self.hosted_latest(id).into_iter().next()
                {
                    return Err(MemberHostsParty { member: id.clone(), party });
                }
                if let Mapping::Member { id, .. } = &tx.mapping
                    && let Some(package) = self.vettings_of(id).find_map(|(k, _)| match k {
                        MappingKey::VettedPackage(_, package) if self.active_latest(k).is_some() => Some(*package),
                        _ => None,
                    })
                {
                    return Err(MemberVetsPackage { member: id.clone(), package });
                }
                if let Mapping::DomainParameters { .. } = &tx.mapping {
                    self.check_schemes(&default_signing_schemes())?;
                }
            }
            Op::Replace => match &tx.mapping {
                Mapping::Hosting { party, threshold, hosts } => {
                    let Some((_, fp)) = party.split() else { return Err(BadPartyId { party: party.clone() }) };
                    if hosts.is_empty() { return Err(NoHosts { party: party.clone() }); }
                    if *threshold == 0 { return Err(ZeroThreshold { party: party.clone() }); }
                    let mut keys = Vec::new();
                    for host in hosts.keys() {
                        let Some(member_key) = self.member_key_latest(host) else {
                            return Err(UnknownMember { participant: host.clone() });
                        };
                        keys.push(member_key);
                    }
                    // K12, widened to a set: a local party's first hosting
                    // creates it, so one of its hosts holds the key its
                    // fingerprint names. An external party was created by its
                    // first key.
                    let first = !self.history.contains_key(&key);
                    if first && self.party_key_latest(party).is_none()
                        && !keys.iter().any(|k| k.as_ref().is_some_and(|k| crate::fingerprint(k) == fp))
                    {
                        return Err(FingerprintMismatch { party: party.clone() });
                    }
                    // H6: a party's hosts never grow. The last hosting it had,
                    // active or since removed, bounds every later one, so a
                    // host that left cannot come back without the contracts it
                    // missed.
                    let last = self.history.get(&key).into_iter().flatten().rev()
                        .find_map(|e| match (&e.tx.op, &e.tx.mapping) {
                            (Op::Replace, Mapping::Hosting { hosts: h, threshold: t, .. }) => Some((*t, h)),
                            _ => None,
                        });
                    if let Some((_, was)) = last
                        && let Some(added) = hosts.keys().find(|h| !was.contains_key(*h))
                    {
                        return Err(HostChanged { party: party.clone(), host: added.clone() });
                    }
                    // H5: no host submits for a party above threshold 1.
                    if *threshold > 1
                        && let Some((host, _)) = hosts.iter().find(|(_, p)| **p == Permission::Submission)
                    {
                        return Err(SubmissionAboveThresholdOne { party: party.clone(), host: host.clone() });
                    }
                    // H8: a threshold its confirming hosts can reach, unless
                    // the party is purely observing, or this transaction only
                    // removes or downgrades hosts of the active hosting (a
                    // host's right to leave).
                    let confirming = hosts.values().filter(|p| p.can_confirm()).count() as u32;
                    let only_shrinks = match self.active_latest(&key).map(|a| &a.mapping) {
                        Some(Mapping::Hosting { threshold: t, hosts: h, .. }) => *t == *threshold
                            && hosts.iter().all(|(host, p)| h.get(host).is_some_and(|was| p <= was)),
                        _ => false,
                    };
                    if confirming > 0 && *threshold > confirming && !only_shrinks {
                        return Err(ThresholdUnreachable { party: party.clone(),
                            threshold: *threshold, confirming });
                    }
                }
                Mapping::PartyKey { party, keys } => {
                    let Some((_, fp)) = party.split() else { return Err(BadPartyId { party: party.clone() }) };
                    // A4b: a set of at least one key, and a threshold it can meet.
                    if keys.keys.is_empty() { return Err(NoPartyKeys { party: party.clone() }); }
                    if keys.threshold == 0 || keys.threshold as usize > keys.keys.len() {
                        return Err(BadPartyThreshold { party: party.clone(), threshold: keys.threshold,
                            keys: keys.keys.len() as u32 });
                    }
                    let hosted = self.history.contains_key(&MappingKey::Hosting(party.clone()));
                    if hosted && self.party_key_latest(party).is_none() {
                        return Err(PartyKeyAfterHosting { party: party.clone() });
                    }
                    // K12: a party's first set, or one after its removal, holds the
                    // key its fingerprint names. A rotation keeps the id it had.
                    if self.party_key_latest(party).is_none()
                        && !keys.keys.iter().any(|k| crate::fingerprint(k) == fp)
                    {
                        return Err(FingerprintMismatch { party: party.clone() });
                    }
                    for k in &keys.keys { self.check_accepted(k)?; }
                }
                Mapping::VettedPackage { participant, module, package, version, source } => {
                    if *source == SourceId([0; 32]) {
                        return Err(MissingSource { package: *package });
                    }
                    if self.member_key_latest(participant).is_none() {
                        return Err(UnknownMember { participant: participant.clone() });
                    }
                    // A package's module and version are properties of its bytes, so every
                    // vetting of it by this participant, at any time, must agree on both. #315's
                    // R16 scopes the pin to the participant: since owners sign their vettings
                    // alone, a domain-wide pin would let any member that learns a package's hash
                    // vet it first under a wrong module or version and block every honest
                    // vetting of it. A wrong claim binds only its own participant, whose
                    // registry refuses to run the build as it (`module()` at load,
                    // `Interpreter::with_vetted` for the version).
                    for e in self.history.get(&key).into_iter().flatten() {
                        let Mapping::VettedPackage { module: m, version: v, .. } = &e.tx.mapping else { continue };
                        if m != module {
                            return Err(PackageModuleChanged { package: *package, module: m.clone() });
                        }
                        if v != version {
                            return Err(PackageVersionChanged { package: *package, version: v.clone() });
                        }
                    }
                    // U1: two active builds of one module never share a version.
                    let twin = self.vettings_of(participant).find_map(|(k, _)| match k {
                        MappingKey::VettedPackage(_, other) if other != package =>
                            match self.active_latest(k).map(|a| &a.mapping) {
                                Some(Mapping::VettedPackage { module: m, version: v, .. })
                                    if m == module && v == version => Some(*other),
                                _ => None,
                            },
                        _ => None,
                    });
                    if let Some(other) = twin {
                        return Err(DuplicateVersion { module: module.clone(), version: version.clone(), other });
                    }
                }
                Mapping::DomainParameters { ledger_time_tolerance_micros, reconciliation_interval_secs, signing_schemes } => {
                    if *ledger_time_tolerance_micros <= 0 {
                        return Err(BadTolerance { micros: *ledger_time_tolerance_micros });
                    }
                    if *reconciliation_interval_secs == 0
                        || *reconciliation_interval_secs > MAX_RECONCILIATION_INTERVAL_SECS {
                        return Err(BadReconciliationInterval);
                    }
                    self.check_schemes(signing_schemes)?;
                }
                Mapping::DomainKey { key: domain_key } => {
                    if let Some(member) = self.member_holding(domain_key) {
                        return Err(DomainKeyHeldByMember { member });
                    }
                    self.check_accepted(domain_key)?;
                }
                Mapping::Member { id, key: member_key } => {
                    let Some(k) = member_key else { return Err(MissingKey { member: id.clone() }) };
                    let holder = self.members_with_fingerprint(&crate::fingerprint(k))
                        .find(|(o, ok)| *o != id.as_str() && *ok == k).map(|(o, _)| o.to_string());
                    if let Some(holder) = holder {
                        return Err(DuplicateKey { member: id.clone(), holder });
                    }
                    self.check_accepted(k)?;
                }
            },
        }
        Ok(())
    }

    /// A3: a new key's scheme is one the domain accepts.
    fn check_accepted(&self, key: &PublicKey) -> Result<(), TopologyRejection> {
        if self.signing_schemes_latest().contains(&key.scheme()) { return Ok(()); }
        Err(TopologyRejection::UnacceptedScheme { scheme: key.scheme() })
    }

    /// A3: a change of the domain's schemes to `new` names at least one, brings back no
    /// retired scheme, and retires none an active member's key still uses. A party's own
    /// key does not hold a retirement back: its removal needs the party's consent, so one
    /// abandoned party could otherwise keep a scheme alive forever. The topology key's
    /// own scheme is `altcanton-validation`'s check, which holds that key.
    fn check_schemes(&self, new: &BTreeSet<SigningScheme>) -> Result<(), TopologyRejection> {
        use TopologyRejection::*;
        if new.is_empty() { return Err(NoSigningSchemes); }
        let old = self.signing_schemes_latest();
        let retired = self.retired_schemes();
        if let Some(scheme) = new.difference(&old).find(|s| retired.contains(s)) {
            return Err(RetiredScheme { scheme: *scheme });
        }
        for scheme in old.difference(new) {
            let user = self.member_entries().find_map(|(k, _)| match self.active_latest(k)?.mapping {
                Mapping::Member { ref id, key: Some(ref key) } if key.scheme() == *scheme => Some(id.clone()),
                _ => None,
            });
            if let Some(member) = user { return Err(SchemeInUse { scheme: *scheme, member }); }
        }
        Ok(())
    }

    /// The active member whose key is `key`, once every fold so far takes effect.
    fn member_holding(&self, key: &PublicKey) -> Option<String> {
        self.members_with_fingerprint(&crate::fingerprint(key)).find(|(_, mk)| *mk == key).map(|(id, _)| id.to_string())
    }

    /// The parties `member` hosts once every fold so far takes effect.
    fn hosted_latest(&self, member: &str) -> BTreeSet<PartyId> {
        self.by_host.get(member).into_iter().flatten()
            .filter(|party| self.active_latest(&MappingKey::Hosting((*party).clone()))
                .is_some_and(|tx| matches!(&tx.mapping, Mapping::Hosting { hosts, .. } if hosts.contains_key(member))))
            .cloned()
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

    /// #315 R8: a page of hosted parties is a key range, after a party and within a prefix, read
    /// as of a sequence, and a removed party is skipped.
    #[test]
    fn hosted_parties_page_by_id_within_a_prefix() {
        let p = |s: &str| PartyId(s.into());
        let mut t = Topology::from_pairs(["a1", "a2", "a3", "b1", "c1"].map(|n| (p(n), "x".to_string())));
        t.fold(5, TopologyTransaction { op: Op::Remove, serial: 2,
            mapping: Mapping::single_host(p("a2"), "x") }).unwrap();
        let names = |v: Vec<(PartyId, BTreeMap<String, Permission>)>| v.into_iter().map(|(p, _)| p.0).collect::<Vec<_>>();
        assert_eq!(names(t.hosted_parties(None, "", 0, 10)), ["a1", "a2", "a3", "b1", "c1"]);
        assert_eq!(names(t.hosted_parties(None, "", 6, 10)), ["a1", "a3", "b1", "c1"], "a2 removed from 6");
        assert_eq!(names(t.hosted_parties(None, "", 6, 2)), ["a1", "a3"]);
        assert_eq!(names(t.hosted_parties(Some(&p("a3")), "", 6, 10)), ["b1", "c1"]);
        assert_eq!(names(t.hosted_parties(None, "a", 0, 10)), ["a1", "a2", "a3"]);
        assert_eq!(names(t.hosted_parties(Some(&p("a1")), "a", 0, 10)), ["a2", "a3"]);
        // A cursor before the prefix starts at the prefix; one after it reads nothing.
        assert_eq!(names(t.hosted_parties(Some(&p("0")), "b", 0, 10)), ["b1"]);
        assert!(t.hosted_parties(Some(&p("z")), "b", 0, 10).is_empty());
        let (_, hosts) = &t.hosted_parties(None, "c", 0, 1)[0];
        assert_eq!(hosts, &BTreeMap::from([("x".to_string(), Permission::Submission)]));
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

    /// A party as the fold tests name it, `name::fingerprint` (K12), under the
    /// key that creates it: alice and dave are local, first hosted on p1 and p9;
    /// bob and carol are external, keyed 9 and 3. The empty name stays empty,
    /// for the empty-name tests.
    fn p(s: &str) -> PartyId {
        let creator = match s {
            "" => return PartyId(String::new()),
            "alice" => k("p1").unwrap(),
            "dave" => k("p9").unwrap(),
            "bob" => PublicKey::ed25519([9; 32]),
            "carol" => PublicKey::ed25519([3; 32]),
            other => panic!("no creator for {other}"),
        };
        PartyId::with_fingerprint(s, &creator)
    }

    /// A member keyed by its name, so two members never share a key.
    fn k(id: &str) -> Option<PublicKey> {
        let mut key = [0u8; 32];
        key[..id.len()].copy_from_slice(id.as_bytes());
        Some(PublicKey::ed25519(key))
    }

    fn member(serial: u32, id: &str, key: Option<PublicKey>) -> TopologyTransaction {
        TopologyTransaction { op: Op::Replace, serial, mapping: Mapping::Member { id: id.into(), key } }
    }

    fn hosting(serial: u32, party: &str, participant: &str) -> TopologyTransaction {
        TopologyTransaction { op: Op::Replace, serial,
            mapping: Mapping::single_host(p(party), participant) }
    }

    fn remove(tx: TopologyTransaction, serial: u32) -> TopologyTransaction {
        TopologyTransaction { op: Op::Remove, serial, ..tx }
    }

    /// A domain with member `p1` from sequence 3 and alice on it from 5.
    fn ledger() -> Topology {
        let mut t = Topology::genesis();
        t.fold(2, member(1, "p1", k("p1"))).unwrap();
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
        let mut t = Topology::genesis();
        t.fold(0, member(1, "p1", Some(PublicKey::ed25519([7; 32])))).unwrap();
        t.fold(3, member(1, "p2", Some(PublicKey::ed25519([8; 32])))).unwrap();
        assert!(t.members(0).is_empty());
        assert_eq!(t.members(1), BTreeMap::from([("p1".to_string(), Some(PublicKey::ed25519([7; 32])))]));
        assert_eq!(t.members(4).len(), 2);
    }

    /// Piece 5-2 judges a request at its own sequence, so a rotation answers
    /// the old key through its own sequence and the new one after it.
    #[test]
    fn member_key_reads_a_rotation_from_the_sequence_after_it() {
        let mut t = Topology::genesis();
        t.fold(0, member(1, "p1", Some(PublicKey::ed25519([7; 32])))).unwrap();
        t.fold(3, member(2, "p1", Some(PublicKey::ed25519([8; 32])))).unwrap();
        assert_eq!(t.member_key("p1", 0), None);
        assert_eq!(t.member_key("p1", 3), Some(PublicKey::ed25519([7; 32])));
        assert_eq!(t.member_key("p1", 4), Some(PublicKey::ed25519([8; 32])));
        assert_eq!(t.member_key("p2", 4), None);
        t.fold(5, remove(member(3, "p1", Some(PublicKey::ed25519([8; 32]))), 3)).unwrap();
        assert_eq!(t.member_key("p1", 6), None);
    }

    /// Issue #128: a rotation continues a membership, a removal ends it, and a readmission
    /// starts a new one, each from the sequence after its own.
    #[test]
    fn member_spans_follow_admission_rotation_removal_and_readmission() {
        let mut t = Topology::genesis_with_members([("mediator".to_string(), k("mediator"))]);
        t.fold(0, member(1, "p1", Some(PublicKey::ed25519([7; 32])))).unwrap();
        t.fold(3, member(2, "p1", Some(PublicKey::ed25519([8; 32])))).unwrap();
        t.fold(4, member(1, "p2", k("p2"))).unwrap();
        assert_eq!(t.member_spans(), BTreeMap::from([("mediator".to_string(), (0, None)),
            ("p1".to_string(), (1, None)), ("p2".to_string(), (5, None))]));
        t.fold(5, remove(member(3, "p1", Some(PublicKey::ed25519([8; 32]))), 3)).unwrap();
        assert_eq!(t.member_spans()["p1"], (1, Some(6)));
        t.fold(9, member(4, "p1", Some(PublicKey::ed25519([9; 32])))).unwrap();
        assert_eq!(t.member_spans()["p1"], (10, None));
    }

    #[test]
    fn with_member_keys_keys_every_member_and_nothing_else() {
        let t = Topology::parse("alice=p1,bob=p2").unwrap()
            .with_member_keys(|id| PublicKey::ed25519([id.len() as u8 + id.as_bytes()[1]; 32]));
        assert_eq!(t.member_key("p1", 0), Some(PublicKey::ed25519([b'1' + 2; 32])));
        assert_eq!(t.member_key("p2", 0), Some(PublicKey::ed25519([b'2' + 2; 32])));
        assert_eq!(t.hosts(&PartyId("bob".into()), 0), Some("p2"));
        assert_eq!(t.party_keys(&PartyId("bob".into()), 0), None);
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
        let _ = t.fold(5, hosting(1, "dave", "p9")).unwrap_err();
        assert_eq!(t.hosts(&p("dave"), 100), None);
        assert_eq!(t.head(), Some(4));
        // Dave's key is untouched, so serial 1 is still the one expected.
        t.fold(6, member(1, "p9", k("p9"))).unwrap();
        t.fold(6, hosting(1, "dave", "p9")).unwrap();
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
        t.fold(5, member(1, "p2", k("p2"))).unwrap();
        let moved = TopologyRejection::HostChanged { party: p("alice"), host: "p2".into() };
        assert_eq!(t.fold(6, hosting(2, "alice", "p2")), Err(moved.clone()));
        t.fold(6, remove(hosting(1, "alice", "p1"), 2)).unwrap();
        assert_eq!(t.fold(7, hosting(3, "alice", "p2")), Err(moved));
    }

    /// T5's second rule, and the refusal names the party.
    #[test]
    fn a_member_that_hosts_a_party_cannot_be_removed() {
        let mut t = ledger();
        assert_eq!(t.fold(5, remove(member(1, "p1", k("p1")), 2)),
            Err(TopologyRejection::MemberHostsParty { member: "p1".into(), party: p("alice") }));
        t.fold(5, remove(hosting(1, "alice", "p1"), 2)).unwrap();
        t.fold(6, remove(member(1, "p1", k("p1")), 2)).unwrap();
        assert!(t.members(7).is_empty());
    }

    #[test]
    fn a_removal_must_name_the_active_mapping() {
        let mut t = ledger();
        t.fold(5, member(1, "p2", k("p2"))).unwrap();
        assert_eq!(t.fold(6, remove(hosting(1, "alice", "p2"), 2)),
            Err(TopologyRejection::RemoveMismatch));
        assert_eq!(t.fold(6, remove(hosting(1, "bob", "p1"), 1)),
            Err(TopologyRejection::RemoveMismatch));
        t.fold(6, remove(hosting(1, "alice", "p1"), 2)).unwrap();
        assert_eq!(t.fold(7, remove(hosting(1, "alice", "p1"), 3)),
            Err(TopologyRejection::RemoveMismatch));
    }

    #[test]
    fn every_member_needs_a_key_and_no_key_is_shared() {
        let mut t = Topology::genesis();
        assert_eq!(t.fold(0, member(1, "p1", None)),
            Err(TopologyRejection::MissingKey { member: "p1".into() }));
        t.fold(0, member(1, "p1", Some(PublicKey::ed25519([1; 32])))).unwrap();
        assert_eq!(t.fold(1, member(1, "p2", Some(PublicKey::ed25519([1; 32])))),
            Err(TopologyRejection::DuplicateKey { member: "p2".into(), holder: "p1".into() }));
        // A member keeps its own key when it rotates to the same one.
        t.fold(1, member(2, "p1", Some(PublicKey::ed25519([1; 32])))).unwrap();
        // And a removed member's key is free again.
        t.fold(2, remove(member(1, "p1", Some(PublicKey::ed25519([1; 32]))), 3)).unwrap();
        t.fold(3, member(1, "p2", Some(PublicKey::ed25519([1; 32])))).unwrap();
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
        assert_eq!(t.fold(3, member(1, "p2", k("p2"))),
            Err(TopologyRejection::OutOfOrder { seq: 3, last: 4 }));
    }

    /// Genesis pairs hold from 0, and their participants are members, so a
    /// later hosting on one of them folds. Carol is external: a keyless member
    /// names no fingerprint, so no local party can be created on one (K12).
    #[test]
    fn from_pairs_admits_every_participant_it_names() {
        let mut t = topo();
        assert_eq!(t.hosts(&PartyId("alice".into()), 0), Some("participant-a"));
        assert_eq!(t.members(0).keys().cloned().collect::<Vec<_>>(),
            vec!["participant-a".to_string(), "participant-b".to_string()]);
        t.fold(0, party_key(1, "carol", 3)).unwrap();
        t.fold(0, hosting(1, "carol", "participant-b")).unwrap();
        assert_eq!(t.hosts(&p("carol"), 1), Some("participant-b"));
    }

    fn party_key(serial: u32, party: &str, key: u8) -> TopologyTransaction {
        TopologyTransaction { op: Op::Replace, serial, mapping: Mapping::PartyKey { party: p(party), keys: PartyKeys::single(PublicKey::ed25519([key; 32])) } }
    }

    fn consent(all: &[PublicKey], any: &[PublicKey]) -> Consent {
        Consent { all: all.iter().cloned().collect(),
            any: if any.is_empty() { Vec::new() } else { vec![any.iter().cloned().map(Quorum::one).collect()] } }
    }

    /// K4: a party with an active key is external from the sequence after its
    /// key, and a removed key leaves it local.
    #[test]
    fn a_party_key_takes_effect_from_the_sequence_after_its_own() {
        let mut t = ledger();
        t.fold(5, party_key(1, "bob", 9)).unwrap();
        assert_eq!(t.party_keys(&p("bob"), 5), None);
        assert_eq!(t.party_keys(&p("bob"), 6), Some(PartyKeys::single(PublicKey::ed25519([9; 32]))));
        t.fold(6, party_key(2, "bob", 8)).unwrap();
        assert_eq!(t.party_keys(&p("bob"), 7), Some(PartyKeys::single(PublicKey::ed25519([8; 32]))));
        t.fold(7, remove(party_key(2, "bob", 8), 3)).unwrap();
        assert_eq!(t.party_keys(&p("bob"), 8), None);
    }

    /// K6's last rule: a key precedes the party's first hosting. Alice is
    /// hosted, so she never gets a key, now or after her hosting is removed.
    /// The sabotage row for this rule reddens it.
    #[test]
    fn a_hosted_party_never_turns_external() {
        let mut t = ledger();
        let refused = Err(TopologyRejection::PartyKeyAfterHosting { party: p("alice") });
        assert_eq!(t.fold(5, party_key(1, "alice", 9)), refused);
        t.fold(5, remove(hosting(1, "alice", "p1"), 2)).unwrap();
        assert_eq!(t.fold(6, party_key(1, "alice", 9)), refused);
        // An external party rotates its key while hosted, but once removed it
        // cannot come back: that would turn it external again under its host.
        t.fold(6, party_key(1, "bob", 9)).unwrap();
        t.fold(7, hosting(1, "bob", "p1")).unwrap();
        t.fold(8, party_key(2, "bob", 8)).unwrap();
        t.fold(9, remove(party_key(2, "bob", 8), 3)).unwrap();
        assert_eq!(t.fold(10, party_key(4, "bob", 7)),
            Err(TopologyRejection::PartyKeyAfterHosting { party: p("bob") }));
    }

    #[test]
    fn a_party_key_for_an_empty_party_is_refused() {
        assert_eq!(ledger().fold(5, party_key(1, "", 9)), Err(TopologyRejection::EmptyName));
    }

    /// K7: a member consents to its admission, and to a rotation with both
    /// keys. Its removal needs the topology key alone.
    #[test]
    fn a_member_consents_with_its_new_key_and_its_old_one() {
        let t = ledger();
        assert_eq!(t.consent(&member(1, "p2", k("p2"))), Ok(consent(&[k("p2").unwrap()], &[])));
        assert_eq!(t.consent(&member(2, "p1", Some(PublicKey::ed25519([5; 32])))),
            Ok(consent(&[k("p1").unwrap(), PublicKey::ed25519([5; 32])], &[])));
        assert_eq!(t.consent(&member(2, "p1", k("p1"))), Ok(consent(&[k("p1").unwrap()], &[])));
        assert_eq!(t.consent(&remove(member(1, "p1", k("p1")), 2)), Ok(Consent::default()));
        assert_eq!(t.consent(&member(1, "p2", None)),
            Err(TopologyRejection::MissingKey { member: "p2".into() }));
    }

    /// K12: a local party's first hosting must be under the key its id names,
    /// an external party's first key must be that key, and an id that is not
    /// `name::fingerprint` is refused for either. A rotation keeps the id.
    #[test]
    fn a_partys_fingerprint_names_the_key_that_creates_it() {
        let mut t = ledger();
        t.fold(5, member(1, "p9", k("p9"))).unwrap();
        let host = |party: PartyId, participant: &str| TopologyTransaction { op: Op::Replace, serial: 1,
            mapping: Mapping::single_host(party, participant) };
        let keyed = |party: PartyId, key: u8| TopologyTransaction { op: Op::Replace, serial: 1,
            mapping: Mapping::PartyKey { party, keys: PartyKeys::single(PublicKey::ed25519([key; 32])) } };
        // Dave's id names p9's key, so p1 cannot create him, and p9 can.
        assert_eq!(t.fold(6, hosting(1, "dave", "p1")),
            Err(TopologyRejection::FingerprintMismatch { party: p("dave") }));
        t.fold(6, hosting(1, "dave", "p9")).unwrap();
        // Bob's id names key 9, so key 8 cannot create him, and key 9 can.
        assert_eq!(t.fold(7, party_key(1, "bob", 8)),
            Err(TopologyRejection::FingerprintMismatch { party: p("bob") }));
        t.fold(7, party_key(1, "bob", 9)).unwrap();
        // An external party is hosted wherever its key agrees: no member names it.
        t.fold(8, hosting(1, "bob", "p1")).unwrap();
        // A rotation is not a creation, so the new key need not match.
        t.fold(8, party_key(2, "bob", 8)).unwrap();
        // A local party's id is fixed at creation: once its host rotates its
        // key, the party is unhosted and hosted again under the id it had.
        t.fold(9, member(2, "p9", Some(PublicKey::ed25519([99; 32])))).unwrap();
        t.fold(9, remove(hosting(1, "dave", "p9"), 2)).unwrap();
        t.fold(9, hosting(3, "dave", "p9")).unwrap();
        // Plain names are refused on both mappings.
        for bad in [PartyId("erin".into()), PartyId(format!("a::b::{}", crate::fingerprint(&k("p1").unwrap())))] {
            assert_eq!(t.fold(10, host(bad.clone(), "p1")), Err(TopologyRejection::BadPartyId { party: bad.clone() }));
            assert_eq!(t.fold(10, keyed(bad.clone(), 9)), Err(TopologyRejection::BadPartyId { party: bad }));
        }
    }

    /// K7: hosting needs its participant, and an external party too; either
    /// may unhost alone.
    #[test]
    fn a_hosting_needs_its_participant_and_an_external_party() {
        let mut t = ledger();
        let p1 = k("p1").unwrap();
        assert_eq!(t.consent(&hosting(1, "bob", "p1")), Ok(consent(std::slice::from_ref(&p1), &[])));
        assert_eq!(t.consent(&remove(hosting(1, "alice", "p1"), 2)), Ok(consent(&[], std::slice::from_ref(&p1))));
        t.fold(5, party_key(1, "bob", 9)).unwrap();
        assert_eq!(t.consent(&hosting(1, "bob", "p1")), Ok(consent(&[p1.clone(), PublicKey::ed25519([9; 32])], &[])));
        t.fold(6, hosting(1, "bob", "p1")).unwrap();
        assert_eq!(t.consent(&remove(hosting(1, "bob", "p1"), 2)), Ok(consent(&[], &[p1.clone(), PublicKey::ed25519([9; 32])])));
        assert_eq!(t.consent(&hosting(1, "carol", "p9")),
            Err(TopologyRejection::UnknownMember { participant: "p9".into() }));
    }

    /// K6: the new key proves possession, and the current key must agree to a
    /// rotation and to its own removal.
    #[test]
    fn a_party_key_needs_the_new_key_and_the_current_one() {
        let mut t = ledger();
        assert_eq!(t.consent(&party_key(1, "bob", 9)), Ok(consent(&[PublicKey::ed25519([9; 32])], &[])));
        t.fold(5, party_key(1, "bob", 9)).unwrap();
        assert_eq!(t.consent(&party_key(2, "bob", 8)), Ok(consent(&[PublicKey::ed25519([9; 32]), PublicKey::ed25519([8; 32])], &[])));
        assert_eq!(t.consent(&remove(party_key(1, "bob", 9), 2)), Ok(consent(&[PublicKey::ed25519([9; 32])], &[])));
    }

    fn keyset(serial: u32, party: &str, threshold: u32, keys: &[u8]) -> TopologyTransaction {
        TopologyTransaction { op: Op::Replace, serial, mapping: Mapping::PartyKey { party: p(party),
            keys: PartyKeys { threshold, keys: keys.iter().map(|b| PublicKey::ed25519([*b; 32])).collect() } } }
    }

    /// A4b: a key set is never empty, and its threshold is between 1 and its size.
    #[test]
    fn a_party_key_set_needs_a_key_and_a_threshold_it_can_meet() {
        let mut t = ledger();
        assert_eq!(t.fold(5, keyset(1, "bob", 1, &[])), Err(TopologyRejection::NoPartyKeys { party: p("bob") }));
        assert_eq!(t.fold(5, keyset(1, "bob", 0, &[9, 8])),
            Err(TopologyRejection::BadPartyThreshold { party: p("bob"), threshold: 0, keys: 2 }));
        assert_eq!(t.fold(5, keyset(1, "bob", 3, &[9, 8])),
            Err(TopologyRejection::BadPartyThreshold { party: p("bob"), threshold: 3, keys: 2 }));
        // K12: the first set holds the key bob's id names, wherever it sorts.
        assert_eq!(t.fold(5, keyset(1, "bob", 1, &[7, 8])), Err(TopologyRejection::FingerprintMismatch { party: p("bob") }));
        t.fold(5, keyset(1, "bob", 2, &[8, 9])).unwrap();
        assert_eq!(t.party_keys(&p("bob"), 6).map(|k| k.threshold), Some(2));
        // A rotation may drop the key the id names: the id stays.
        t.fold(6, keyset(2, "bob", 1, &[7])).unwrap();
        assert_eq!(t.party_keys(&p("bob"), 7), Some(PartyKeys::single(PublicKey::ed25519([7; 32]))));
    }

    /// A4b: a rotation needs every new key and the current set's threshold. A hybrid,
    /// whose threshold is its size, needs all of its keys; one of two at threshold 1
    /// is a clause of its own.
    #[test]
    fn a_party_key_set_rotation_needs_its_threshold_and_every_new_key() {
        let key = |b: u8| PublicKey::ed25519([b; 32]);
        let mut t = ledger();
        assert_eq!(t.consent(&keyset(1, "bob", 2, &[8, 9])), Ok(consent(&[key(8), key(9)], &[])));
        t.fold(5, keyset(1, "bob", 2, &[8, 9])).unwrap();
        // Hybrid to one new key: both current keys, and the new one.
        assert_eq!(t.consent(&keyset(2, "bob", 1, &[7])), Ok(consent(&[key(7), key(8), key(9)], &[])));
        // Adding a key to the set: the kept keys sign as the current threshold, not as new keys.
        assert_eq!(t.consent(&keyset(2, "bob", 2, &[7, 8, 9])), Ok(consent(&[key(7), key(8), key(9)], &[])));
        t.fold(6, keyset(2, "bob", 1, &[8, 9])).unwrap();
        // At threshold 1 either key consents, so the clause is one quorum of both.
        let quorum = Quorum { threshold: 1, keys: BTreeSet::from([key(8), key(9)]) };
        assert_eq!(t.consent(&keyset(3, "bob", 1, &[8])),
            Ok(Consent { all: BTreeSet::new(), any: vec![BTreeSet::from([quorum.clone()])] }));
        assert_eq!(t.consent(&remove(keyset(3, "bob", 1, &[8, 9]), 3)),
            Ok(Consent { all: BTreeSet::new(), any: vec![BTreeSet::from([quorum.clone()])] }));
        assert!(quorum.met_by(|k| *k == key(9)));
        assert!(!quorum.met_by(|_| false));
        assert!(!Quorum { threshold: 2, keys: quorum.keys.clone() }.met_by(|k| *k == key(9)));
    }

    /// A4b, design §4.2: a local party's owner is the member that created it, by its
    /// **current** key, so the host rotates its key and still changes alice's hosting.
    /// Before A4b the owner was searched by fingerprint, and the rotation orphaned her.
    #[test]
    fn a_local_partys_owner_is_its_creators_current_key() {
        use Permission::{Confirmation as C, Submission as S};
        let mut t = three();
        // carol's fingerprint names p2, which sorts after p1, so the creator is found by
        // key, not by place.
        let carol = PartyId::with_fingerprint("carol", &key_of("p2"));
        let hosting = |serial, hosts: &[(&str, Permission)]| TopologyTransaction { op: Op::Replace, serial,
            mapping: Mapping::Hosting { party: carol.clone(), threshold: 1,
                hosts: hosts.iter().map(|(h, perm)| (h.to_string(), *perm)).collect() } };
        t.fold(4, hosting(1, &[("p1", C), ("p2", S)])).unwrap();
        assert_eq!(t.owner_member(&carol), Some("p2"));
        let rotated = PublicKey::ed25519([42; 32]);
        t.fold(5, member(2, "p2", Some(rotated.clone()))).unwrap();
        // Upgrading p1 needs the owner, now p2's rotated key, and p1.
        let upgrade = hosting(2, &[("p1", S), ("p2", S)]);
        assert_eq!(t.consent(&upgrade), Ok(consent(&[key_of("p1"), rotated.clone()], &[])));
        t.fold(6, upgrade).unwrap();
        // Unhosted and hosted again on its old hosts, carol keeps her owner.
        t.fold(7, remove(hosting(2, &[("p1", S), ("p2", S)]), 3)).unwrap();
        let again = hosting(4, &[("p2", S)]);
        assert_eq!(t.consent(&again), Ok(consent(&[rotated], &[])));
        t.fold(8, again).unwrap();
        assert_eq!(t.owner_member(&carol), Some("p2"));
        // An external party records no owner: its keys speak for it.
        t.fold(9, party_key(1, "bob", 9)).unwrap();
        t.fold(10, hosting_of("bob", "p1")).unwrap();
        assert_eq!(t.owner_member(&p("bob")), None);
    }

    fn hosting_of(party: &str, participant: &str) -> TopologyTransaction { hosting(1, party, participant) }

    /// A4b review: a removed creator orphans its parties for good. A member admitted
    /// later under the same id, with its own key, does not own them, so a leaked
    /// topology key cannot remove a host and re-admit its id to take its parties.
    #[test]
    fn a_removed_creator_leaves_its_parties_orphaned() {
        let mut t = ledger();
        t.fold(5, remove(hosting(1, "alice", "p1"), 2)).unwrap();
        t.fold(6, remove(member(1, "p1", k("p1")), 2)).unwrap();
        assert_eq!(t.owner_member(&p("alice")), None);
        let impostor = PublicKey::ed25519([66; 32]);
        t.fold(7, member(3, "p1", Some(impostor))).unwrap();
        assert_eq!(t.consent(&hosting(3, "alice", "p1")), Err(TopologyRejection::NoOwner { party: p("alice") }));
    }

    /// A4b review: a genesis party's creator is recorded once its members have keys,
    /// so its owner too survives the creator's rotation.
    #[test]
    fn a_genesis_partys_owner_survives_its_creators_rotation() {
        let keyed = |id: &str| k(id).unwrap();
        let alice = PartyId::with_fingerprint("alice", &keyed("p1"));
        let mut t = Topology::from_hostings([Mapping::Hosting { party: alice.clone(), threshold: 1, hosts: [
            ("p1".to_string(), Permission::Submission), ("p2".to_string(), Permission::Confirmation)].into() }])
            .with_member_keys(keyed);
        assert_eq!(t.owner_member(&alice), Some("p1"));
        let rotated = PublicKey::ed25519([42; 32]);
        t.fold(1, member(2, "p1", Some(rotated.clone()))).unwrap();
        let upgrade = TopologyTransaction { op: Op::Replace, serial: 2, mapping: Mapping::Hosting { party: alice,
            threshold: 1, hosts: [("p1".to_string(), Permission::Submission), ("p2".to_string(), Permission::Submission)].into() } };
        assert_eq!(t.consent(&upgrade), Ok(consent(&[keyed("p2"), rotated], &[])));
    }

    /// A genesis built from pairs holds keyless members, and nothing can be
    /// placed on one, because nothing can consent for it.
    #[test]
    fn a_keyless_genesis_member_cannot_consent() {
        assert_eq!(topo().consent(&hosting(1, "carol", "participant-b")),
            Err(TopologyRejection::UnkeyedMember { member: "participant-b".into() }));
    }

    // ---- Piece 6: several hosts, a threshold and permissions ----

    fn multi(serial: u32, party: &str, threshold: u32, hosts: &[(&str, Permission)]) -> TopologyTransaction {
        TopologyTransaction { op: Op::Replace, serial, mapping: Mapping::Hosting { party: p(party),
            threshold, hosts: hosts.iter().map(|(h, perm)| (h.to_string(), *perm)).collect() } }
    }

    /// p1 and p2 and p3 admitted with keys, and nothing hosted. alice's
    /// fingerprint names p1's key (`p`), so p1 is her owner.
    fn three() -> Topology {
        let mut t = Topology::genesis();
        t.fold(1, member(1, "p1", k("p1"))).unwrap();
        t.fold(2, member(1, "p2", k("p2"))).unwrap();
        t.fold(3, member(1, "p3", k("p3"))).unwrap();
        t
    }

    use Permission::{Confirmation as C, Observation as O, Submission as S};

    /// #315 R7's reference: `parties_with` and `members` as a scan of every mapping, the way they
    /// read before the indexes.
    fn scanned(t: &Topology, participant: &str, seq: u64, keep: impl Fn(Permission) -> bool) -> BTreeSet<PartyId> {
        t.history.keys().filter_map(|k| match t.active_at(k, seq)?.mapping {
            Mapping::Hosting { ref party, ref hosts, .. } if hosts.get(participant).is_some_and(|p| keep(*p)) =>
                Some(party.clone()),
            _ => None,
        }).collect()
    }

    /// #315 R7: the indexes answer exactly as a scan of the whole history, at every sequence,
    /// through a party's creation, a host's downgrade and departure, its removal and its
    /// re-creation, and for a genesis built without the fold. The sabotage rows that drop the
    /// index from the fold or from a genesis entry redden this.
    #[test]
    fn the_indexes_answer_as_a_scan_of_the_history() {
        let mut t = three();
        t.fold(4, multi(1, "alice", 1, &[("p1", S), ("p2", C), ("p3", O)])).unwrap();
        t.fold(6, multi(2, "alice", 1, &[("p1", S), ("p2", O)])).unwrap();
        t.fold(8, remove(multi(2, "alice", 1, &[("p1", S), ("p2", O)]), 3)).unwrap();
        t.fold(10, multi(4, "alice", 1, &[("p2", C)])).unwrap();
        t.fold(11, remove(member(1, "p3", k("p3")), 2)).unwrap();
        for seq in 0..13 {
            for m in ["p1", "p2", "p3"] {
                assert_eq!(t.parties_of(m, seq), scanned(&t, m, seq, |_| true), "{m} at {seq}");
                assert_eq!(t.confirming_parties_of(m, seq), scanned(&t, m, seq, Permission::can_confirm),
                    "{m} confirming at {seq}");
            }
            let members: BTreeSet<String> = t.history.keys().filter_map(|k| match t.active_at(k, seq)?.mapping {
                Mapping::Member { ref id, .. } => Some(id.clone()),
                _ => None,
            }).collect();
            assert_eq!(t.members(seq).into_keys().collect::<BTreeSet<_>>(), members, "members at {seq}");
        }
        // The answers the scan gives are the ones the history says.
        assert_eq!(t.parties_of("p3", 5), BTreeSet::from([p("alice")]));
        assert!(t.confirming_parties_of("p3", 5).is_empty());
        assert!(t.parties_of("p1", 11).is_empty() && t.parties_of("p2", 11) == BTreeSet::from([p("alice")]));
        assert!(!t.members(12).contains_key("p3"));
        // A genesis skips the fold, and is indexed all the same.
        let g = Topology::from_hostings([multi(1, "alice", 1, &[("p1", S), ("p2", O)]).mapping]);
        assert_eq!(g.parties_of("p2", 0), BTreeSet::from([p("alice")]));
        let g = Topology::from_pairs([(p("bob"), "q1".to_string())]).with_member_keys(|id| k(id).unwrap());
        assert_eq!(g.parties_of("q1", 0), BTreeSet::from([p("bob")]));
        assert_eq!(g.owner_latest(&p("bob")), None, "bob's fingerprint names no member key");
    }

    /// #315 R7: a key held by an active member is found through the fingerprint index, for the
    /// owner of a party no hosting recorded, and for `DuplicateKey`.
    #[test]
    fn a_member_is_found_by_its_keys_fingerprint() {
        let mut t = three();
        assert_eq!(t.fold(4, member(1, "p4", k("p2"))),
            Err(TopologyRejection::DuplicateKey { member: "p4".into(), holder: "p2".into() }));
        // A rotation frees the old key for another member, and the index follows the latest entry.
        t.fold(5, member(2, "p2", k("p5"))).unwrap();
        t.fold(6, member(1, "p4", k("p2"))).unwrap();
        assert_eq!(t.member_holding(&k("p2").unwrap()).as_deref(), Some("p4"));
        assert_eq!(t.member_holding(&k("p5").unwrap()).as_deref(), Some("p2"));
        let g = Topology::from_pairs([(p("alice"), "p1".to_string())]).with_member_keys(|id| k(id).unwrap());
        assert_eq!(g.member_holding(&k("p1").unwrap()).as_deref(), Some("p1"));
        // A chain domain's genesis admits its mediator under the topology key, without the fold.
        let mut g = Topology::genesis_with_members([("mediator".to_string(), k("p1"))]);
        assert_eq!(g.member_holding(&k("p1").unwrap()).as_deref(), Some("mediator"));
        assert_eq!(g.fold(1, member(1, "p2", k("p1"))),
            Err(TopologyRejection::DuplicateKey { member: "p2".into(), holder: "mediator".into() }));
    }

    #[test]
    fn hosts_of_reads_every_host_and_hosts_only_a_sole_one() {
        let mut t = three();
        t.fold(4, multi(1, "alice", 2, &[("p1", C), ("p2", C), ("p3", O)])).unwrap();
        let hosts = t.hosts_of(&p("alice"), 5).unwrap();
        assert_eq!(hosts.len(), 3);
        assert_eq!(hosts.get("p3"), Some(&O));
        assert_eq!(t.threshold_of(&p("alice"), 5), Some(2));
        // A party with several hosts has no sole host until 6-2 moves callers.
        assert_eq!(t.hosts(&p("alice"), 5), None);
        // Every host, observer included, holds the party.
        assert!(t.parties_of("p3", 5).contains(&p("alice")));
        assert!(t.parties_of("p1", 5).contains(&p("alice")));
    }

    #[test]
    fn a_hosting_needs_a_host_and_a_threshold() {
        let mut t = three();
        assert_eq!(t.fold(4, multi(1, "alice", 1, &[])), Err(TopologyRejection::NoHosts { party: p("alice") }));
        assert_eq!(t.fold(4, multi(1, "alice", 0, &[("p1", S)])),
            Err(TopologyRejection::ZeroThreshold { party: p("alice") }));
    }

    /// K12 widened: the first hosting of a local party names its owner.
    #[test]
    fn a_first_hosting_names_the_member_its_fingerprint_names() {
        let mut t = three();
        let bob_on_p1 = PartyId(format!("bob::{}", crate::fingerprint(&k("p1").unwrap())));
        let mut tx = multi(1, "alice", 1, &[("p2", C), ("p3", C)]);
        if let Mapping::Hosting { party, .. } = &mut tx.mapping { *party = bob_on_p1.clone(); }
        assert_eq!(t.fold(4, tx), Err(TopologyRejection::FingerprintMismatch { party: bob_on_p1 }));
        t.fold(4, multi(1, "alice", 1, &[("p1", S), ("p2", C)])).unwrap();
    }

    /// H6: the hosts named at creation bound every later hosting.
    #[test]
    fn a_partys_hosts_never_grow() {
        let mut t = three();
        t.fold(4, multi(1, "alice", 1, &[("p1", S), ("p2", C)])).unwrap();
        assert_eq!(t.fold(5, multi(2, "alice", 1, &[("p1", S), ("p2", C), ("p3", C)])),
            Err(TopologyRejection::HostChanged { party: p("alice"), host: "p3".into() }));
        // A host that left does not come back.
        t.fold(5, multi(2, "alice", 1, &[("p1", S)])).unwrap();
        assert_eq!(t.fold(6, multi(3, "alice", 1, &[("p1", S), ("p2", C)])),
            Err(TopologyRejection::HostChanged { party: p("alice"), host: "p2".into() }));
    }

    /// H5: above threshold 1, no host may submit.
    #[test]
    fn no_host_submits_above_threshold_one() {
        let mut t = three();
        assert_eq!(t.fold(4, multi(1, "alice", 2, &[("p1", S), ("p2", C)])),
            Err(TopologyRejection::SubmissionAboveThresholdOne { party: p("alice"), host: "p1".into() }));
    }

    /// H8: a threshold above the confirming hosts is refused, observers do not
    /// count, and a party of observers only is purely observing.
    #[test]
    fn a_threshold_must_be_reachable_by_confirming_hosts() {
        let mut t = three();
        assert_eq!(t.fold(4, multi(1, "alice", 2, &[("p1", C), ("p2", O)])),
            Err(TopologyRejection::ThresholdUnreachable { party: p("alice"), threshold: 2, confirming: 1 }));
        t.fold(4, multi(1, "alice", 2, &[("p1", O), ("p2", O)])).unwrap();
    }

    /// The boundary: `t` equal to the confirming hosts folds. The sabotage row
    /// flips `>` to `>=` in the fold's comparison, and this test reddens.
    #[test]
    fn a_threshold_equal_to_the_confirming_hosts_folds() {
        let mut t = three();
        t.fold(4, multi(1, "alice", 2, &[("p1", C), ("p2", C), ("p3", O)])).unwrap();
    }

    /// H8's second half: a removal or downgrade alone always folds, even when
    /// it leaves the threshold out of reach, and the same change with a
    /// threshold change added does not.
    #[test]
    fn a_host_may_always_leave() {
        let mut t = three();
        t.fold(4, multi(1, "alice", 2, &[("p1", C), ("p2", C), ("p3", C)])).unwrap();
        t.fold(5, multi(2, "alice", 2, &[("p1", C), ("p2", C)])).unwrap();
        t.fold(6, multi(3, "alice", 2, &[("p1", C), ("p2", O)])).unwrap();
        assert_eq!(t.fold(7, multi(4, "alice", 3, &[("p1", C), ("p2", O)])),
            Err(TopologyRejection::ThresholdUnreachable { party: p("alice"), threshold: 3, confirming: 1 }));
    }

    fn key_of(id: &str) -> PublicKey { k(id).unwrap() }

    /// H7, the first hosting: every host it names.
    #[test]
    fn a_first_hosting_needs_every_host() {
        let t = three();
        let c = t.consent(&multi(1, "alice", 1, &[("p1", S), ("p2", C)])).unwrap();
        assert_eq!(c.all, BTreeSet::from([key_of("p1"), key_of("p2")]));
        assert!(c.any.is_empty());
    }

    /// H7, each diff clause. The owner is p1, whose key alice's fingerprint
    /// names, even after p1 stops hosting her.
    #[test]
    fn a_hosting_change_needs_the_owner_and_the_hosts_it_touches() {
        let mut t = three();
        t.fold(4, multi(1, "alice", 1, &[("p1", S), ("p2", O), ("p3", C)])).unwrap();
        let owner = key_of("p1");
        // A threshold change: the owner.
        let c = t.consent(&multi(2, "alice", 2, &[("p1", C), ("p2", O), ("p3", C)])).unwrap();
        assert_eq!(c.all, BTreeSet::from([owner.clone()]));
        // ...and the downgrade of p1 in the same transaction is owner or p1.
        assert_eq!(c.any, vec![BTreeSet::from([Quorum::one(owner.clone())])]);
        // An upgrade: the owner and that host.
        let c = t.consent(&multi(2, "alice", 1, &[("p1", S), ("p2", C), ("p3", C)])).unwrap();
        assert_eq!(c.all, BTreeSet::from([owner.clone(), key_of("p2")]));
        // A removal: the owner or that host.
        let c = t.consent(&multi(2, "alice", 1, &[("p1", S), ("p2", O)])).unwrap();
        assert!(c.all.is_empty());
        assert_eq!(c.any, vec![BTreeSet::from([Quorum::one(owner.clone()), Quorum::one(key_of("p3"))])]);
        // No change at all: the owner, Canton's fallback.
        let c = t.consent(&multi(2, "alice", 1, &[("p1", S), ("p2", O), ("p3", C)])).unwrap();
        assert_eq!(c.all, BTreeSet::from([owner.clone()]));
    }

    /// `hosts` answers piece 3's shape only, so a sole observer or confirmer
    /// neither submits through check 0 nor settles a confirmation.
    #[test]
    fn hosts_answers_only_a_sole_host_that_submits_at_threshold_one() {
        let mut t = three();
        t.fold(4, multi(1, "alice", 1, &[("p1", S), ("p2", O)])).unwrap();
        t.fold(5, multi(2, "alice", 1, &[("p2", O)])).unwrap();
        assert_eq!(t.hosts(&p("alice"), 6), None, "a sole observer");
        let mut u = three();
        u.fold(4, multi(1, "alice", 1, &[("p1", C)])).unwrap();
        assert_eq!(u.hosts(&p("alice"), 5), None, "a sole confirmer");
        u.fold(5, multi(2, "alice", 1, &[("p1", S)])).unwrap();
        assert_eq!(u.hosts(&p("alice"), 6), Some("p1"), "piece 3's shape");
    }

    /// The review's case: a host left alone after the owner leaves cannot
    /// remove the party and re-create it on itself, with any permission.
    #[test]
    fn a_hosting_after_a_remove_needs_the_owner() {
        let mut t = three();
        t.fold(4, multi(1, "alice", 1, &[("p1", S), ("p2", C)])).unwrap();
        t.fold(5, multi(2, "alice", 1, &[("p2", C)])).unwrap();
        t.fold(6, remove(multi(3, "alice", 1, &[("p2", C)]), 3)).unwrap();
        let back = multi(4, "alice", 1, &[("p2", S)]);
        assert_eq!(t.consent(&back).unwrap().all, BTreeSet::from([key_of("p1"), key_of("p2")]));
    }

    /// H8's exemption covers only removals and downgrades: an upgrade that
    /// leaves the threshold unreachable is refused. The sabotage row that
    /// drops `p <= was` reddens this.
    #[test]
    fn an_upgrade_that_leaves_the_threshold_unreachable_is_refused() {
        let mut t = three();
        t.fold(4, multi(1, "alice", 3, &[("p1", C), ("p2", C), ("p3", C)])).unwrap();
        t.fold(5, multi(2, "alice", 3, &[("p1", C), ("p2", O), ("p3", O)])).unwrap();
        assert_eq!(t.fold(6, multi(3, "alice", 3, &[("p1", C), ("p2", C), ("p3", O)])),
            Err(TopologyRejection::ThresholdUnreachable { party: p("alice"), threshold: 3, confirming: 2 }));
    }

    /// An owner whose member is gone leaves the party frozen (H8): a change
    /// that needs it is refused with `NoOwner`.
    #[test]
    fn a_party_whose_owner_left_the_domain_has_no_owner() {
        let mut t = three();
        t.fold(4, multi(1, "alice", 1, &[("p1", C), ("p2", C)])).unwrap();
        t.fold(5, multi(2, "alice", 1, &[("p2", C)])).unwrap();
        t.fold(6, remove(member(2, "p1", k("p1")), 2)).unwrap();
        assert_eq!(t.consent(&multi(3, "alice", 2, &[("p2", C)])),
            Err(TopologyRejection::NoOwner { party: p("alice") }));
    }

    /// Piece 6: an observer is a host for `parties_of` and not for
    /// `confirming_parties_of`, and only a submitting host, or any host of an
    /// external party, may submit.
    #[test]
    fn who_hosts_who_confirms_and_who_submits() {
        let mut t = three();
        t.fold(4, multi(1, "alice", 1, &[("p1", S), ("p2", C), ("p3", O)])).unwrap();
        for (host, confirms, submits) in [("p1", true, true), ("p2", true, false), ("p3", false, false)] {
            assert!(t.parties_of(host, 5).contains(&p("alice")), "{host} hosts");
            assert_eq!(t.confirming_parties_of(host, 5).contains(&p("alice")), confirms, "{host}");
            assert_eq!(t.may_submit(&p("alice"), host, 5), submits, "{host}");
        }
        assert!(!t.may_submit(&p("alice"), "p9", 5));
    }

    /// Removing the mapping: the owner, or a sole host.
    #[test]
    fn removing_a_hosting_needs_the_owner_or_a_sole_host() {
        let mut t = three();
        t.fold(4, multi(1, "alice", 1, &[("p1", S), ("p2", C)])).unwrap();
        let mut rm = multi(2, "alice", 1, &[("p1", S), ("p2", C)]);
        rm.op = Op::Remove;
        assert_eq!(t.consent(&rm).unwrap().any, vec![BTreeSet::from([Quorum::one(key_of("p1"))])]);
    }

    fn vet(serial: u32, participant: &str, module: &str, b: u8) -> TopologyTransaction {
        TopologyTransaction { op: Op::Replace, serial, mapping: Mapping::VettedPackage {
            participant: participant.into(), module: module.into(), package: PackageId([b; 32]),
            version: Version::parse(&format!("1.{b}.0")).unwrap(), source: SourceId([b ^ 0x80; 32]) } }
    }

    /// O-Q5: a vetting names the source it was rebuilt from, and the fold refuses one that names
    /// none. A removal must name the active one's source, as it must every other field.
    #[test]
    fn a_vetting_without_a_source_is_refused() {
        let mut t = ledger();
        let mut v = vet(1, "p1", "token", 1);
        if let Mapping::VettedPackage { source, .. } = &mut v.mapping { *source = SourceId([0; 32]); }
        assert_eq!(t.fold(6, v), Err(TopologyRejection::MissingSource { package: PackageId([1; 32]) }));
        t.fold(6, vet(1, "p1", "token", 1)).unwrap();
        let mut other = remove(vet(1, "p1", "token", 1), 2);
        if let Mapping::VettedPackage { source, .. } = &mut other.mapping { *source = SourceId([9; 32]); }
        assert_eq!(t.fold(7, other), Err(TopologyRejection::RemoveMismatch));
        t.fold(7, remove(vet(1, "p1", "token", 1), 2)).unwrap();
    }

    /// C5: a vetting takes effect from the sequence after its own, as every
    /// mapping does, and a removal ends it the same way.
    #[test]
    fn a_vetting_takes_effect_from_the_sequence_after_its_own() {
        let mut t = ledger();
        t.fold(6, vet(1, "p1", "token", 1)).unwrap();
        assert!(!t.vets("p1", "token", &PackageId([1; 32]), 6));
        assert!(t.vets("p1", "token", &PackageId([1; 32]), 7));
        assert!(t.vetted_modules("p1", 6).is_empty());
        assert_eq!(t.vetted_modules("p1", 7), BTreeMap::from([("token".to_string(), PackageId([1; 32]))]));
        assert!(!t.vets("p2", "token", &PackageId([1; 32]), 7), "a vetting is the one participant's");
        t.fold(8, remove(vet(1, "p1", "token", 1), 2)).unwrap();
        assert!(t.vets("p1", "token", &PackageId([1; 32]), 8));
        assert!(!t.vets("p1", "token", &PackageId([1; 32]), 9));
        assert!(t.vetted_modules("p1", 9).is_empty());
    }

    /// C4(b): a participant may vet two builds of one module. Both run, and its
    /// new creates use the newer, even when both land at one sequence.
    #[test]
    fn a_new_create_uses_the_build_vetted_last() {
        let mut t = ledger();
        t.fold(6, vet(1, "p1", "token", 2)).unwrap();
        t.fold(6, vet(1, "p1", "token", 1)).unwrap();
        t.fold(6, vet(1, "p1", "iou", 5)).unwrap();
        assert!(t.vets("p1", "token", &PackageId([1; 32]), 7) && t.vets("p1", "token", &PackageId([2; 32]), 7));
        assert_eq!(t.vetted_modules("p1", 7), BTreeMap::from([
            ("iou".to_string(), PackageId([5; 32])), ("token".to_string(), PackageId([1; 32]))]));
        t.fold(9, vet(1, "p1", "token", 3)).unwrap();
        assert_eq!(t.vetted_modules("p1", 9)["token"], PackageId([1; 32]), "not before it takes effect");
        assert_eq!(t.vetted_modules("p1", 10)["token"], PackageId([3; 32]));
        // Unvetting the newest falls back to the one before it.
        t.fold(11, remove(vet(1, "p1", "token", 3), 2)).unwrap();
        assert_eq!(t.vetted_modules("p1", 12)["token"], PackageId([1; 32]));
    }

    /// A package's module is a property of its bytes, so re-vetting one package
    /// under another module is refused, even after the first was removed.
    #[test]
    fn a_package_never_changes_module() {
        let mut t = ledger();
        t.fold(6, vet(1, "p1", "token", 1)).unwrap();
        assert_eq!(t.fold(7, vet(2, "p1", "iou", 1)),
            Err(TopologyRejection::PackageModuleChanged { package: PackageId([1; 32]), module: "token".into() }));
        t.fold(8, remove(vet(1, "p1", "token", 1), 2)).unwrap();
        assert_eq!(t.fold(9, vet(3, "p1", "iou", 1)),
            Err(TopologyRejection::PackageModuleChanged { package: PackageId([1; 32]), module: "token".into() }));
        t.fold(10, vet(3, "p1", "token", 1)).unwrap();
    }

    fn at(mut tx: TopologyTransaction, v: &str) -> TopologyTransaction {
        if let Mapping::VettedPackage { version, .. } = &mut tx.mapping { *version = Version::parse(v).unwrap(); }
        tx
    }

    /// U1: two active builds of one module, on one participant, never share a version. Another
    /// participant, another module, or a removed build does not count.
    #[test]
    fn two_active_builds_of_a_module_never_share_a_version() {
        let mut t = ledger();
        t.fold(5, member(1, "p2", k("p2"))).unwrap();
        t.fold(6, at(vet(1, "p1", "token", 1), "1.0.0")).unwrap();
        assert_eq!(t.fold(7, at(vet(1, "p1", "token", 2), "1.0.0")),
            Err(TopologyRejection::DuplicateVersion { module: "token".into(),
                version: Version::parse("1.0.0").unwrap(), other: PackageId([1; 32]) }));
        t.fold(7, at(vet(1, "p2", "token", 2), "1.0.0")).unwrap();
        t.fold(7, at(vet(1, "p1", "iou", 3), "1.0.0")).unwrap();
        t.fold(7, at(vet(1, "p1", "token", 4), "1.1.0")).unwrap();
        t.fold(8, remove(at(vet(1, "p1", "token", 1), "1.0.0"), 2)).unwrap();
        t.fold(9, at(vet(1, "p1", "token", 2), "1.0.0")).unwrap();
    }

    /// A package's version is a property of its bytes, so re-vetting one at another version is
    /// refused, even after the first was removed.
    #[test]
    fn a_package_s_version_never_changes() {
        let mut t = ledger();
        t.fold(6, at(vet(1, "p1", "token", 1), "1.0.0")).unwrap();
        t.fold(7, remove(at(vet(1, "p1", "token", 1), "1.0.0"), 2)).unwrap();
        assert_eq!(t.fold(8, at(vet(3, "p1", "token", 1), "1.0.1")),
            Err(TopologyRejection::PackageVersionChanged { package: PackageId([1; 32]),
                version: Version::parse("1.0.0").unwrap() }));
        t.fold(8, at(vet(3, "p1", "token", 1), "1.0.0")).unwrap();
    }

    /// #315 R16: the pin is each participant's own. A member that vets a package first under a
    /// wrong module and version binds only itself: another participant still vets the package
    /// as it is, and is then pinned to that.
    #[test]
    fn one_members_wrong_vetting_does_not_block_another() {
        let mut t = ledger();
        t.fold(5, member(1, "p2", k("p2"))).unwrap();
        t.fold(6, at(vet(1, "p2", "iou", 1), "9.0.0")).unwrap();
        t.fold(7, at(vet(1, "p1", "token", 1), "1.0.0")).unwrap();
        assert!(t.vets("p1", "token", &PackageId([1; 32]), 8));
        assert!(t.vets("p2", "iou", &PackageId([1; 32]), 8));
        // Each participant's versions are its own claims.
        assert_eq!(t.package_versions("p1", 8)[&PackageId([1; 32])], Version::parse("1.0.0").unwrap());
        assert_eq!(t.package_versions("p2", 8)[&PackageId([1; 32])], Version::parse("9.0.0").unwrap());
        // And each is still pinned to its own.
        assert_eq!(t.fold(8, at(vet(2, "p2", "token", 1), "9.0.0")),
            Err(TopologyRejection::PackageModuleChanged { package: PackageId([1; 32]), module: "iou".into() }));
        t.fold(8, remove(at(vet(1, "p1", "token", 1), "1.0.0"), 2)).unwrap();
        assert_eq!(t.fold(9, at(vet(3, "p1", "token", 1), "2.0.0")),
            Err(TopologyRejection::PackageVersionChanged { package: PackageId([1; 32]),
                version: Version::parse("1.0.0").unwrap() }));
    }

    /// A vetting names an active member and a module.
    #[test]
    fn a_vetting_needs_a_member_and_a_module() {
        let mut t = ledger();
        assert_eq!(t.fold(6, vet(1, "p9", "token", 1)),
            Err(TopologyRejection::UnknownMember { participant: "p9".into() }));
        assert_eq!(t.fold(6, vet(1, "p1", "", 1)), Err(TopologyRejection::EmptyName));
        assert_eq!(t.fold(6, vet(1, "", "token", 1)), Err(TopologyRejection::EmptyName));
    }

    /// Only the participant says what it runs: its key signs a vetting and an
    /// unvetting both.
    #[test]
    fn a_vetting_and_an_unvetting_need_the_participant() {
        let mut t = ledger();
        let p1 = k("p1").unwrap();
        assert_eq!(t.consent(&vet(1, "p1", "token", 1)), Ok(consent(std::slice::from_ref(&p1), &[])));
        t.fold(6, vet(1, "p1", "token", 1)).unwrap();
        assert_eq!(t.consent(&remove(vet(1, "p1", "token", 1), 2)), Ok(consent(std::slice::from_ref(&p1), &[])));
        assert_eq!(t.consent(&vet(1, "p9", "token", 1)),
            Err(TopologyRejection::UnknownMember { participant: "p9".into() }));
    }

    /// `with_vetting` is a genesis vetting, in effect from sequence 0.
    #[test]
    fn with_vetting_vets_from_genesis() {
        let t = topo().with_vetting("participant-a", "token", PackageId([4; 32]),
            Version::parse("1.0.0").unwrap(), SourceId([5; 32]));
        assert!(t.vets("participant-a", "token", &PackageId([4; 32]), 0));
        assert_eq!(t.vetted_modules("participant-a", 0)["token"], PackageId([4; 32]));
    }

    /// A package counts as vetted only under the module it was vetted as.
    #[test]
    fn a_vetting_counts_only_for_its_own_module() {
        let mut t = ledger();
        t.fold(6, vet(1, "p1", "iou", 1)).unwrap();
        assert!(t.vets("p1", "iou", &PackageId([1; 32]), 7));
        assert!(!t.vets("p1", "token", &PackageId([1; 32]), 7));
    }

    /// A member that still vets a package cannot be removed, as one that hosts a party
    /// cannot: its vettings would outlive the key that alone can remove them.
    #[test]
    fn a_member_that_vets_a_package_cannot_be_removed() {
        let mut t = Topology::genesis();
        t.fold(2, member(1, "p1", k("p1"))).unwrap();
        t.fold(3, vet(1, "p1", "token", 1)).unwrap();
        assert_eq!(t.fold(4, remove(member(1, "p1", k("p1")), 2)),
            Err(TopologyRejection::MemberVetsPackage { member: "p1".into(), package: PackageId([1; 32]) }));
        t.fold(4, remove(vet(1, "p1", "token", 1), 2)).unwrap();
        t.fold(5, remove(member(1, "p1", k("p1")), 2)).unwrap();
        assert!(t.members(6).is_empty());
    }

    fn params(serial: u32, micros: i64) -> TopologyTransaction {
        TopologyTransaction { op: Op::Replace, serial,
            mapping: Mapping::DomainParameters { ledger_time_tolerance_micros: micros,
                reconciliation_interval_secs: DEFAULT_RECONCILIATION_INTERVAL_SECS,
                signing_schemes: default_signing_schemes() } }
    }

    fn interval(serial: u32, secs: u64) -> TopologyTransaction {
        TopologyTransaction { op: Op::Replace, serial,
            mapping: Mapping::DomainParameters { ledger_time_tolerance_micros: DEFAULT_LEDGER_TIME_TOLERANCE_MICROS,
                reconciliation_interval_secs: secs, signing_schemes: default_signing_schemes() } }
    }

    fn schemes(serial: u32, set: &[SigningScheme]) -> TopologyTransaction {
        TopologyTransaction { op: Op::Replace, serial,
            mapping: Mapping::DomainParameters { ledger_time_tolerance_micros: DEFAULT_LEDGER_TIME_TOLERANCE_MICROS,
                reconciliation_interval_secs: DEFAULT_RECONCILIATION_INTERVAL_SECS,
                signing_schemes: set.iter().copied().collect() } }
    }

    fn ml_dsa(seed: u8) -> PublicKey {
        PublicKey::new(SigningScheme::MlDsa65, vec![seed; SigningScheme::MlDsa65.key_len()]).unwrap()
    }

    /// The crypto agility design, A3: Ed25519 alone until a `DomainParameters` names the
    /// set, and each check reads the set as of its own sequence.
    /// #285 stage B: a genesis topology key must be of a scheme the domain accepts before
    /// any `DomainParameters`, which is Ed25519.
    #[test]
    fn a_genesis_topology_key_is_one_the_domain_accepts_at_genesis() {
        check_genesis_key(&PublicKey::ed25519([7; 32])).unwrap();
        let ml = PublicKey::new(SigningScheme::MlDsa65, vec![7; SigningScheme::MlDsa65.key_len()]).unwrap();
        let e = check_genesis_key(&ml).unwrap_err();
        assert!(e.contains("ml-dsa-65") && e.contains("ed25519"), "{e}");
    }

    #[test]
    fn the_signing_schemes_are_ed25519_until_a_domain_parameters_names_them() {
        use SigningScheme::*;
        let mut t = Topology::genesis();
        assert_eq!(t.signing_schemes(0), BTreeSet::from([Ed25519]));
        t.fold(4, schemes(1, &[Ed25519, MlDsa65])).unwrap();
        assert!(!t.accepts(MlDsa65, 4), "a set takes effect from the sequence after its own");
        assert!(t.accepts(MlDsa65, 5));
        t.fold(6, schemes(2, &[MlDsa65])).unwrap();
        assert!(t.accepts(Ed25519, 6));
        assert!(!t.accepts(Ed25519, 7));
        assert!(t.accepts(Ed25519, 5), "an earlier request is judged by its own sequence");
    }

    /// A3, acceptance criterion 3's fold half: a key of a scheme the domain does not accept,
    /// an empty set, removing a scheme an active member key uses, and re-adding a retired
    /// scheme, by a replace or by removing the parameters, are each refused.
    #[test]
    fn the_fold_guards_the_domains_signing_schemes() {
        use SigningScheme::*;
        use TopologyRejection::*;
        let mut t = Topology::genesis();
        assert_eq!(t.fold(2, member(1, "p2", Some(ml_dsa(2)))), Err(UnacceptedScheme { scheme: MlDsa65 }));
        assert_eq!(t.fold(2, schemes(1, &[])), Err(NoSigningSchemes));
        t.fold(2, member(1, "p1", k("p1"))).unwrap();
        t.fold(3, schemes(1, &[Ed25519, MlDsa65])).unwrap();
        t.fold(4, member(1, "p2", Some(ml_dsa(2)))).unwrap();
        // An external party's first key, of the newly accepted scheme.
        let erin = PartyId::with_fingerprint("erin", &ml_dsa(5));
        t.fold(5, TopologyTransaction { op: Op::Replace, serial: 1,
            mapping: Mapping::PartyKey { party: erin.clone(), keys: PartyKeys::single(ml_dsa(5)) } }).unwrap();
        assert_eq!(t.fold(6, schemes(2, &[MlDsa65])), Err(SchemeInUse { scheme: Ed25519, member: "p1".into() }));
        t.fold(6, member(2, "p1", Some(ml_dsa(1)))).unwrap();
        // bob, external under Ed25519, does not hold the retirement back.
        t.fold(7, party_key(1, "bob", 9)).unwrap();
        t.fold(8, schemes(2, &[MlDsa65])).unwrap();
        assert_eq!(t.fold(9, member(1, "p3", k("p3"))), Err(UnacceptedScheme { scheme: Ed25519 }));
        assert_eq!(t.fold(9, party_key(2, "bob", 8)), Err(UnacceptedScheme { scheme: Ed25519 }));
        assert_eq!(t.fold(9, schemes(3, &[Ed25519, MlDsa65])), Err(RetiredScheme { scheme: Ed25519 }));
        assert_eq!(t.fold(9, remove(schemes(2, &[MlDsa65]), 3)), Err(RetiredScheme { scheme: Ed25519 }),
            "removing the parameters would bring back the default, Ed25519");
        assert_eq!(t.fold(9, schemes(3, &[])), Err(NoSigningSchemes));
        t.fold(9, schemes(3, &[MlDsa65])).unwrap();
    }

    /// A3: in one batch, the fold reads what came before in it. A retirement then a key
    /// of the retired scheme refuses the key; the key then the retirement refuses the
    /// retirement.
    #[test]
    fn a_retirement_and_a_key_in_one_batch_are_judged_in_order() {
        use SigningScheme::*;
        let start = || {
            let mut t = Topology::genesis();
            t.fold(2, schemes(1, &[Ed25519, MlDsa65])).unwrap();
            t.fold(3, member(1, "p2", Some(ml_dsa(2)))).unwrap();
            t
        };
        let mut t = start();
        t.fold(4, schemes(2, &[MlDsa65])).unwrap();
        assert_eq!(t.fold(4, member(1, "p1", k("p1"))), Err(TopologyRejection::UnacceptedScheme { scheme: Ed25519 }));
        let mut t = start();
        t.fold(4, member(1, "p1", k("p1"))).unwrap();
        assert_eq!(t.fold(4, schemes(2, &[MlDsa65])),
            Err(TopologyRejection::SchemeInUse { scheme: Ed25519, member: "p1".into() }));
    }

    /// A3: a scheme retired by the default's own replacement counts as retired too.
    #[test]
    fn a_scheme_the_first_parameters_leave_out_is_retired() {
        use SigningScheme::*;
        let mut t = Topology::genesis();
        t.fold(2, schemes(1, &[MlDsa65])).unwrap();
        assert_eq!(t.fold(3, schemes(2, &[MlDsa65, Ed25519])),
            Err(TopologyRejection::RetiredScheme { scheme: Ed25519 }));
    }

    /// A1: 60 s until a `DomainParameters` takes effect, from the sequence after its own, and a
    /// zero interval is refused. One second is the boundary.
    #[test]
    fn the_reconciliation_interval_is_sixty_seconds_until_a_domain_parameters_sets_it() {
        let mut t = ledger();
        assert_eq!(t.reconciliation_interval(0), 60);
        assert_eq!(t.fold(6, interval(1, 0)), Err(TopologyRejection::BadReconciliationInterval));
        assert_eq!(t.fold(6, interval(1, MAX_RECONCILIATION_INTERVAL_SECS + 1)),
            Err(TopologyRejection::BadReconciliationInterval));
        t.fold(6, interval(1, 1)).unwrap();
        assert_eq!(t.reconciliation_interval(6), 60);
        assert_eq!(t.reconciliation_interval(7), 1);
        t.fold(8, interval(2, MAX_RECONCILIATION_INTERVAL_SECS)).unwrap();
        assert_eq!(t.reconciliation_interval(9), MAX_RECONCILIATION_INTERVAL_SECS);
        assert_eq!(t.ledger_time_tolerance(7), DEFAULT_LEDGER_TIME_TOLERANCE_MICROS);
    }

    /// L7: 60 s until a `DomainParameters` takes effect, from the sequence after
    /// its own, and again once it is removed.
    #[test]
    fn the_tolerance_is_sixty_seconds_until_a_domain_parameters_takes_effect() {
        let mut t = ledger();
        assert_eq!(t.ledger_time_tolerance(0), DEFAULT_LEDGER_TIME_TOLERANCE_MICROS);
        assert_eq!(DEFAULT_LEDGER_TIME_TOLERANCE_MICROS, 60_000_000);
        t.fold(6, params(1, 5_000_000)).unwrap();
        assert_eq!(t.ledger_time_tolerance(6), 60_000_000);
        assert_eq!(t.ledger_time_tolerance(7), 5_000_000);
        t.fold(8, params(2, 9_000_000)).unwrap();
        assert_eq!(t.ledger_time_tolerance(8), 5_000_000, "a request is judged as of its own sequence");
        assert_eq!(t.ledger_time_tolerance(9), 9_000_000);
        t.fold(10, remove(params(2, 9_000_000), 3)).unwrap();
        assert_eq!(t.ledger_time_tolerance(11), 60_000_000);
    }

    /// A tolerance must be positive. One microsecond is the boundary.
    #[test]
    fn a_tolerance_that_is_not_positive_is_refused() {
        let mut t = ledger();
        assert_eq!(t.fold(6, params(1, 0)), Err(TopologyRejection::BadTolerance { micros: 0 }));
        assert_eq!(t.fold(6, params(1, -1)), Err(TopologyRejection::BadTolerance { micros: -1 }));
        t.fold(6, params(1, 1)).unwrap();
        assert_eq!(t.ledger_time_tolerance(7), 1);
    }

    /// The domain's parameters are the topology key's alone: no member co-signs.
    #[test]
    fn domain_parameters_need_no_consent_beyond_the_topology_key() {
        let mut t = ledger();
        assert_eq!(t.consent(&params(1, 5)), Ok(consent(&[], &[])));
        t.fold(6, params(1, 5)).unwrap();
        assert_eq!(t.consent(&remove(params(1, 5), 2)), Ok(consent(&[], &[])));
    }

    fn domain_key(serial: u32, key: PublicKey) -> TopologyTransaction {
        TopologyTransaction { op: Op::Replace, serial, mapping: Mapping::DomainKey { key } }
    }

    /// #306 A4a: the genesis key holds until a `DomainKey` takes effect, from the sequence
    /// after its own, and each check reads the key in force at its own sequence.
    #[test]
    fn the_topology_key_is_the_genesis_key_until_a_rotation_takes_effect() {
        let genesis = k("topology-0").unwrap();
        let (one, two) = (k("topology-1").unwrap(), k("topology-2").unwrap());
        let mut t = ledger();
        assert_eq!(t.topology_key(&genesis, 9), genesis);
        assert_eq!(t.topology_key_latest(&genesis), genesis);
        t.fold(6, domain_key(1, one.clone())).unwrap();
        assert_eq!(t.topology_key(&genesis, 6), genesis, "a rotation takes effect from the sequence after its own");
        assert_eq!(t.topology_key(&genesis, 7), one);
        assert_eq!(t.topology_key_latest(&genesis), one);
        t.fold(8, domain_key(2, two.clone())).unwrap();
        assert_eq!(t.topology_key(&genesis, 8), one, "an earlier request is judged by its own sequence");
        assert_eq!(t.topology_key(&genesis, 9), two);
    }

    /// A4a: the new key co-signs its rotation, and only it: the key in force signs the
    /// transaction itself.
    #[test]
    fn a_rotation_needs_the_new_keys_consent() {
        let t = ledger();
        let next = k("topology-1").unwrap();
        assert_eq!(t.consent(&domain_key(1, next.clone())), Ok(consent(&[next], &[])));
    }

    /// A4a: a topology key is never removed, never a member's key, and of a scheme the
    /// domain accepts.
    #[test]
    fn the_fold_guards_the_topology_key() {
        let mut t = ledger();
        assert_eq!(t.fold(6, domain_key(1, k("p1").unwrap())),
            Err(TopologyRejection::DomainKeyHeldByMember { member: "p1".into() }));
        assert_eq!(t.fold(6, domain_key(1, ml_dsa(5))),
            Err(TopologyRejection::UnacceptedScheme { scheme: SigningScheme::MlDsa65 }));
        let next = k("topology-1").unwrap();
        t.fold(6, domain_key(1, next.clone())).unwrap();
        assert_eq!(t.fold(8, remove(domain_key(1, next.clone()), 2)), Err(TopologyRejection::DomainKeyRemoved));
        assert_eq!(t.topology_key(&k("topology-0").unwrap(), 9), next, "a refused removal changes nothing");
        // The scheme check lets an accepted scheme in once the domain names it.
        t.fold(8, schemes(1, &[SigningScheme::Ed25519, SigningScheme::MlDsa65])).unwrap();
        t.fold(9, domain_key(2, ml_dsa(5))).unwrap();
        assert_eq!(t.topology_key(&next, 10), ml_dsa(5));
    }
}
