//! The crypto vocabulary (the crypto agility design, #285, stage A1–A2): a
//! signing scheme, a public key and a signature that each carry it, and the
//! fingerprint that names a key. Plain data, with no I/O and no crypto crate;
//! `altcanton-validation::signature` signs and verifies.
//!
//! **Every key and every signature names its scheme**, so adding a scheme is a
//! new variant, not a new wire or store shape. Each scheme fixes its key and
//! signature lengths, and [`PublicKey::new`] and [`Signature::new`] check them,
//! so a value of either type always has its scheme's exact length.
//!
//! **Only Ed25519 verifies in this stage.** ML-DSA-65 is tag 2 since stage A3,
//! so a domain's `signing_schemes` can name it and a key can carry it, but
//! `altcanton-validation::signature::verify` refuses every ML-DSA-65 signature
//! until stage B puts the scheme behind it: it fails closed. Tag 0 is never a
//! scheme, so a dropped wire field fails to decode rather than reading as
//! Ed25519, as `topology.proto`'s `op` rule reads.

use crate::canon::{put_bytes, put_u32};
use sha2::{Digest, Sha256};
use std::fmt;

/// A signature scheme. Closed: a new scheme is a new variant.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum SigningScheme {
    Ed25519,
    /// FIPS 204's ML-DSA-65. Its keys and signatures are carried and sized, and
    /// none verifies before stage B.
    MlDsa65,
}

impl SigningScheme {
    /// Every scheme, in tag order.
    pub const ALL: [SigningScheme; 2] = [SigningScheme::Ed25519, SigningScheme::MlDsa65];

    /// The scheme `as_str` names.
    pub fn parse(s: &str) -> Option<SigningScheme> {
        SigningScheme::ALL.into_iter().find(|k| k.as_str() == s)
    }

    /// The scheme's tag on the wire, in the store and inside a fingerprint.
    /// Never 0.
    pub fn tag(self) -> u32 {
        match self { SigningScheme::Ed25519 => 1, SigningScheme::MlDsa65 => 2 }
    }

    /// The scheme a tag names, or `None` for 0 and every unknown tag.
    pub fn from_tag(tag: u32) -> Option<SigningScheme> {
        match tag { 1 => Some(SigningScheme::Ed25519), 2 => Some(SigningScheme::MlDsa65), _ => None }
    }

    /// A public key's exact length under this scheme.
    pub fn key_len(self) -> usize {
        match self { SigningScheme::Ed25519 => 32, SigningScheme::MlDsa65 => 1952 }
    }

    /// A signature's exact length under this scheme.
    pub fn signature_len(self) -> usize {
        match self { SigningScheme::Ed25519 => 64, SigningScheme::MlDsa65 => 3309 }
    }

    pub fn as_str(self) -> &'static str {
        match self { SigningScheme::Ed25519 => "ed25519", SigningScheme::MlDsa65 => "ml-dsa-65" }
    }
}

impl fmt::Display for SigningScheme {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(self.as_str()) }
}

/// Why a key or a signature was refused at construction.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum CryptoError {
    /// A tag that names no scheme, 0 included.
    UnknownScheme(u32),
    /// A key whose length is not its scheme's.
    BadKeyLength { scheme: SigningScheme, len: usize },
    /// A signature whose length is not its scheme's.
    BadSignatureLength { scheme: SigningScheme, len: usize },
    /// Canonical bytes that end before a whole key or signature.
    Truncated,
    /// Canonical bytes of one key with more after it.
    TrailingBytes(usize),
}

impl fmt::Display for CryptoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CryptoError::UnknownScheme(t) => write!(f, "{t} names no signing scheme"),
            CryptoError::BadKeyLength { scheme, len } =>
                write!(f, "an {scheme} key is {} bytes, not {len}", scheme.key_len()),
            CryptoError::BadSignatureLength { scheme, len } =>
                write!(f, "an {scheme} signature is {} bytes, not {len}", scheme.signature_len()),
            CryptoError::Truncated => write!(f, "the bytes end inside a key or a signature"),
            CryptoError::TrailingBytes(n) => write!(f, "{n} bytes follow the key"),
        }
    }
}

impl std::error::Error for CryptoError {}

/// The domain separator under a key's fingerprint. `-v2` since #285 A2, which
/// put the scheme inside the hashed bytes.
pub const FINGERPRINT_DS: &[u8] = b"altcanton-fingerprint-v2";

