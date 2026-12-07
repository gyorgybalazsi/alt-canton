//! The codec for `crypto.proto`'s scheme-tagged keys and signatures (#285 A1).
//!
//! **A key or a signature is a message, so an absent one decodes to `None`**,
//! and every required field refuses that as `MissingField`. A present one is
//! refused unless its scheme is known and its bytes have that scheme's exact
//! length, which keeps each signature field self-defending, as the 64-byte rule
//! did before.

use crate::codec::CodecError;
use crate::crypto_proto as wire;
use altcanton_model::{Fingerprint, PublicKey, Signature, SigningScheme};

fn scheme_of(tag: u32, field: &'static str) -> Result<SigningScheme, CodecError> {
    SigningScheme::from_tag(tag).ok_or(CodecError::UnknownScheme { field, tag })
}

pub fn encode_key(k: &PublicKey) -> wire::PublicKey {
    wire::PublicKey { scheme: k.scheme().tag(), key: k.bytes().to_vec() }
}

/// A key a field must carry: absent is `MissingField`.
pub fn decode_key(k: Option<&wire::PublicKey>, field: &'static str) -> Result<PublicKey, CodecError> {
    decode_present_key(k.ok_or(CodecError::MissingField(field))?, field)
}

pub fn decode_present_key(k: &wire::PublicKey, field: &'static str) -> Result<PublicKey, CodecError> {
    let scheme = scheme_of(k.scheme, field)?;
    PublicKey::new(scheme, k.key.clone()).map_err(|_| CodecError::BadLength { field, len: k.key.len() })
}

pub fn encode_signature(s: &Signature) -> wire::Signature {
    wire::Signature { scheme: s.scheme().tag(), signed_by: s.signed_by().0.to_vec(), signature: s.bytes().to_vec() }
}

/// A signature a field must carry: absent is `MissingField`.
pub fn decode_signature(s: Option<&wire::Signature>, field: &'static str) -> Result<Signature, CodecError> {
    decode_present_signature(s.ok_or(CodecError::MissingField(field))?, field)
}

pub fn decode_present_signature(s: &wire::Signature, field: &'static str) -> Result<Signature, CodecError> {
    let scheme = scheme_of(s.scheme, field)?;
    // A short fingerprint and a short signature both fail, under the
    // field's name: the fingerprint is always 32 bytes, and the length says
    // which one was cut.
    let signed_by: [u8; 32] = s.signed_by.as_slice().try_into()
        .map_err(|_| CodecError::BadLength { field, len: s.signed_by.len() })?;
    Signature::new(scheme, Fingerprint(signed_by), s.signature.clone())
        .map_err(|_| CodecError::BadLength { field, len: s.signature.len() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> PublicKey { PublicKey::ed25519([7; 32]) }
    fn sig() -> Signature { Signature::ed25519(key().fingerprint(), [9; 64]) }

    #[test]
    fn a_key_and_a_signature_round_trip() {
        assert_eq!(decode_key(Some(&encode_key(&key())), "k"), Ok(key()));
        assert_eq!(decode_signature(Some(&encode_signature(&sig())), "s"), Ok(sig()));
    }

    /// Every field of each message is checked, so dropping any one fails to
    /// decode: scheme 0, a short key, a short fingerprint, a short signature,
    /// and the absent message.
    #[test]
    fn a_dropped_field_fails_to_decode() {
        let mut k = encode_key(&key());
        k.scheme = 0;
        assert_eq!(decode_key(Some(&k), "k"), Err(CodecError::UnknownScheme { field: "k", tag: 0 }));
        let mut k = encode_key(&key());
        k.key.clear();
        assert_eq!(decode_key(Some(&k), "k"), Err(CodecError::BadLength { field: "k", len: 0 }));
        assert_eq!(decode_key(None, "k"), Err(CodecError::MissingField("k")));

        let mut s = encode_signature(&sig());
        s.scheme = 0;
        assert_eq!(decode_signature(Some(&s), "s"), Err(CodecError::UnknownScheme { field: "s", tag: 0 }));
        let mut s = encode_signature(&sig());
        s.signed_by.clear();
        assert_eq!(decode_signature(Some(&s), "s"), Err(CodecError::BadLength { field: "s", len: 0 }));
        let mut s = encode_signature(&sig());
        s.signature.clear();
        assert_eq!(decode_signature(Some(&s), "s"), Err(CodecError::BadLength { field: "s", len: 0 }));
        assert_eq!(decode_signature(None, "s"), Err(CodecError::MissingField("s")));
    }

    /// Tag 2 is reserved for ML-DSA-65 and no scheme yet.
    #[test]
    fn an_unknown_scheme_is_refused() {
        let mut k = encode_key(&key());
        k.scheme = 2;
        assert_eq!(decode_key(Some(&k), "k"), Err(CodecError::UnknownScheme { field: "k", tag: 2 }));
    }
}
