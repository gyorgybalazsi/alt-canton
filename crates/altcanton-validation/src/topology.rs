//! Piece 3's wire-facing half of a topology transaction: the bytes its domain's
//! topology key signs, the signature check, and the two checks that need the
//! envelope before `Topology::fold` runs the rest (the topology ledger design,
//! section 4).
//!
//! **The domain is signed** (T3, and section 4's fourth bullet), so a
//! transaction signed for one domain fails the signature on every other. That
//! is Canton's reason for binding a trust certificate to its synchronizer.
//! **The key signs a hash**, `H(TOPOLOGY_DS ‖ body)`, so the separator is part
//! of what is signed and joins the others in `hash.rs`.
//!
//! **Piece 5 adds consent** (K7 and K8): the keys a mapping names co-sign the
//! same hash, and the co-signatures present must be exactly the ones the state
//! asks for. The topology key's own signature still runs first, and still
//! through `verify`, so piece 3's stored signatures stay valid; every
//! co-signature verifies through `verify_strict`.

use crate::hash::{hash_with, Hash, TOPOLOGY_DS};
use altcanton_model::canon::{put_bool, put_str, put_u32};
use altcanton_model::topology::{Mapping, Op, Permission, Topology, TopologyRejection, TopologyTransaction};
use altcanton_model::DomainId;
use ed25519_dalek::{Signature, Signer, Verifier, VerifyingKey};
/// Re-exported so that a caller co-signing with [`co_sign`] needs no
/// dependency of its own on `ed25519-dalek`.
pub use ed25519_dalek::SigningKey;
use std::fmt;

/// One consenting key and its signature over [`signing_hash`] (K8).
pub type CoSignature = ([u8; 32], [u8; 64]);

/// A topology transaction, the domain topology key's signature over
/// [`signing_hash`], and each consenting key's signature over the same hash
/// (K8), as `(key, signature)`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SignedTopologyTransaction {
    pub tx: TopologyTransaction,
    pub signature: [u8; 64],
    pub co_signatures: Vec<CoSignature>,
}

/// What the topology key signs: the canonical bytes of `{domain, op, serial,
/// mapping}` under [`TOPOLOGY_DS`].
///
/// **Every field is length-prefixed or fixed-width**, per `canon`, and each
/// variant opens with its own tag byte, so no two transactions share a body.
pub fn signing_hash(domain: &DomainId, tx: &TopologyTransaction) -> Hash {
    let mut out = Vec::new();
    put_str(&mut out, domain.as_str());
    out.push(match tx.op { Op::Replace => 0x01, Op::Remove => 0x02 });
    put_u32(&mut out, tx.serial);
    match &tx.mapping {
        Mapping::Member { id, key } => {
            out.push(0x01);
            put_str(&mut out, id);
            match key {
                None => put_bool(&mut out, false),
                Some(k) => { put_bool(&mut out, true); out.extend_from_slice(k); }
            }
        }
        // Piece 6 retired tag 0x02, the one-host shape, so no hosting signed
        // before it verifies as a hosting after it.
        Mapping::Hosting { party, threshold, hosts } => {
            out.push(0x04);
            put_str(&mut out, &party.0);
            put_u32(&mut out, *threshold);
            put_u32(&mut out, hosts.len() as u32);
            for (host, permission) in hosts {
                put_str(&mut out, host);
                out.push(match permission {
                    Permission::Observation => 0x01,
                    Permission::Confirmation => 0x02,
                    Permission::Submission => 0x03,
                });
            }
        }
        Mapping::PartyKey { party, key } => {
            out.push(0x03);
            put_str(&mut out, &party.0);
            out.extend_from_slice(key);
        }
        Mapping::VettedPackage { participant, module, package, source } => {
            out.push(0x04);
            put_str(&mut out, participant);
            put_str(&mut out, module);
            out.extend_from_slice(&package.0);
            out.extend_from_slice(&source.0);
        }
        Mapping::DomainParameters { ledger_time_tolerance_micros, reconciliation_interval_secs } => {
            out.push(0x05);
            out.extend_from_slice(&ledger_time_tolerance_micros.to_be_bytes());
            out.extend_from_slice(&reconciliation_interval_secs.to_be_bytes());
        }
    }
    hash_with(TOPOLOGY_DS, &out)
}

