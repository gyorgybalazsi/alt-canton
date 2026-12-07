//! Piece 5-2's signed protocol messages (K3, K9): what each signer signs, and
//! the one check every verifier runs.
//!
//! **Each signer signs a hash under its own separator**, built with `canon`
//! and never from protobuf bytes, which are not canonical:
//!
//! - the submitting participant: `H(request-sig ‖ domain ‖ root_hash)`. The
//!   root hash covers the submitters and every view (§6.6), so one signature
//!   covers the informee tree and every view envelope of one request;
//! - a confirming participant: `H(response-sig ‖ domain ‖ sender ‖ response)`.
//!   The sender joins the hash because §7.2 keeps it out of the encoded
//!   response;
//! - an external submitter, with its own party key (piece 5-3, K4):
//!   `H(party-sig ‖ domain ‖ root_hash)`, so a participant cannot submit in
//!   that party's name alone;
//! - the mediator, with its domain's topology key (K11):
//!   `H(verdict-sig ‖ domain ‖ tag ‖ body)`, where the tag tells a verdict from
//!   a settlement notice;
//! - a participant sending an ACS commitment, with its member key:
//!   `H(acs-commitment-sig ‖ domain ‖ sender ‖ receiver ‖ from ‖ to ‖ digest)`.
//!
//! **The domain is signed every time**, because a root hash names none, so a
//! signature made for one domain never verifies on another.
//!
//! **Every check is `verify_strict`**, as every co-signature's is, so a small
//! order key or a non-canonical signature fails rather than verifying.
//!
//! **[`verify`] is the one entry point, and it dispatches on the scheme** (the
//! crypto agility design, #285, A1). It refuses a signature whose scheme is not
//! its key's, or whose `signed_by` is not its key's fingerprint, before any
//! curve arithmetic runs. Only Ed25519 exists in this stage.

use crate::confirmation::{ConfirmationResponse, SettlementNotice, Verdict};
use crate::commitment::AcsCommitment;
use crate::hash::{hash_with, Hash, ACS_COMMITMENT_SIG_DS, PARTY_SIG_DS, REQUEST_SIG_DS, RESPONSE_SIG_DS, VERDICT_SIG_DS};
use crate::reason::ViewRejection;
use altcanton_model::canon::{put_bool, put_bytes, put_parties, put_str, put_u32, put_u64};
use altcanton_model::{DomainId, PublicKey, SigningScheme};
use ed25519_dalek::{Signer, SigningKey, VerifyingKey};

/// A scheme-tagged signature, from the model (#285 A1).
pub use altcanton_model::Signature;

/// What the submitting participant signs for one request.
pub fn request_hash(domain: &DomainId, root_hash: &Hash) -> Hash {
    let mut out = Vec::new();
    put_str(&mut out, domain.as_str());
    out.extend_from_slice(&root_hash.0);
    hash_with(REQUEST_SIG_DS, &out)
}

/// What an external submitter signs for one request (K4, K9): the same root
/// hash its participant signs, under a separator of its own, so neither
/// signature stands in for the other.
pub fn party_hash(domain: &DomainId, root_hash: &Hash) -> Hash {
    let mut out = Vec::new();
    put_str(&mut out, domain.as_str());
    out.extend_from_slice(&root_hash.0);
    hash_with(PARTY_SIG_DS, &out)
}

fn put_reason(out: &mut Vec<u8>, reason: &Option<ViewRejection>) {
    match reason {
        None => put_bool(out, false),
        Some(r) => { put_bool(out, true); put_str(out, r.code.as_str()); put_str(out, &r.detail); }
    }
}

/// What a confirming participant signs: every field of its response, the
/// sender's identifier among them. The signature field itself is not hashed.
pub fn response_hash(domain: &DomainId, response: &ConfirmationResponse) -> Hash {
    let mut out = Vec::new();
    put_str(&mut out, domain.as_str());
    put_str(&mut out, &response.sender);
    out.extend_from_slice(&response.root_hash.0);
    put_u32(&mut out, response.views.len() as u32);
    for v in &response.views {
        out.extend_from_slice(&v.view_hash.0);
        put_parties(&mut out, &v.parties);
        put_bool(&mut out, v.approve);
        put_reason(&mut out, &v.reason);
    }
    hash_with(RESPONSE_SIG_DS, &out)
}

