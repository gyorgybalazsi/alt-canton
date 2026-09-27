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

use crate::hash::{hash_with, Hash, TOPOLOGY_DS};
use altcanton_model::canon::{put_bool, put_str, put_u32};
use altcanton_model::topology::{Mapping, Op, Topology, TopologyRejection, TopologyTransaction};
use altcanton_model::DomainId;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use std::fmt;

/// A topology transaction and the domain topology key's signature over
/// [`signing_hash`].
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SignedTopologyTransaction {
    pub tx: TopologyTransaction,
    pub signature: [u8; 64],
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
        Mapping::Hosting { party, participant } => {
            out.push(0x02);
            put_str(&mut out, &party.0);
            put_str(&mut out, participant);
        }
    }
    hash_with(TOPOLOGY_DS, &out)
}

/// Sign `tx` for `domain`. The synchronizer's admin call and the tests use it;
/// a chain domain's Solana keypair signs the same hash to the same bytes.
pub fn sign(key: &SigningKey, domain: &DomainId, tx: TopologyTransaction) -> SignedTopologyTransaction {
    let signature = key.sign(&signing_hash(domain, &tx).0).to_bytes();
    SignedTopologyTransaction { tx, signature }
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
    /// Checks 3 to 6, from the fold.
    Refused(TopologyRejection),
}

impl fmt::Display for TopologyCheckError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TopologyCheckError::NotBroadcast => write!(f, "a topology transaction must be a broadcast"),
            TopologyCheckError::BadSignature =>
                write!(f, "the signature does not verify against this domain's topology key"),
            TopologyCheckError::Refused(r) => write!(f, "{r}"),
        }
    }
}

impl std::error::Error for TopologyCheckError {}

/// The design's section 4, in order: the broadcast rule, the signature, then
/// the fold's checks. On success `topology` holds `signed` from `seq + 1`; on
/// any failure it is unchanged.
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
    topology.fold(seq, signed.tx.clone()).map_err(TopologyCheckError::Refused)
}

#[cfg(test)]
mod tests {
    use super::*;
    use altcanton_model::PartyId;

    fn domain(s: &str) -> DomainId { DomainId::new(s).unwrap() }
    fn key() -> SigningKey { SigningKey::from_bytes(&[3; 32]) }
    fn pubkey() -> [u8; 32] { key().verifying_key().to_bytes() }

    fn member(serial: u32, id: &str) -> TopologyTransaction {
        TopologyTransaction { op: Op::Replace, serial, mapping: Mapping::Member { id: id.into(), key: None } }
    }

    #[test]
    fn a_signed_transaction_folds() {
        let mut t = Topology::genesis(false);
        let d = domain("a");
        check_and_fold(&mut t, &d, &pubkey(), 0, &sign(&key(), &d, member(1, "p1")), true).unwrap();
        assert!(t.members(1).contains_key("p1"));
    }

    /// Check 1. The sabotage row for the broadcast rule reddens this.
    #[test]
    fn a_topology_transaction_addressed_to_named_recipients_is_refused() {
        let mut t = Topology::genesis(false);
        let d = domain("a");
        assert_eq!(check_and_fold(&mut t, &d, &pubkey(), 0, &sign(&key(), &d, member(1, "p1")), false),
            Err(TopologyCheckError::NotBroadcast));
        assert!(t.members(1).is_empty());
    }

    /// The domain is signed, so a transaction replayed from another domain
    /// fails the signature there.
    #[test]
    fn a_transaction_replayed_from_another_domain_fails_the_signature() {
        let mut t = Topology::genesis(false);
        let signed = sign(&key(), &domain("a"), member(1, "p1"));
        assert_eq!(check_and_fold(&mut t, &domain("b"), &pubkey(), 0, &signed, true),
            Err(TopologyCheckError::BadSignature));
    }

    #[test]
    fn a_transaction_signed_by_another_key_fails_the_signature() {
        let mut t = Topology::genesis(false);
        let d = domain("a");
        let other = SigningKey::from_bytes(&[4; 32]);
        assert_eq!(check_and_fold(&mut t, &d, &pubkey(), 0, &sign(&other, &d, member(1, "p1")), true),
            Err(TopologyCheckError::BadSignature));
    }

    /// Every field is under the signature: changing any one of them after
    /// signing fails the check.
    #[test]
    fn every_field_is_signed() {
        let d = domain("a");
        let base = TopologyTransaction { op: Op::Replace, serial: 2,
            mapping: Mapping::Member { id: "p1".into(), key: Some([9; 32]) } };
        let signed = sign(&key(), &d, base.clone());
        let variants = [
            TopologyTransaction { op: Op::Remove, ..base.clone() },
            TopologyTransaction { serial: 3, ..base.clone() },
            TopologyTransaction { mapping: Mapping::Member { id: "p2".into(), key: Some([9; 32]) }, ..base.clone() },
            TopologyTransaction { mapping: Mapping::Member { id: "p1".into(), key: Some([8; 32]) }, ..base.clone() },
            TopologyTransaction { mapping: Mapping::Member { id: "p1".into(), key: None }, ..base.clone() },
            TopologyTransaction { mapping: Mapping::Hosting { party: PartyId("p1".into()),
                participant: String::new() }, ..base.clone() },
        ];
        assert!(verify(&pubkey(), &d, &signed));
        for tx in variants {
            assert!(!verify(&pubkey(), &d, &SignedTopologyTransaction { tx: tx.clone(), signature: signed.signature }),
                "{tx:?} verified under the base transaction's signature");
        }
    }

    /// A refused fold leaves the state as it was, whichever check refused it.
    #[test]
    fn a_state_check_failure_is_reported_and_changes_nothing() {
        let mut t = Topology::genesis(false);
        let d = domain("a");
        let hosting = TopologyTransaction { op: Op::Replace, serial: 1,
            mapping: Mapping::Hosting { party: PartyId("alice".into()), participant: "p1".into() } };
        assert_eq!(check_and_fold(&mut t, &d, &pubkey(), 0, &sign(&key(), &d, hosting), true),
            Err(TopologyCheckError::Refused(TopologyRejection::UnknownMember { participant: "p1".into() })));
        assert_eq!(t.head(), None);
    }

    /// A key that is not a point on the curve verifies nothing, rather than
    /// panicking on a configured key an operator mistyped.
    #[test]
    fn a_topology_key_off_the_curve_verifies_nothing() {
        let d = domain("a");
        let signed = sign(&key(), &d, member(1, "p1"));
        let mut bad = [0u8; 32];
        bad[31] = 0x80; bad[0] = 2;
        assert!(!verify(&bad, &d, &signed));
    }
}