/// Sign `tx` for `domain`. The synchronizer's admin call and the tests use it;
/// a chain domain's Solana keypair signs the same hash to the same bytes.
pub fn sign(key: &SigningKey, domain: &DomainId, tx: TopologyTransaction) -> SignedTopologyTransaction {
    let signature = key.sign(&signing_hash(domain, &tx).0).to_bytes();
    SignedTopologyTransaction { tx, signature, co_signatures: Vec::new() }
}

/// `key`'s consent to `tx` on `domain`: its public half and its signature over
/// [`signing_hash`]. A Solana keypair signing the same hash gives the same bytes.
pub fn co_sign(key: &SigningKey, domain: &DomainId, tx: &TopologyTransaction) -> CoSignature {
    (key.verifying_key().to_bytes(), key.sign(&signing_hash(domain, tx).0).to_bytes())
}

/// Whether `signed` carries `topology_key`'s signature for `domain`. A key that
/// is not a curve point verifies nothing.
pub fn verify(topology_key: &[u8; 32], domain: &DomainId, signed: &SignedTopologyTransaction) -> bool {
    let Ok(key) = VerifyingKey::from_bytes(topology_key) else { return false };
    key.verify(&signing_hash(domain, &signed.tx).0, &Signature::from_bytes(&signed.signature)).is_ok()
}

/// Why a node refused a topology transaction (T11: logged, stored nowhere).
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum TopologyCheckError {
    /// Check 1: it was addressed to named recipients. A targeted topology
    /// transaction forks the state between those who received it and those who
    /// did not, which is Canton's stated reason.
    NotBroadcast,
    /// Check 2: the signature does not verify against the domain's topology key.
    BadSignature,
    /// Piece 5's step 3: a key the state requires did not co-sign.
    MissingConsent { key: [u8; 32] },
    /// Piece 5's step 3: a co-signature by a key the state does not require,
    /// or a second one by the same key. Nothing unchecked is stored (K8).
    UnexpectedSignature { key: [u8; 32] },
    /// Piece 5's step 3: a required key's co-signature does not verify.
    BadCoSignature { key: [u8; 32] },
    /// Checks 3 to 6, from the fold.
    Refused(TopologyRejection),
}

impl fmt::Display for TopologyCheckError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TopologyCheckError::NotBroadcast => write!(f, "a topology transaction must be a broadcast"),
            TopologyCheckError::BadSignature =>
                write!(f, "the signature does not verify against this domain's topology key"),
            TopologyCheckError::MissingConsent { key } =>
                write!(f, "key {} did not co-sign, and this transaction needs it", hex(key)),
            TopologyCheckError::UnexpectedSignature { key } =>
                write!(f, "key {} co-signed, and this transaction does not ask it to", hex(key)),
            TopologyCheckError::BadCoSignature { key } =>
                write!(f, "the co-signature by key {} does not verify", hex(key)),
            TopologyCheckError::Refused(r) => write!(f, "{r}"),
        }
    }
}

impl std::error::Error for TopologyCheckError {}

fn hex(key: &[u8; 32]) -> String { key.iter().map(|b| format!("{b:02x}")).collect() }