/// What the mediator signs on a verdict: every field but the signature. A
/// narrowed verdict is signed after narrowing, so each recipient's copy carries
/// a signature over exactly what it receives.
pub fn verdict_hash(domain: &DomainId, verdict: &Verdict) -> Hash {
    let mut out = Vec::new();
    put_str(&mut out, domain.as_str());
    // 0x02 since piece 6: each counted entry names its host.
    out.push(0x02);
    out.extend_from_slice(&verdict.root_hash.0);
    put_bool(&mut out, verdict.approve);
    put_reason(&mut out, &verdict.reason);
    put_u32(&mut out, verdict.counted.len() as u32);
    for c in &verdict.counted {
        out.extend_from_slice(&c.view_hash.0);
        put_str(&mut out, &c.party.0);
        put_str(&mut out, &c.participant);
        put_bool(&mut out, c.approve);
    }
    match &verdict.reject_view_hash {
        None => put_bool(&mut out, false),
        Some(h) => { put_bool(&mut out, true); out.extend_from_slice(&h.0); }
    }
    hash_with(VERDICT_SIG_DS, &out)
}

/// What the mediator signs on a settlement notice. Its tag differs from a
/// verdict's, so neither signature verifies as the other.
pub fn notice_hash(domain: &DomainId, notice: &SettlementNotice) -> Hash {
    let mut out = Vec::new();
    put_str(&mut out, domain.as_str());
    out.push(0x02);
    out.extend_from_slice(&notice.root_hash.0);
    match notice.rejected {
        None => put_bool(&mut out, false),
        Some(c) => { put_bool(&mut out, true); put_bytes(&mut out, c.as_str().as_bytes()); }
    }
    hash_with(VERDICT_SIG_DS, &out)
}

/// What a participant signs on an ACS commitment (the ACS commitments
/// design, section 4): every field but the signature. The record times are
/// signed as their two's-complement bits.
pub fn commitment_hash(c: &AcsCommitment) -> Hash {
    let mut out = Vec::new();
    put_str(&mut out, c.domain.as_str());
    put_str(&mut out, &c.sender);
    put_str(&mut out, &c.counter_participant);
    put_u64(&mut out, c.from_exclusive as u64);
    put_u64(&mut out, c.to_inclusive as u64);
    out.extend_from_slice(&c.digest.0);
    hash_with(ACS_COMMITMENT_SIG_DS, &out)
}

/// `key`'s public half, tagged with its scheme.
pub fn public_key(key: &SigningKey) -> PublicKey {
    PublicKey::ed25519(key.verifying_key().to_bytes())
}

/// Sign `hash` with `key`. The signature names `key`'s fingerprint.
pub fn sign(key: &SigningKey, hash: &Hash) -> Signature {
    Signature::ed25519(public_key(key).fingerprint(), key.sign(&hash.0).to_bytes())
}

/// Whether `signature` is `key`'s over `hash`: its scheme is the key's, it
/// names the key's fingerprint, and it verifies under that scheme. A key
/// that is not a curve point fails, as a signature that does not verify does.
pub fn verify(key: &PublicKey, hash: &Hash, signature: &Signature) -> bool {
    if signature.scheme() != key.scheme() || signature.signed_by() != key.fingerprint() {
        return false;
    }
    match key.scheme() {
        SigningScheme::Ed25519 => {
            let (Some(k), Ok(s)) = (key.as_ed25519(), <[u8; 64]>::try_from(signature.bytes())) else {
                return false;
            };
            VerifyingKey::from_bytes(&k).is_ok_and(|k|
                k.verify_strict(&hash.0, &ed25519_dalek::Signature::from_bytes(&s)).is_ok())
        }
        // Stage B puts ML-DSA-65 here. Until then no such signature verifies.
        SigningScheme::MlDsa65 => false,
    }
}