/// A key's fingerprint (piece 5's K12, scheme-bound since #285 A2):
/// `SHA-256(DS ‖ tag ‖ len ‖ key)`, through `canon`. Two keys of different
/// schemes never share one, even with equal bytes. Canton reaches the same
/// outcome by hashing an SPKI, whose OID names the scheme.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Fingerprint(pub [u8; 32]);

impl Fingerprint {
    /// 64 lowercase hex characters, the shape a party id carries.
    pub fn to_hex(&self) -> String { self.0.iter().map(|b| format!("{b:02x}")).collect() }
}

impl fmt::Display for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(&self.to_hex()) }
}

impl fmt::Debug for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { write!(f, "Fingerprint({})", self.to_hex()) }
}

/// A public signing key and its scheme. Its length is always its scheme's.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PublicKey {
    scheme: SigningScheme,
    bytes: Vec<u8>,
}

impl PublicKey {
    /// `bytes` as a `scheme` key, refused unless its length is the scheme's.
    /// Whether the bytes are a valid point is the verifier's question, and a
    /// key that is not one verifies nothing.
    pub fn new(scheme: SigningScheme, bytes: Vec<u8>) -> Result<PublicKey, CryptoError> {
        if bytes.len() != scheme.key_len() {
            return Err(CryptoError::BadKeyLength { scheme, len: bytes.len() });
        }
        Ok(PublicKey { scheme, bytes })
    }

    /// An Ed25519 key.
    pub fn ed25519(bytes: [u8; 32]) -> PublicKey {
        PublicKey { scheme: SigningScheme::Ed25519, bytes: bytes.to_vec() }
    }

    pub fn scheme(&self) -> SigningScheme { self.scheme }
    pub fn bytes(&self) -> &[u8] { &self.bytes }

    /// The 32 bytes of an Ed25519 key, `None` for any other scheme. The Solana
    /// path, which only Ed25519 reaches, reads a key through this.
    pub fn as_ed25519(&self) -> Option<[u8; 32]> {
        match self.scheme {
            SigningScheme::Ed25519 => self.bytes.as_slice().try_into().ok(),
            SigningScheme::MlDsa65 => None,
        }
    }

    /// The canonical bytes: the scheme's tag, then the length-prefixed key.
    /// The fingerprint, every signed hash that names a key, and the store all
    /// write a key this way.
    pub fn put(&self, out: &mut Vec<u8>) {
        put_u32(out, self.scheme.tag());
        put_bytes(out, &self.bytes);
    }

    /// The bytes [`put`](Self::put) writes.
    pub fn canonical(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + self.bytes.len());
        self.put(&mut out);
        out
    }

    /// The key [`canonical`](Self::canonical) wrote, refused unless it is
    /// exactly one key, of a known scheme and its length.
    pub fn from_canonical(b: &[u8]) -> Result<PublicKey, CryptoError> {
        let (k, rest) = PublicKey::read(b)?;
        if !rest.is_empty() { return Err(CryptoError::TrailingBytes(rest.len())); }
        Ok(k)
    }

    /// One canonical key off the front of `b`, and what follows it.
    pub fn read(b: &[u8]) -> Result<(PublicKey, &[u8]), CryptoError> {
        let (tag, rest) = read_u32(b).ok_or(CryptoError::Truncated)?;
        let scheme = SigningScheme::from_tag(tag).ok_or(CryptoError::UnknownScheme(tag))?;
        let (bytes, rest) = read_bytes(rest).ok_or(CryptoError::Truncated)?;
        Ok((PublicKey::new(scheme, bytes.to_vec())?, rest))
    }

    /// `<scheme>:<hex>`, as [`Display`](fmt::Display) writes a key, such as
    /// `ed25519:` and 64 hex characters. The command lines read a key this way.
    pub fn parse(s: &str) -> Result<PublicKey, String> {
        let (scheme, hex) = s.split_once(':').ok_or_else(|| format!("{s:?} is not <scheme>:<hex>"))?;
        let scheme = SigningScheme::parse(scheme)
            .ok_or_else(|| format!("{scheme:?} is not a signing scheme"))?;
        if hex.len() % 2 != 0 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!("{hex:?} is not hex"));
        }
        let bytes = (0..hex.len()).step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("checked hex")).collect();
        PublicKey::new(scheme, bytes).map_err(|e| e.to_string())
    }

    /// This key's [`Fingerprint`].
    pub fn fingerprint(&self) -> Fingerprint {
        let mut h = Sha256::new();
        h.update(FINGERPRINT_DS);
        h.update(self.canonical());
        Fingerprint(h.finalize().into())
    }
}