/// Piece 5's step 3: the co-signatures on `signed` are exactly the ones
/// `topology`'s latest state asks for, and each verifies. Then the fold.
///
/// **No separate curve-point check exists, because consent subsumes it.** A
/// mapping that introduces a key always needs that key's own signature (K6,
/// K7), and a key off the curve verifies nothing, so it fails here as
/// `BadCoSignature`.
///
/// **The topology key's signature is not checked here**, so `rebuild_topology`
/// can run this over a participant's own store; [`check_and_fold`] checks it
/// first.
pub fn consent_and_fold(
    topology: &mut Topology,
    domain: &DomainId,
    seq: u64,
    signed: &SignedTopologyTransaction,
) -> Result<(), TopologyCheckError> {
    let consent = topology.consent(&signed.tx).map_err(TopologyCheckError::Refused)?;
    let allowed = consent.allowed();
    let mut present = std::collections::BTreeSet::new();
    for (key, _) in &signed.co_signatures {
        if !present.insert(*key) || !allowed.contains(key) {
            return Err(TopologyCheckError::UnexpectedSignature { key: *key });
        }
    }
    if let Some(key) = consent.all.iter().find(|k| !present.contains(*k)) {
        return Err(TopologyCheckError::MissingConsent { key: *key });
    }
    // Each either-or clause (piece 6, H7) needs one of its keys.
    for set in &consent.any {
        if let Some(key) = set.first()
            && !set.iter().any(|k| present.contains(k))
        {
            return Err(TopologyCheckError::MissingConsent { key: *key });
        }
    }
    let hash = signing_hash(domain, &signed.tx);
    for (key, signature) in &signed.co_signatures {
        let ok = VerifyingKey::from_bytes(key)
            .is_ok_and(|k| k.verify_strict(&hash.0, &Signature::from_bytes(signature)).is_ok());
        if !ok { return Err(TopologyCheckError::BadCoSignature { key: *key }); }
    }
    topology.fold(seq, signed.tx.clone()).map_err(TopologyCheckError::Refused)
}