#[cfg(test)]
mod ml_dsa_fails_closed {
    use super::*;

    /// The crypto agility design, A3: an ML-DSA-65 key and signature are carried, and a
    /// well-formed pair naming its key still never verifies before stage B.
    #[test]
    fn no_ml_dsa_65_signature_verifies_before_stage_b() {
        let key = PublicKey::new(SigningScheme::MlDsa65, vec![7; SigningScheme::MlDsa65.key_len()]).unwrap();
        let sig = Signature::new(SigningScheme::MlDsa65, key.fingerprint(),
            vec![9; SigningScheme::MlDsa65.signature_len()]).unwrap();
        assert!(!verify(&key, &Hash([1; 32]), &sig));
    }
}

/// Sign every field of `verdict` but its signature, in place.
pub fn sign_verdict(key: &SigningKey, domain: &DomainId, verdict: &mut Verdict) {
    verdict.signature = sign(key, &verdict_hash(domain, verdict));
}

/// Sign every field of `notice` but its signature, in place.
pub fn sign_notice(key: &SigningKey, domain: &DomainId, notice: &mut SettlementNotice) {
    notice.signature = sign(key, &notice_hash(domain, notice));
}

/// Sign every field of `commitment` but its signature, in place.
pub fn sign_commitment(key: &SigningKey, commitment: &mut AcsCommitment) {
    commitment.signature = sign(key, &commitment_hash(commitment));
}

