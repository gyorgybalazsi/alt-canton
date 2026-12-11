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
//! curve arithmetic runs.
//!
//! **ML-DSA-65 lives in this file alone** (stage B, design §4.5 and Q2). It is
//! RustCrypto's `ml-dsa`: `aws-lc-rs` 1.19 offers ML-DSA only behind its
//! `unstable` feature, so it has no stable API yet. A node signs the 32-byte
//! hash with the empty context string, in FIPS 204's hedged (randomized) mode;
//! only tests build a deterministic key ([`SigningKey::ml_dsa_65_deterministic`]),
//! and verification is the same for both.

use crate::confirmation::{ConfirmationResponse, SettlementNotice, Verdict};
use crate::commitment::AcsCommitment;
use crate::hash::{hash_with, Hash, ACS_COMMITMENT_SIG_DS, MEMBER_AUTH_DS, PARTY_SIG_DS, REQUEST_SIG_DS, RESPONSE_SIG_DS, VERDICT_SIG_DS};
use crate::reason::ViewRejection;
use altcanton_model::canon::{put_bool, put_bytes, put_parties, put_str, put_u32, put_u64};
use altcanton_model::{DomainId, PublicKey, SigningScheme};
use ed25519_dalek::{Signer, VerifyingKey};
use altcanton_model::Fingerprint;
use ml_dsa::{EncodedVerifyingKey, MlDsa65};
use zeroize::Zeroizing;

/// A scheme-tagged signature, from the model (#285 A1).
pub use altcanton_model::Signature;

/// What the submitting participant signs for one request.
pub fn request_hash(domain: &DomainId, root_hash: &Hash) -> Hash {
    let mut out = Vec::new();
    put_str(&mut out, domain.as_str());
    out.extend_from_slice(&root_hash.0);
    hash_with(REQUEST_SIG_DS, &out)
}