/// The design's section 4, in order: the broadcast rule, the signature, piece
/// 5's consent, then the fold's checks. On success `topology` holds `signed`
/// from `seq + 1`; on any failure it is unchanged.
///
/// **The signature runs second, before the state checks.** Canton checks
/// authorization last because its validator mutates a cache first; the fold
/// here mutates nothing until every check has passed.
pub fn check_and_fold(
    topology: &mut Topology,
    domain: &DomainId,
    topology_key: &[u8; 32],
    seq: u64,
    signed: &SignedTopologyTransaction,
    broadcast: bool,
) -> Result<(), TopologyCheckError> {
    if !broadcast { return Err(TopologyCheckError::NotBroadcast); }
    if !verify(topology_key, domain, signed) { return Err(TopologyCheckError::BadSignature); }
    consent_and_fold(topology, domain, seq, signed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use altcanton_model::{PackageId, PartyId, SourceId};

    fn domain(s: &str) -> DomainId { DomainId::new(s).unwrap() }
    fn key() -> SigningKey { SigningKey::from_bytes(&[3; 32]) }
    fn pubkey() -> [u8; 32] { key().verifying_key().to_bytes() }
    /// A member's or a party's own key, distinct per seed.
    fn own(seed: u8) -> SigningKey { SigningKey::from_bytes(&[seed; 32]) }
    /// A party as the fold names it, `name::fingerprint` (K12), under the key
    /// that creates it: alice and carol are local to p1 (seed 11), bob is
    /// external under seed 21. Any other name stays plain.
    fn p(s: &str) -> PartyId {
        match s {
            "alice" | "carol" => PartyId::with_fingerprint(s, &own(11).verifying_key().to_bytes()),
            "bob" => PartyId::with_fingerprint(s, &own(21).verifying_key().to_bytes()),
            other => PartyId(other.into()),
        }
    }

    fn member(serial: u32, id: &str, k: &SigningKey) -> TopologyTransaction {
        TopologyTransaction { op: Op::Replace, serial,
            mapping: Mapping::Member { id: id.into(), key: Some(k.verifying_key().to_bytes()) } }
    }

    fn hosting(op: Op, serial: u32, party: &str, participant: &str) -> TopologyTransaction {
        TopologyTransaction { op, serial, mapping: Mapping::single_host(p(party), participant) }
    }

    fn party_key(op: Op, serial: u32, party: &str, k: &SigningKey) -> TopologyTransaction {
        TopologyTransaction { op, serial, mapping: Mapping::PartyKey { party: p(party), key: k.verifying_key().to_bytes() } }
    }

    /// `tx` signed by the topology key and co-signed by `co`.
    fn signed(d: &DomainId, tx: TopologyTransaction, co: &[&SigningKey]) -> SignedTopologyTransaction {
        let co_signatures = co.iter().map(|k| co_sign(k, d, &tx)).collect();
        SignedTopologyTransaction { co_signatures, ..sign(&key(), d, tx) }
    }

    fn fold(t: &mut Topology, d: &DomainId, seq: u64, s: &SignedTopologyTransaction) -> Result<(), TopologyCheckError> {
        check_and_fold(t, d, &pubkey(), seq, s, true)
    }

    /// A domain with member p1 (key seed 11) from 1 and alice on it from 2.
    fn ledger(d: &DomainId) -> Topology {
        let mut t = Topology::genesis();
        fold(&mut t, d, 0, &signed(d, member(1, "p1", &own(11)), &[&own(11)])).unwrap();
        fold(&mut t, d, 1, &signed(d, hosting(Op::Replace, 1, "alice", "p1"), &[&own(11)])).unwrap();
        t
    }

    #[test]
    fn a_signed_transaction_folds() {
        let d = domain("a");
        let t = ledger(&d);
        assert!(t.members(1).contains_key("p1"));
        assert_eq!(t.hosts(&p("alice"), 2), Some("p1"));
    }

    /// Check 1. The sabotage row for the broadcast rule reddens this.
    #[test]
    fn a_topology_transaction_addressed_to_named_recipients_is_refused() {
        let mut t = Topology::genesis();
        let d = domain("a");
        assert_eq!(check_and_fold(&mut t, &d, &pubkey(), 0, &signed(&d, member(1, "p1", &own(11)), &[&own(11)]), false),
            Err(TopologyCheckError::NotBroadcast));
        assert!(t.members(1).is_empty());
    }

    /// The domain is signed, so a transaction replayed from another domain
    /// fails the signature there.
    #[test]
    fn a_transaction_replayed_from_another_domain_fails_the_signature() {
        let mut t = Topology::genesis();
        let s = signed(&domain("a"), member(1, "p1", &own(11)), &[&own(11)]);
        assert_eq!(fold(&mut t, &domain("b"), 0, &s), Err(TopologyCheckError::BadSignature));
    }

    /// The same for a co-signature: one domain's consent never folds on
    /// another, even under that domain's own topology signature.
    #[test]
    fn a_co_signature_replayed_from_another_domain_fails() {
        let mut t = Topology::genesis();
        let tx = member(1, "p1", &own(11));
        let s = SignedTopologyTransaction { co_signatures: vec![co_sign(&own(11), &domain("a"), &tx)],
            ..sign(&key(), &domain("b"), tx) };
        assert_eq!(fold(&mut t, &domain("b"), 0, &s),
            Err(TopologyCheckError::BadCoSignature { key: own(11).verifying_key().to_bytes() }));
    }

    #[test]
    fn a_transaction_signed_by_another_key_fails_the_signature() {
        let mut t = Topology::genesis();
        let d = domain("a");
        let other = SigningKey::from_bytes(&[4; 32]);
        let s = SignedTopologyTransaction { signature: sign(&other, &d, member(1, "p1", &own(11))).signature,
            ..signed(&d, member(1, "p1", &own(11)), &[&own(11)]) };
        assert_eq!(fold(&mut t, &d, 0, &s), Err(TopologyCheckError::BadSignature));
    }

    /// Every field is under the signature: changing any one of them after
    /// signing fails the check.
    #[test]
    fn every_field_is_signed() {
        let d = domain("a");
        let base = TopologyTransaction { op: Op::Replace, serial: 2,
            mapping: Mapping::Member { id: "p1".into(), key: Some([9; 32]) } };
        let s = sign(&key(), &d, base.clone());
        let variants = [
            TopologyTransaction { op: Op::Remove, ..base.clone() },
            TopologyTransaction { serial: 3, ..base.clone() },
            TopologyTransaction { mapping: Mapping::Member { id: "p2".into(), key: Some([9; 32]) }, ..base.clone() },
            TopologyTransaction { mapping: Mapping::Member { id: "p1".into(), key: Some([8; 32]) }, ..base.clone() },
            TopologyTransaction { mapping: Mapping::Member { id: "p1".into(), key: None }, ..base.clone() },
            TopologyTransaction { mapping: Mapping::single_host(p("p1"), String::new()), ..base.clone() },
            TopologyTransaction { mapping: Mapping::PartyKey { party: p("p1"), key: [9; 32] }, ..base.clone() },
            TopologyTransaction { mapping: Mapping::VettedPackage { participant: "p1".into(), module: String::new(),
                package: PackageId([9; 32]), source: SourceId([9; 32]) }, ..base.clone() },
        ];
        assert!(verify(&pubkey(), &d, &s));
        for tx in variants {
            assert!(!verify(&pubkey(), &d, &SignedTopologyTransaction { tx: tx.clone(), ..s.clone() }),
                "{tx:?} verified under the base transaction's signature");
        }
        let params = |micros| TopologyTransaction {
            mapping: Mapping::DomainParameters { ledger_time_tolerance_micros: micros,
                reconciliation_interval_secs: altcanton_model::topology::DEFAULT_RECONCILIATION_INTERVAL_SECS }, ..base.clone() };
        assert_ne!(signing_hash(&d, &params(1)), signing_hash(&d, &params(2)));
        let interval = |secs| TopologyTransaction { mapping: Mapping::DomainParameters {
            ledger_time_tolerance_micros: 1, reconciliation_interval_secs: secs }, ..base.clone() };
        assert_ne!(signing_hash(&d, &interval(1)), signing_hash(&d, &interval(2)));
        let pk = |key| TopologyTransaction { mapping: Mapping::PartyKey { party: p("bob"), key }, ..base.clone() };
        assert_ne!(signing_hash(&d, &pk([1; 32])), signing_hash(&d, &pk([2; 32])));
        let vet = |participant: &str, module: &str, b, s| TopologyTransaction { mapping: Mapping::VettedPackage {
            participant: participant.into(), module: module.into(), package: PackageId([b; 32]),
            source: SourceId([s; 32]) }, ..base.clone() };
        // O2: the source is signed too, so a vetting of one package from another bundle is
        // another transaction.
        let hashes = [vet("p1", "token", 1, 1), vet("p2", "token", 1, 1), vet("p1", "iou", 1, 1),
            vet("p1", "token", 2, 1), vet("p1", "token", 1, 2)]
            .map(|tx| signing_hash(&d, &tx));
        for (i, a) in hashes.iter().enumerate() {
            for b in &hashes[i + 1..] { assert_ne!(a, b, "two vettings share a signing hash"); }
        }
    }

    /// A refused fold leaves the state as it was, whichever check refused it.
    #[test]
    fn a_state_check_failure_is_reported_and_changes_nothing() {
        let mut t = Topology::genesis();
        let d = domain("a");
        assert_eq!(fold(&mut t, &d, 0, &signed(&d, hosting(Op::Replace, 1, "alice", "p1"), &[&own(11)])),
            Err(TopologyCheckError::Refused(TopologyRejection::UnknownMember { participant: "p1".into() })));
        assert_eq!(t.head(), None);
    }

    /// A key that is not a point on the curve verifies nothing, rather than
    /// panicking on a configured key an operator mistyped.
    #[test]
    fn a_topology_key_off_the_curve_verifies_nothing() {
        let d = domain("a");
        let s = sign(&key(), &d, member(1, "p1", &own(11)));
        let mut bad = [0u8; 32];
        bad[31] = 0x80; bad[0] = 2;
        assert!(!verify(&bad, &d, &s));
    }

    /// K7: a member consents to its own admission. The topology key alone no
    /// longer admits anyone.
    #[test]
    fn a_member_admitted_without_its_own_signature_is_refused() {
        let mut t = Topology::genesis();
        let d = domain("a");
        let k11 = own(11).verifying_key().to_bytes();
        assert_eq!(fold(&mut t, &d, 0, &signed(&d, member(1, "p1", &own(11)), &[])),
            Err(TopologyCheckError::MissingConsent { key: k11 }));
        assert_eq!(t.head(), None);
    }

    /// K7: hosting needs its participant's consent. The sabotage row that drops
    /// the participant from the required set reddens this.
    #[test]
    fn a_hosting_without_its_participants_consent_is_refused() {
        let d = domain("a");
        let mut t = ledger(&d);
        assert_eq!(fold(&mut t, &d, 2, &signed(&d, hosting(Op::Replace, 1, "carol", "p1"), &[])),
            Err(TopologyCheckError::MissingConsent { key: own(11).verifying_key().to_bytes() }));
        fold(&mut t, &d, 2, &signed(&d, hosting(Op::Replace, 1, "carol", "p1"), &[&own(11)])).unwrap();
    }

    /// K8: a co-signature the mapping does not ask for is refused, and so is a
    /// second one by the same key.
    #[test]
    fn a_co_signature_nobody_asked_for_is_refused() {
        let d = domain("a");
        let mut t = ledger(&d);
        let tx = hosting(Op::Replace, 1, "carol", "p1");
        assert_eq!(fold(&mut t, &d, 2, &signed(&d, tx.clone(), &[&own(11), &own(12)])),
            Err(TopologyCheckError::UnexpectedSignature { key: own(12).verifying_key().to_bytes() }));
        assert_eq!(fold(&mut t, &d, 2, &signed(&d, tx, &[&own(11), &own(11)])),
            Err(TopologyCheckError::UnexpectedSignature { key: own(11).verifying_key().to_bytes() }));
    }

    /// A co-signature in the right place by the wrong key does not verify.
    #[test]
    fn a_forged_co_signature_is_refused() {
        let d = domain("a");
        let mut t = ledger(&d);
        let tx = hosting(Op::Replace, 1, "carol", "p1");
        let k11 = own(11).verifying_key().to_bytes();
        let s = SignedTopologyTransaction { co_signatures: vec![(k11, co_sign(&own(12), &d, &tx).1)],
            ..sign(&key(), &d, tx) };
        assert_eq!(fold(&mut t, &d, 2, &s), Err(TopologyCheckError::BadCoSignature { key: k11 }));
    }

    /// K6 and K7 together: an external party consents to its own hosting, and
    /// its current key must agree to a rotation. A leaked topology key alone
    /// cannot re-key it.
    #[test]
    fn an_external_party_consents_to_its_hosting_and_its_rotation() {
        let d = domain("a");
        let mut t = ledger(&d);
        fold(&mut t, &d, 2, &signed(&d, party_key(Op::Replace, 1, "bob", &own(21)), &[&own(21)])).unwrap();
        assert_eq!(fold(&mut t, &d, 3, &signed(&d, hosting(Op::Replace, 1, "bob", "p1"), &[&own(11)])),
            Err(TopologyCheckError::MissingConsent { key: own(21).verifying_key().to_bytes() }));
        fold(&mut t, &d, 3, &signed(&d, hosting(Op::Replace, 1, "bob", "p1"), &[&own(11), &own(21)])).unwrap();
        assert_eq!(fold(&mut t, &d, 4, &signed(&d, party_key(Op::Replace, 2, "bob", &own(22)), &[&own(22)])),
            Err(TopologyCheckError::MissingConsent { key: own(21).verifying_key().to_bytes() }));
        fold(&mut t, &d, 4, &signed(&d, party_key(Op::Replace, 2, "bob", &own(22)), &[&own(21), &own(22)])).unwrap();
        assert_eq!(t.party_key(&p("bob"), 5), Some(own(22).verifying_key().to_bytes()));
    }

    /// K7: either side unhosts alone, and the topology key alone does not.
    #[test]
    fn either_side_unhosts_alone() {
        let d = domain("a");
        let mut t = ledger(&d);
        fold(&mut t, &d, 2, &signed(&d, party_key(Op::Replace, 1, "bob", &own(21)), &[&own(21)])).unwrap();
        fold(&mut t, &d, 3, &signed(&d, hosting(Op::Replace, 1, "bob", "p1"), &[&own(11), &own(21)])).unwrap();
        let unhost = hosting(Op::Remove, 2, "bob", "p1");
        assert!(matches!(fold(&mut t.clone(), &d, 4, &signed(&d, unhost.clone(), &[])),
            Err(TopologyCheckError::MissingConsent { .. })));
        fold(&mut t.clone(), &d, 4, &signed(&d, unhost.clone(), &[&own(11)])).unwrap();
        fold(&mut t.clone(), &d, 4, &signed(&d, unhost.clone(), &[&own(21)])).unwrap();
        fold(&mut t, &d, 4, &signed(&d, unhost, &[&own(11), &own(21)])).unwrap();
    }

    /// Piece 6, H7: each either-or clause needs one of its keys. Dropping two
    /// hosts makes two clauses, and the second host's consent cannot stand in
    /// for the third's. The sabotage row that checks only the first clause
    /// reddens this.
    #[test]
    fn every_either_or_clause_needs_its_own_consent() {
        let d = domain("a");
        let mut t = ledger(&d);
        fold(&mut t, &d, 2, &signed(&d, member(1, "p2", &own(12)), &[&own(12)])).unwrap();
        fold(&mut t, &d, 3, &signed(&d, member(1, "p3", &own(13)), &[&own(13)])).unwrap();
        let hosting = |serial, hosts: &[&str]| TopologyTransaction { op: Op::Replace, serial,
            mapping: Mapping::Hosting { party: p("carol"), threshold: 1,
                hosts: hosts.iter().map(|h| (h.to_string(), Permission::Confirmation)).collect() } };
        fold(&mut t, &d, 4, &signed(&d, hosting(1, &["p1", "p2", "p3"]), &[&own(11), &own(12), &own(13)])).unwrap();
        let shrink = hosting(2, &["p1"]);
        assert!(matches!(fold(&mut t.clone(), &d, 5, &signed(&d, shrink.clone(), &[&own(12)])),
            Err(TopologyCheckError::MissingConsent { .. })), "p3 never agreed to leave");
        assert!(matches!(fold(&mut t.clone(), &d, 5, &signed(&d, shrink.clone(), &[&own(13)])),
            Err(TopologyCheckError::MissingConsent { .. })), "nor p2");
        fold(&mut t.clone(), &d, 5, &signed(&d, shrink.clone(), &[&own(12), &own(13)])).unwrap();
        fold(&mut t, &d, 5, &signed(&d, shrink, &[&own(11)])).unwrap();
    }

    /// A key off the curve cannot prove possession of itself, so consent
    /// refuses it, and no separate curve check is needed.
    #[test]
    fn a_party_key_off_the_curve_is_refused() {
        let d = domain("a");
        let mut t = ledger(&d);
        let mut bad = [0u8; 32];
        bad[31] = 0x80; bad[0] = 2;
        let tx = TopologyTransaction { op: Op::Replace, serial: 1, mapping: Mapping::PartyKey { party: p("bob"), key: bad } };
        let s = SignedTopologyTransaction { co_signatures: vec![(bad, [0; 64])], ..sign(&key(), &d, tx) };
        assert_eq!(fold(&mut t, &d, 2, &s), Err(TopologyCheckError::BadCoSignature { key: bad }));
        assert_eq!(t.party_key(&p("bob"), 3), None);
    }
}