impl fmt::Display for PublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let hex: String = self.bytes.iter().map(|b| format!("{b:02x}")).collect();
        write!(f, "{}:{hex}", self.scheme)
    }
}

impl fmt::Debug for PublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let hex: String = self.bytes.iter().map(|b| format!("{b:02x}")).collect();
        write!(f, "PublicKey({}:{hex})", self.scheme)
    }
}

/// A signature, its scheme, and the fingerprint of the key that made it.
///
/// **`signed_by` names the key**, as Canton's `Signature.signedBy` does, so an
/// owner with several keys is checked against the one that signed, and a
/// topology co-signature needs to carry no key: the key is the one the
/// consent names with this fingerprint. A verifier refuses a signature whose
/// scheme or `signed_by` is not its key's.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Signature {
    scheme: SigningScheme,
    signed_by: Fingerprint,
    bytes: Vec<u8>,
}

impl Signature {
    /// `bytes` as a `scheme` signature by `signed_by`, refused unless its
    /// length is the scheme's.
    pub fn new(scheme: SigningScheme, signed_by: Fingerprint, bytes: Vec<u8>) -> Result<Signature, CryptoError> {
        if bytes.len() != scheme.signature_len() {
            return Err(CryptoError::BadSignatureLength { scheme, len: bytes.len() });
        }
        Ok(Signature { scheme, signed_by, bytes })
    }

    /// An Ed25519 signature by `signed_by`.
    pub fn ed25519(signed_by: Fingerprint, bytes: [u8; 64]) -> Signature {
        Signature { scheme: SigningScheme::Ed25519, signed_by, bytes: bytes.to_vec() }
    }

    /// A placeholder that verifies under no key: an Ed25519 signature of
    /// zeros by the all-zero fingerprint, which no key has. A message is
    /// built with it and then signed in place.
    pub fn unsigned() -> Signature { Signature::ed25519(Fingerprint([0; 32]), [0; 64]) }

    pub fn scheme(&self) -> SigningScheme { self.scheme }
    pub fn signed_by(&self) -> Fingerprint { self.signed_by }
    pub fn bytes(&self) -> &[u8] { &self.bytes }

    /// The canonical bytes: the tag, the 32-byte fingerprint, then the
    /// length-prefixed signature. The store writes a signature this way.
    pub fn put(&self, out: &mut Vec<u8>) {
        put_u32(out, self.scheme.tag());
        out.extend_from_slice(&self.signed_by.0);
        put_bytes(out, &self.bytes);
    }

    /// The bytes [`put`](Self::put) writes.
    pub fn canonical(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(72 + self.bytes.len());
        self.put(&mut out);
        out
    }

    /// One canonical signature off the front of `b`, and what follows it.
    pub fn read(b: &[u8]) -> Result<(Signature, &[u8]), CryptoError> {
        let (tag, rest) = read_u32(b).ok_or(CryptoError::Truncated)?;
        let scheme = SigningScheme::from_tag(tag).ok_or(CryptoError::UnknownScheme(tag))?;
        let (fp, rest) = rest.split_first_chunk::<32>().ok_or(CryptoError::Truncated)?;
        let (bytes, rest) = read_bytes(rest).ok_or(CryptoError::Truncated)?;
        let signed_by = Fingerprint(*fp);
        Ok((Signature::new(scheme, signed_by, bytes.to_vec())?, rest))
    }

    /// The signatures [`put`](Self::put) wrote back to back, refused unless
    /// `b` is exactly that.
    pub fn read_all(mut b: &[u8]) -> Result<Vec<Signature>, CryptoError> {
        let mut out = Vec::new();
        while !b.is_empty() {
            let (s, rest) = Signature::read(b)?;
            out.push(s);
            b = rest;
        }
        Ok(out)
    }
}

impl fmt::Debug for Signature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Signature({} by {}, {} bytes)", self.scheme, self.signed_by, self.bytes.len())
    }
}

fn read_u32(b: &[u8]) -> Option<(u32, &[u8])> {
    let (n, rest) = b.split_first_chunk::<4>()?;
    Some((u32::from_be_bytes(*n), rest))
}