/// What a member signs to authenticate to `domain`'s sequencer (issue #387): the nonce its
/// challenge gave, then the domain, as Canton's `MemberAuthentication.hashSynchronizerNonce`
/// concatenates the nonce with the synchronizer's id (canton 3694e3f, read 2026-12-11). The
/// domain is what stops a signature made for one synchronizer from opening another.
pub fn member_auth_hash(domain: &DomainId, nonce: &[u8; 32]) -> Hash {
    let mut out = Vec::new();
    put_bytes(&mut out, nonce);
    put_str(&mut out, domain.as_str());
    hash_with(MEMBER_AUTH_DS, &out)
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

/// A node's private signing key, of any scheme the project knows (#285, stage B).
///
/// It holds its public half and that key's fingerprint, so signing does not
/// re-encode a 1952-byte ML-DSA key and re-hash it for every signature. Its `Debug`
/// prints the public key only. **Its secret is wiped on drop**: `ed25519-dalek`
/// zeroizes by default, and `ml-dsa` is built with its `zeroize` feature.
#[derive(Clone)]
pub struct SigningKey {
    secret: Secret,
    public: PublicKey,
    fingerprint: Fingerprint,
}

#[derive(Clone)]
enum Secret {
    Ed25519(Box<ed25519_dalek::SigningKey>),
    /// The expanded key signs; the seed is kept only to write the key file. `hedged`
    /// is false only for a key a test built, so its signatures are stable.
    MlDsa65 { key: Box<ml_dsa::ExpandedSigningKey<MlDsa65>>, seed: Zeroizing<[u8; 32]>, hedged: bool },
}

impl SigningKey {
    /// An **Ed25519** key from its 32-byte secret, as `ed25519_dalek` builds one. An
    /// ML-DSA-65 seed is 32 bytes too, and goes to [`SigningKey::ml_dsa_65`] instead.
    pub fn from_bytes(secret: &[u8; 32]) -> SigningKey {
        SigningKey::ed25519(ed25519_dalek::SigningKey::from_bytes(secret))
    }

    /// An Ed25519 key.
    pub fn ed25519(key: ed25519_dalek::SigningKey) -> SigningKey {
        let public = PublicKey::ed25519(key.verifying_key().to_bytes());
        let fingerprint = public.fingerprint();
        SigningKey { secret: Secret::Ed25519(Box::new(key)), public, fingerprint }
    }

    /// An ML-DSA-65 key from its 32-byte FIPS 204 seed (ξ of `ML-DSA.KeyGen_internal`).
    /// It signs in hedged mode, which every node uses.
    pub fn ml_dsa_65(seed: &[u8; 32]) -> SigningKey { SigningKey::ml_dsa_65_with(seed, true) }

    /// A fresh ML-DSA-65 key, from a seed the operating system's random number
    /// generator draws.
    pub fn generate_ml_dsa_65() -> Result<SigningKey, String> {
        let mut seed = Zeroizing::new([0u8; 32]);
        ml_dsa::common::getrandom::fill(seed.as_mut()).map_err(|e| format!("no randomness for a key: {e}"))?;
        Ok(SigningKey::ml_dsa_65(&seed))
    }

    /// An ML-DSA-65 key that signs in FIPS 204's deterministic mode, so that a test's
    /// signatures are stable. No binary builds one.
    #[cfg(any(test, feature = "testing"))]
    pub fn ml_dsa_65_deterministic(seed: &[u8; 32]) -> SigningKey { SigningKey::ml_dsa_65_with(seed, false) }

    fn ml_dsa_65_with(seed: &[u8; 32], hedged: bool) -> SigningKey {
        let key = Box::new(ml_dsa::ExpandedSigningKey::<MlDsa65>::from_seed(&(*seed).into()));
        let public = PublicKey::new(SigningScheme::MlDsa65, key.verifying_key().encode().to_vec())
            .expect("ml-dsa encodes an ML-DSA-65 key at its FIPS 204 length");
        let fingerprint = public.fingerprint();
        SigningKey { secret: Secret::MlDsa65 { key, seed: Zeroizing::new(*seed), hedged }, public, fingerprint }
    }

    /// The scheme this key signs under.
    pub fn scheme(&self) -> SigningScheme { self.public.scheme() }

    /// This key's public half, tagged with its scheme.
    pub fn public_key(&self) -> &PublicKey { &self.public }

    /// Sign `hash`. The signature names this key's fingerprint.
    ///
    /// # Panics
    ///
    /// When the operating system's random number generator fails while a hedged
    /// ML-DSA key signs. No signature is safer than one made without fresh randomness.
    pub fn sign(&self, hash: &Hash) -> Signature {
        let bytes = match &self.secret {
            Secret::Ed25519(k) => k.sign(&hash.0).to_bytes().to_vec(),
            Secret::MlDsa65 { key, hedged: true, .. } => key
                .sign_randomized(&hash.0, &[], &mut ml_dsa::common::getrandom::SysRng)
                .expect("the operating system's random number generator failed")
                .encode().to_vec(),
            Secret::MlDsa65 { key, hedged: false, .. } => key
                .sign_deterministic(&hash.0, &[])
                .expect("the empty context string is within FIPS 204's 255 bytes")
                .encode().to_vec(),
        };
        Signature::new(self.scheme(), self.fingerprint, bytes)
            .expect("each scheme's signature has its own fixed length")
    }

    /// The text of a key file for this key, if its scheme has one: ML-DSA-65 keys
    /// are written as `ml-dsa-65:<seed hex>`. An Ed25519 key is a Solana keypair file,
    /// which `solana-keygen` writes.
    pub fn to_key_file(&self) -> Option<Zeroizing<String>> {
        match &self.secret {
            Secret::Ed25519(_) => None,
            Secret::MlDsa65 { seed, .. } => Some(Zeroizing::new(format!("{ML_DSA_65_FILE_PREFIX}{}\n", hex(&seed[..])))),
        }
    }

    /// Read a key file: a Solana keypair (a JSON array of 64 bytes, the secret then the
    /// public key) is an Ed25519 key, and `ml-dsa-65:<64 hex digits>` an ML-DSA-65 seed.
    /// An Ed25519 file whose public half is not its secret's is refused, as
    /// `solana_keypair` refuses it.
    pub fn parse_key_file(text: &str) -> Result<SigningKey, String> {
        let text = text.trim();
        if let Some(seed) = text.strip_prefix(ML_DSA_65_FILE_PREFIX) {
            let seed = unhex(seed).and_then(|b| <[u8; 32]>::try_from(b.as_slice()).ok()).map(Zeroizing::new)
                .ok_or("an ml-dsa-65 key file holds 64 hex digits after its prefix")?;
            return Ok(SigningKey::ml_dsa_65(&seed));
        }
        let inner = text.strip_prefix('[').and_then(|t| t.strip_suffix(']'))
            .ok_or("neither a Solana keypair file nor an ml-dsa-65 key file")?;
        let bytes = Zeroizing::new(inner.split(',').map(|b| decimal_byte(b.trim()))
            .collect::<Option<Vec<u8>>>().ok_or("a Solana keypair file holds decimal bytes")?);
        if bytes.len() != 64 {
            return Err(format!("a Solana keypair file holds 64 bytes, not {}", bytes.len()));
        }
        let secret: Zeroizing<[u8; 32]> = Zeroizing::new(bytes[..32].try_into().expect("32 of 64"));
        let key = SigningKey::from_bytes(&secret);
        if key.public.as_ed25519().map(|k| k.to_vec()) != Some(bytes[32..].to_vec()) {
            return Err("a Solana keypair file whose public key is not its secret's".into());
        }
        Ok(key)
    }

    /// Read the key file at `path`, as [`SigningKey::parse_key_file`] reads it.
    pub fn read_key_file(path: &std::path::Path) -> Result<SigningKey, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        SigningKey::parse_key_file(&text).map_err(|e| format!("{}: {e}", path.display()))
    }
}

