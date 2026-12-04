//! The ACS commitments design's codec: a signed commitment to and from its
//! wire form. Decoding is the untrusted path, and the digest and signature
//! lengths are checked here.

use crate::codec::CodecError;
use crate::commitment_proto as wire;
use altcanton_model::DomainId;
use altcanton_validation::commitment::AcsCommitment;
use altcanton_validation::hash::Hash;

/// Field 1 of every commitment. The decoder refuses anything else, which is
/// what keeps a commitment and every other payload apart.
pub const ACS_COMMITMENT_KIND: &str = "acs-commitment";

/// The wire message.
pub fn encode_acs_commitment(c: &AcsCommitment) -> wire::AcsCommitment {
    wire::AcsCommitment {
        kind: ACS_COMMITMENT_KIND.to_string(),
        domain: c.domain.as_str().to_string(),
        sender: c.sender.clone(),
        counter_participant: c.counter_participant.clone(),
        from_exclusive: c.from_exclusive,
        to_inclusive: c.to_inclusive,
        digest: c.digest.0.to_vec(),
        signature: c.signature.to_vec(),
    }
}

/// The bytes an envelope carries.
pub fn encode_acs_commitment_bytes(c: &AcsCommitment) -> Vec<u8> {
    use prost::Message;
    encode_acs_commitment(c).encode_to_vec()
}

/// The inverse of [`encode_acs_commitment`]: the untrusted path.
pub fn decode_acs_commitment(c: &wire::AcsCommitment) -> Result<AcsCommitment, CodecError> {
    if c.kind != ACS_COMMITMENT_KIND {
        return Err(CodecError::MissingField("AcsCommitment.kind"));
    }
    let digest: [u8; 32] = c.digest.as_slice().try_into()
        .map_err(|_| CodecError::BadHashLength(c.digest.len()))?;
    let signature: [u8; 64] = c.signature.as_slice().try_into()
        .map_err(|_| CodecError::BadLength { field: "AcsCommitment.signature", len: c.signature.len() })?;
    Ok(AcsCommitment {
        domain: DomainId::new(&c.domain).map_err(|_| CodecError::BadDomain(c.domain.clone()))?,
        sender: c.sender.clone(),
        counter_participant: c.counter_participant.clone(),
        from_exclusive: c.from_exclusive,
        to_inclusive: c.to_inclusive,
        digest: Hash(digest),
        signature,
    })
}

/// [`decode_acs_commitment`] from an envelope's bytes.
pub fn decode_acs_commitment_bytes(b: &[u8]) -> Result<AcsCommitment, CodecError> {
    use prost::Message;
    decode_acs_commitment(&wire::AcsCommitment::decode(b)?)
}