fn read_bytes(b: &[u8]) -> Option<(&[u8], &[u8])> {
    let (len, rest) = read_u32(b)?;
    let len = usize::try_from(len).ok()?;
    (rest.len() >= len).then(|| rest.split_at(len))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tag 0 and an unknown tag are no scheme, so a dropped field never reads
    /// as Ed25519.
    #[test]
    fn tag_zero_and_an_unknown_tag_name_no_scheme() {
        assert_eq!(SigningScheme::from_tag(0), None);
        assert_eq!(SigningScheme::from_tag(3), None);
        for s in SigningScheme::ALL {
            assert_eq!(SigningScheme::from_tag(s.tag()), Some(s));
            assert_eq!(SigningScheme::parse(s.as_str()), Some(s));
        }
        assert_eq!(SigningScheme::from_tag(SigningScheme::Ed25519.tag()), Some(SigningScheme::Ed25519));
    }

    /// Each scheme's exact length, one byte either side refused.
    #[test]
    fn a_key_or_signature_of_the_wrong_length_is_refused() {
        let e = SigningScheme::Ed25519;
        assert!(PublicKey::new(e, vec![1; 32]).is_ok());
        assert_eq!(PublicKey::new(e, vec![1; 31]), Err(CryptoError::BadKeyLength { scheme: e, len: 31 }));
        assert_eq!(PublicKey::new(e, vec![1; 33]), Err(CryptoError::BadKeyLength { scheme: e, len: 33 }));
        let fp = Fingerprint([0; 32]);
        assert!(Signature::new(e, fp, vec![1; 64]).is_ok());
        assert!(Signature::new(e, fp, vec![1; 63]).is_err());
        assert!(Signature::new(e, fp, vec![1; 65]).is_err());
        let m = SigningScheme::MlDsa65;
        assert!(PublicKey::new(m, vec![1; 1952]).is_ok());
        assert!(PublicKey::new(m, vec![1; 32]).is_err());
        assert!(Signature::new(m, fp, vec![1; 3309]).is_ok());
        assert!(Signature::new(m, fp, vec![1; 64]).is_err());
    }

    /// A2: the fingerprint hashes the canonical key, its tag included, under
    /// the v2 separator. Pinned against a hand-built preimage, so a
    /// fingerprint that drops the tag or the length fails.
    #[test]
    fn the_fingerprint_binds_the_scheme_tag_and_the_length() {
        let k = PublicKey::ed25519([7; 32]);
        let mut pre = FINGERPRINT_DS.to_vec();
        pre.extend_from_slice(&1u32.to_be_bytes());
        pre.extend_from_slice(&32u32.to_be_bytes());
        pre.extend_from_slice(&[7; 32]);
        assert_eq!(k.fingerprint().0, <[u8; 32]>::from(Sha256::digest(&pre)));
        let mut bare = FINGERPRINT_DS.to_vec();
        bare.extend_from_slice(&[7; 32]);
        assert_ne!(k.fingerprint().0, <[u8; 32]>::from(Sha256::digest(&bare)));
    }

    #[test]
    fn keys_and_signatures_round_trip_their_canonical_bytes() {
        let k = PublicKey::ed25519([7; 32]);
        assert_eq!(PublicKey::from_canonical(&k.canonical()), Ok(k.clone()));
        let s1 = Signature::ed25519(k.fingerprint(), [9; 64]);
        let s2 = Signature::ed25519(Fingerprint([3; 32]), [8; 64]);
        let mut both = s1.canonical();
        s2.put(&mut both);
        assert_eq!(Signature::read_all(&both), Ok(vec![s1, s2]));
        assert!(Signature::read_all(&both[..both.len() - 1]).is_err());
        let mut long = k.canonical();
        long.push(0);
        assert!(PublicKey::from_canonical(&long).is_err());
        let mut zero = k.canonical();
        zero[3] = 0;
        assert_eq!(PublicKey::from_canonical(&zero), Err(CryptoError::UnknownScheme(0)));
    }

    #[test]
    fn a_key_round_trips_its_display() {
        let k = PublicKey::ed25519([7; 32]);
        assert_eq!(PublicKey::parse(&k.to_string()), Ok(k));
        assert!(PublicKey::parse("ed25519:07").is_err());
        assert!(PublicKey::parse(&format!("mldsa:{}", "07".repeat(32))).is_err());
        assert!(PublicKey::parse(&"07".repeat(32)).is_err());
    }
}