/// Sign every field of `response` but its signature, in place.
pub fn sign_response(key: &SigningKey, domain: &DomainId, response: &mut ConfirmationResponse) {
    response.signature = sign(key, &response_hash(domain, response));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::confirmation::{CountedResponse, ViewResponse};
    use crate::reason::ReasonCode;
    use altcanton_model::PartyId;

    fn d(s: &str) -> DomainId { DomainId::new(s).unwrap() }
    fn key(seed: u8) -> SigningKey { SigningKey::from_bytes(&[seed; 32]) }
    fn public(seed: u8) -> PublicKey { public_key(&key(seed)) }

    fn response() -> ConfirmationResponse {
        ConfirmationResponse { sender: "p1".into(), root_hash: Hash([1; 32]), signature: Signature::unsigned(),
            views: vec![ViewResponse { view_hash: Hash([2; 32]), parties: vec![PartyId("alice".into())],
                approve: false, reason: Some(ViewRejection::new(ReasonCode::Conflict, "x")) }] }
    }

    fn verdict() -> Verdict {
        Verdict { root_hash: Hash([1; 32]), approve: false, signature: Signature::unsigned(),
            reason: Some(ViewRejection::new(ReasonCode::Conflict, "x")),
            counted: vec![CountedResponse { view_hash: Hash([2; 32]), party: PartyId("alice".into()),
                participant: "p1".into(), approve: false }],
            reject_view_hash: Some(Hash([2; 32])) }
    }

    fn notice() -> SettlementNotice {
        SettlementNotice { root_hash: Hash([1; 32]), rejected: Some(ReasonCode::Conflict), signature: Signature::unsigned() }
    }

    /// Section 10: a signature replayed on another domain fails, for each of
    /// the four kinds, because each hash binds its domain.
    #[test]
    fn every_signature_kind_fails_on_another_domain() {
        let (a, b) = (d("domain-a"), d("domain-b"));
        let k = key(3);
        let root = Hash([9; 32]);
        let s = sign(&k, &request_hash(&a, &root));
        assert!(verify(&public(3), &request_hash(&a, &root), &s));
        assert!(!verify(&public(3), &request_hash(&b, &root), &s));

        let mut r = response();
        sign_response(&k, &a, &mut r);
        assert!(verify(&public(3), &response_hash(&a, &r), &r.signature));
        assert!(!verify(&public(3), &response_hash(&b, &r), &r.signature));

        let mut v = verdict();
        sign_verdict(&k, &a, &mut v);
        assert!(verify(&public(3), &verdict_hash(&a, &v), &v.signature));
        assert!(!verify(&public(3), &verdict_hash(&b, &v), &v.signature));

        let mut n = notice();
        sign_notice(&k, &a, &mut n);
        assert!(verify(&public(3), &notice_hash(&a, &n), &n.signature));
        assert!(!verify(&public(3), &notice_hash(&b, &n), &n.signature));
    }

    /// Every field the signer hashes moves the hash, so no field can be edited
    /// under a signature. One edit per field.
    #[test]
    fn every_signed_field_moves_its_hash() {
        let a = d("domain-a");
        let base = response_hash(&a, &response());
        let edits: [fn(&mut ConfirmationResponse); 6] = [
            |r| r.sender = "p2".into(),
            |r| r.root_hash = Hash([3; 32]),
            |r| r.views[0].view_hash = Hash([4; 32]),
            |r| r.views[0].parties = vec![PartyId("bob".into())],
            |r| r.views[0].approve = true,
            |r| r.views[0].reason = Some(ViewRejection::new(ReasonCode::Conflict, "y")),
        ];
        for (i, edit) in edits.iter().enumerate() {
            let mut r = response();
            edit(&mut r);
            assert_ne!(response_hash(&a, &r), base, "response edit {i}");
        }
        let base = verdict_hash(&a, &verdict());
        let edits: [fn(&mut Verdict); 7] = [
            |v| v.root_hash = Hash([3; 32]),
            |v| v.approve = true,
            |v| v.reason = Some(ViewRejection::new(ReasonCode::Timeout, "x")),
            |v| v.counted[0].approve = true,
            |v| v.counted[0].party = PartyId("bob".into()),
            |v| v.counted[0].participant = "p2".into(),
            |v| v.reject_view_hash = None,
        ];
        for (i, edit) in edits.iter().enumerate() {
            let mut v = verdict();
            edit(&mut v);
            assert_ne!(verdict_hash(&a, &v), base, "verdict edit {i}");
        }
        let mut n = notice();
        n.rejected = None;
        assert_ne!(notice_hash(&a, &n), notice_hash(&a, &notice()));
        // The signature itself is outside the hash, so signing does not move it.
        let mut v = verdict();
        sign_verdict(&key(3), &a, &mut v);
        assert_eq!(verdict_hash(&a, &v), base);
    }

    /// A verdict's signature never verifies as a notice's, though one key signs
    /// both under one separator.
    #[test]
    fn a_verdict_and_a_notice_never_share_a_hash() {
        let a = d("domain-a");
        let v = Verdict { root_hash: Hash([1; 32]), approve: true, reason: None, counted: Vec::new(),
            reject_view_hash: None, signature: Signature::unsigned() };
        let n = SettlementNotice { root_hash: Hash([1; 32]), rejected: None, signature: Signature::unsigned() };
        assert_ne!(verdict_hash(&a, &v), notice_hash(&a, &n));
    }

    #[test]
    fn another_key_or_a_key_off_the_curve_fails() {
        let a = d("domain-a");
        let h = request_hash(&a, &Hash([9; 32]));
        let s = sign(&key(3), &h);
        assert!(!verify(&public(4), &h, &s));
        // y = 2 is not on the curve.
        let mut off = [0u8; 32];
        off[0] = 2;
        assert!(VerifyingKey::from_bytes(&off).is_err());
        let off = PublicKey::ed25519(off);
        let claimed = Signature::new(s.scheme(), off.fingerprint(), s.bytes().to_vec()).unwrap();
        assert!(!verify(&off, &h, &claimed));
    }

    /// #285 A1: a signature verifies only under the key its `signed_by`
    /// names. The same bytes, claimed by another fingerprint, fail, so an
    /// owner with several keys is checked against the one that signed.
    #[test]
    fn a_signature_naming_another_key_fails() {
        let h = request_hash(&d("domain-a"), &Hash([9; 32]));
        let s = sign(&key(3), &h);
        assert_eq!(s.signed_by(), public(3).fingerprint());
        assert!(verify(&public(3), &h, &s));
        let renamed = Signature::new(s.scheme(), public(4).fingerprint(), s.bytes().to_vec()).unwrap();
        assert!(!verify(&public(3), &h, &renamed));
    }
}