const ML_DSA_65_FILE_PREFIX: &str = "ml-dsa-65:";

fn hex(bytes: &[u8]) -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() }

/// Hex digits only: `from_str_radix` would also take a sign.
fn unhex(s: &str) -> Option<Zeroizing<Vec<u8>>> {
    if !s.len().is_multiple_of(2) || !s.bytes().all(|b| b.is_ascii_hexdigit()) { return None; }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect::<Option<Vec<u8>>>()
        .map(Zeroizing::new)
}

/// Decimal digits only, as a Solana keypair file writes a byte.
fn decimal_byte(s: &str) -> Option<u8> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) { return None; }
    s.parse().ok()
}

impl std::fmt::Debug for SigningKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SigningKey").field("public", &self.public).finish_non_exhaustive()
    }
}

/// `key`'s public half, tagged with its scheme.
pub fn public_key(key: &SigningKey) -> PublicKey {
    key.public_key().clone()
}

/// Sign `hash` with `key`. The signature names `key`'s fingerprint.
pub fn sign(key: &SigningKey, hash: &Hash) -> Signature {
    key.sign(hash)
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
        // FIPS 204's ML-DSA.Verify with the empty context string, which checks a
        // hedged and a deterministic signature alike. A key of the wrong length, or a
        // signature whose encoding is malformed, fails here.
        SigningScheme::MlDsa65 => {
            let Ok(k) = EncodedVerifyingKey::<MlDsa65>::try_from(key.bytes()) else { return false };
            let Ok(s) = ml_dsa::Signature::<MlDsa65>::try_from(signature.bytes()) else { return false };
            ml_dsa::VerifyingKey::<MlDsa65>::decode(&k).verify_with_context(&hash.0, &[], &s)
        }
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

#[cfg(test)]
mod ml_dsa_65 {
    use super::*;

    fn hash(b: u8) -> Hash { Hash([b; 32]) }

    /// FIPS 204's ML-DSA-65 sizes, design §5: a 1952-byte key and a 3309-byte signature.
    #[test]
    fn an_ml_dsa_65_key_signs_and_verifies_at_fips_204_sizes() {
        let k = SigningKey::ml_dsa_65(&[5; 32]);
        assert_eq!(k.scheme(), SigningScheme::MlDsa65);
        assert_eq!(k.public_key().bytes().len(), 1952);
        let s = k.sign(&hash(1));
        assert_eq!((s.scheme(), s.bytes().len()), (SigningScheme::MlDsa65, 3309));
        assert_eq!(s.signed_by(), k.public_key().fingerprint());
        assert!(verify(k.public_key(), &hash(1), &s));
        assert!(!verify(k.public_key(), &hash(2), &s), "another hash");
        assert!(!verify(SigningKey::ml_dsa_65(&[6; 32]).public_key(), &hash(1), &s), "another key");
    }

    /// A node signs hedged, so two signatures over one hash differ and both verify; a test's
    /// deterministic key signs the same bytes every time, from the same key pair.
    #[test]
    fn a_node_signs_hedged_and_only_a_test_key_deterministically() {
        let hedged = SigningKey::ml_dsa_65(&[5; 32]);
        let (a, b) = (hedged.sign(&hash(1)), hedged.sign(&hash(1)));
        assert_ne!(a.bytes(), b.bytes(), "hedged signing draws fresh randomness");
        assert!(verify(hedged.public_key(), &hash(1), &a) && verify(hedged.public_key(), &hash(1), &b));
        let fixed = SigningKey::ml_dsa_65_deterministic(&[5; 32]);
        assert_eq!(fixed.public_key(), hedged.public_key(), "one seed, one key pair");
        assert_eq!(fixed.sign(&hash(1)).bytes(), fixed.sign(&hash(1)).bytes());
        assert!(verify(hedged.public_key(), &hash(1), &fixed.sign(&hash(1))));
    }

    /// Every byte the verifier reads is load-bearing: one flipped bit in the signature, or in
    /// the key, fails. The key's flipped copy has a fingerprint of its own, so the signature is
    /// re-tagged with it to reach the lattice check.
    #[test]
    fn a_flipped_bit_in_the_signature_or_the_key_fails() {
        let k = SigningKey::ml_dsa_65_deterministic(&[5; 32]);
        let s = k.sign(&hash(1));
        for at in [0, 1000, 3308] {
            let mut bytes = s.bytes().to_vec();
            bytes[at] ^= 1;
            let forged = Signature::new(SigningScheme::MlDsa65, s.signed_by(), bytes).unwrap();
            assert!(!verify(k.public_key(), &hash(1), &forged), "signature byte {at}");
        }
        for at in [0, 40, 1951] {
            let mut bytes = k.public_key().bytes().to_vec();
            bytes[at] ^= 1;
            let other = PublicKey::new(SigningScheme::MlDsa65, bytes).unwrap();
            let retagged = Signature::new(SigningScheme::MlDsa65, other.fingerprint(), s.bytes().to_vec()).unwrap();
            assert!(!verify(&other, &hash(1), &retagged), "key byte {at}");
        }
    }

    /// The dispatch reads the key's scheme: an Ed25519 signature never verifies under an
    /// ML-DSA-65 key, or the other way round, even re-tagged with the other key's fingerprint.
    #[test]
    fn a_signature_verifies_only_under_its_own_scheme() {
        let (ed, ml) = (SigningKey::from_bytes(&[5; 32]), SigningKey::ml_dsa_65_deterministic(&[5; 32]));
        let (es, ms) = (ed.sign(&hash(1)), ml.sign(&hash(1)));
        assert!(verify(ed.public_key(), &hash(1), &es) && verify(ml.public_key(), &hash(1), &ms));
        assert!(!verify(ml.public_key(), &hash(1), &es));
        assert!(!verify(ed.public_key(), &hash(1), &ms));
        let es_as_ml = Signature::new(SigningScheme::Ed25519, ml.public_key().fingerprint(), es.bytes().to_vec()).unwrap();
        assert!(!verify(ml.public_key(), &hash(1), &es_as_ml), "an Ed25519 signature naming the ML-DSA key");
    }

    /// A well-formed key and signature of the right lengths, but not a key pair's, fail
    /// rather than panic: the verifier decodes untrusted bytes.
    #[test]
    fn garbage_of_the_right_lengths_fails_without_panicking() {
        let key = PublicKey::new(SigningScheme::MlDsa65, vec![7; 1952]).unwrap();
        for fill in [0u8, 9, 0xff] {
            let sig = Signature::new(SigningScheme::MlDsa65, key.fingerprint(), vec![fill; 3309]).unwrap();
            assert!(!verify(&key, &hash(1), &sig));
        }
    }

    /// A key file: an ML-DSA-65 seed round-trips, a Solana keypair reads as Ed25519, and a
    /// file whose halves disagree, a short seed or something else entirely is refused.
    #[test]
    fn a_key_file_reads_either_scheme_and_refuses_the_rest() {
        let ml = SigningKey::ml_dsa_65(&[5; 32]);
        let text = ml.to_key_file().unwrap();
        assert!(text.starts_with("ml-dsa-65:"));
        assert_eq!(SigningKey::parse_key_file(&text).unwrap().public_key(), ml.public_key());

        let ed = ed25519_dalek::SigningKey::from_bytes(&[5; 32]);
        let mut pair = ed.to_bytes().to_vec();
        pair.extend(ed.verifying_key().to_bytes());
        let json = format!("[{}]", pair.iter().map(u8::to_string).collect::<Vec<_>>().join(","));
        assert_eq!(SigningKey::parse_key_file(&json).unwrap().public_key(), SigningKey::from_bytes(&[5; 32]).public_key());
        assert_eq!(SigningKey::from_bytes(&[5; 32]).to_key_file(), None, "an Ed25519 key is a Solana file");

        pair[40] ^= 1;
        let json = format!("[{}]", pair.iter().map(u8::to_string).collect::<Vec<_>>().join(","));
        assert!(SigningKey::parse_key_file(&json).unwrap_err().contains("public key"));
        assert!(SigningKey::parse_key_file("ml-dsa-65:0011").is_err());
        assert!(SigningKey::parse_key_file(&format!("ml-dsa-65:{}", "zz".repeat(32))).is_err());
        assert!(SigningKey::parse_key_file("[1,2,3]").is_err());
        assert!(SigningKey::parse_key_file(&format!("ml-dsa-65:+{}", "0".repeat(63))).is_err(), "a sign is no hex digit");
        let plus = json.replacen('[', "[+", 1);
        assert!(SigningKey::parse_key_file(&plus).unwrap_err().contains("decimal"), "a sign is no decimal digit");
        assert!(SigningKey::parse_key_file("hello").is_err());
    }

    /// A key's `Debug` names its public half only.
    #[test]
    fn a_keys_debug_prints_no_secret() {
        let k = SigningKey::ml_dsa_65(&[0xab; 32]);
        let printed = format!("{k:?}");
        assert!(printed.starts_with("SigningKey { public: PublicKey(ml-dsa-65:"), "{printed}");
        assert!(!printed.contains(&"ab".repeat(32)), "{printed}");
        assert!(!printed.contains("171, 171"), "the seed in decimal: {printed}");
        assert!(!printed.contains("seed") && !printed.contains("secret"), "{printed}");
    }
}
