//! Piece 4's order-item fields: the nullifiers a request declares (N6), which
//! travel on `SubmitRequest` and `SequencedMessage` beside the envelopes.
//!
//! A decoder takes them off the delivery stream, so they are untrusted. A
//! `repeated bytes` field is not self-defending: a dropped field decodes as an
//! empty list. What this module can check is each value's width.

use crate::codec::CodecError;
use altcanton_validation::Hash;

pub fn nullifiers_to_wire(nullifiers: &[Hash]) -> Vec<Vec<u8>> {
    nullifiers.iter().map(|n| n.0.to_vec()).collect()
}

/// Every value must be exactly 32 bytes. Order is kept, and so is a duplicate:
/// refusing one is the ordering authority's rule, not the codec's.
pub fn nullifiers_from_wire(wire: &[Vec<u8>]) -> Result<Vec<Hash>, CodecError> {
    wire.iter().map(|b| {
        let a: [u8; 32] = b.as_slice().try_into().map_err(|_| CodecError::BadHashLength(b.len()))?;
        Ok(Hash(a))
    }).collect()
}
