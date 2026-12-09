//! #316 (D1): a contract's disclosable form, `CreatedEvent.created_event_blob`.
//!
//! Every fixture value differs from what a dropped field decodes to (a zero, an empty
//! list), so a field the codec loses fails the round trip rather than reading as correct.

use altcanton_model::{fm, CodeRef, ContractId, PartyId};
use altcanton_proto::codec::CodecError;
use altcanton_proto::confirmation::{decode_contract_blob, encode_contract_blob, CONTRACT_BLOB_VERSION};
use altcanton_proto::confirmation_proto as conf;
use altcanton_proto::ledger::ContractBlob;
use altcanton_validation::InputContract;
use prost::Message;

fn p(s: &str) -> PartyId { PartyId(s.into()) }

fn contract() -> InputContract {
    InputContract {
        contract_id: ContractId("placeholder".into()),
        salt: altcanton_model::Salt([3; 32]),
        created_at: 1_764_000_123_456_789,
        package: altcanton_model::PackageId([7; 32]),
        code_ref: CodeRef::new("ticket", "TicketRules"),
        signatories: vec![p("organizer")],
        observers: vec![p("bank")],
        arguments: fm!{"price" => 5i64, "event" => "concert"},
    }
}

fn authentic() -> InputContract {
    let mut c = contract();
    c.contract_id = c.derived_id();
    c
}

#[test]
fn a_blob_round_trips_every_field_and_still_authenticates() {
    let c = authentic();
    let back = decode_contract_blob(&encode_contract_blob(&c)).unwrap();
    assert_eq!(back, c);
    assert_eq!(back.derived_id(), back.contract_id, "a decoded blob recomputes its own id");
}

#[test]
fn a_blob_is_a_version_one_contract_blob() {
    let blob = ContractBlob::decode(encode_contract_blob(&authentic()).as_slice()).unwrap();
    assert_eq!(blob.version, 1);
    assert_eq!(CONTRACT_BLOB_VERSION, 1);
    assert!(blob.contract.is_some());
}

#[test]
fn a_blob_of_another_version_is_refused() {
    let mut blob = ContractBlob::decode(encode_contract_blob(&authentic()).as_slice()).unwrap();
    for v in [0, 2] {
        blob.version = v;
        assert!(matches!(decode_contract_blob(&blob.encode_to_vec()), Err(CodecError::UnknownBlobVersion(x)) if x == v),
            "version {v}");
    }
}

#[test]
fn a_blob_without_its_contract_is_refused() {
    let b = ContractBlob { version: 1, contract: None }.encode_to_vec();
    assert!(matches!(decode_contract_blob(&b), Err(CodecError::MissingField("ContractBlob.contract"))));
}

#[test]
fn bytes_that_are_not_a_blob_are_refused() {
    assert!(matches!(decode_contract_blob(&[0xff, 0xff, 0xff]), Err(CodecError::Decode(_))));
}

/// The blob's contract meets the strict rules a view's input copy meets: a salt that is
/// not 32 bytes, and arguments that are not canonical payload bytes, are each refused.
#[test]
fn a_blob_contract_is_decoded_strictly() {
    let good = ContractBlob::decode(encode_contract_blob(&authentic()).as_slice()).unwrap();
    let with = |f: &dyn Fn(&mut conf::InputContract)| {
        let mut b = good.clone();
        f(b.contract.as_mut().unwrap());
        decode_contract_blob(&b.encode_to_vec())
    };
    assert!(matches!(with(&|c| c.salt.truncate(31)), Err(CodecError::BadLength { field: "InputContract.salt", .. })));
    assert!(matches!(with(&|c| c.arguments.clear()), Err(CodecError::BadPayload { .. })));
    assert!(matches!(with(&|c| c.code_ref = None), Err(CodecError::MissingField("InputContract.code_ref"))));
}

/// Integrity is checked where the blob is used, not here (#316 Q2): a forged blob, one
/// argument changed under the original id, decodes, and its id no longer recomputes.
#[test]
fn decoding_does_not_authenticate_but_a_forged_blob_fails_its_id() {
    let mut forged = authentic();
    forged.arguments = fm!{"price" => 0i64, "event" => "concert"};
    let back = decode_contract_blob(&encode_contract_blob(&forged)).unwrap();
    assert_ne!(back.derived_id(), back.contract_id);
}

/// One contract has one blob: bytes that decode to it but are not its one encoding, an
/// unknown field appended or a field repeated, are refused, so blobs compare by bytes.
#[test]
fn a_blob_in_any_other_encoding_is_refused() {
    let good = encode_contract_blob(&authentic());
    assert!(decode_contract_blob(&good).is_ok());
    let mut unknown = good.clone();
    unknown.extend_from_slice(&[0x18, 0x01]);   // field 3, varint 1
    assert!(matches!(decode_contract_blob(&unknown), Err(CodecError::NonCanonicalBlob)));
    let mut repeated = good.clone();
    repeated.extend_from_slice(&[0x08, 0x01]);  // field 1 (version) again
    assert!(matches!(decode_contract_blob(&repeated), Err(CodecError::NonCanonicalBlob)));
}
