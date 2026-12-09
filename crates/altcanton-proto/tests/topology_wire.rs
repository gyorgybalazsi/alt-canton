//! Piece 3's topology transaction on the wire, with piece 5's co-signatures and
//! party keys.
//!
//! **Every fixture value differs from its default**, per this repository's
//! measurement discipline: an op of 0, a serial of 0, an absent key or an empty
//! name would hide a dropped field. **Every fixture carries two co-signatures
//! with distinct values**, because `co_signatures` is repeated and a dropped one
//! decodes empty.
//!
//! **The hosting fixture names four hosts under threshold 2, every permission
//! among them** (piece 6): a dropped host list decodes empty, a dropped
//! threshold decodes 0, and a permission that read back as any other would
//! change the map.

use altcanton_model::topology::{Mapping, Op, Permission, TopologyTransaction};
use altcanton_model::{PackageId, PartyId, SourceId};
use altcanton_proto::codec::CodecError;
use altcanton_proto::confirmation::{decode_reassignment_envelope_bytes,
    decode_settlement_notice_bytes, decode_verdict_bytes, decode_view_envelope_bytes,
    encode_settlement_notice_bytes, encode_verdict_bytes, encode_view_envelope_bytes};
use altcanton_proto::topology::{decode_topology_transaction_bytes,
    encode_topology_transaction_bytes};
use altcanton_proto::topology_proto as topo;
use altcanton_validation::topology::SignedTopologyTransaction;
use altcanton_validation::{Hash, ReasonCode, SettlementNotice, Verdict, ViewEnvelope,
    ViewRejection};
use prost::Message;

fn member() -> SignedTopologyTransaction {
    SignedTopologyTransaction {
        tx: TopologyTransaction { op: Op::Remove, serial: 7,
            mapping: Mapping::Member { id: "participant-a".into(), key: Some(altcanton_model::PublicKey::ed25519([3; 32])) } },
        signature: Some(altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([9; 32]), [9; 64])),
        co_signatures: vec![altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([11; 32]), [12; 64]), altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([13; 32]), [14; 64])],
    }
}

fn hosting() -> SignedTopologyTransaction {
    SignedTopologyTransaction {
        tx: TopologyTransaction { op: Op::Replace, serial: 4,
            mapping: Mapping::Hosting { party: PartyId("alice".into()), threshold: 2, hosts: [
                ("p1".to_string(), Permission::Confirmation), ("p2".to_string(), Permission::Observation),
                ("p3".to_string(), Permission::Confirmation), ("p4".to_string(), Permission::Submission),
            ].into() } },
        signature: Some(altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([5; 32]), [5; 64])),
        co_signatures: vec![altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([15; 32]), [16; 64]), altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([17; 32]), [18; 64])],
    }
}

fn party_key() -> SignedTopologyTransaction {
    SignedTopologyTransaction {
        tx: TopologyTransaction { op: Op::Replace, serial: 3,
            // A4b: two keys at threshold 2, so neither a dropped key nor a dropped
            // threshold (which decodes to 0) round-trips.
            mapping: Mapping::PartyKey { party: PartyId("bob".into()), keys: altcanton_model::topology::PartyKeys {
                threshold: 2, keys: [altcanton_model::PublicKey::ed25519([19; 32]), altcanton_model::PublicKey::ed25519([18; 32])].into() } } },
        signature: Some(altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([20; 32]), [20; 64])),
        co_signatures: vec![altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([21; 32]), [22; 64]), altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([23; 32]), [24; 64])],
    }
}

fn vetted_package() -> SignedTopologyTransaction {
    SignedTopologyTransaction {
        tx: TopologyTransaction { op: Op::Replace, serial: 6,
            mapping: Mapping::VettedPackage { participant: "p3".into(), module: "token".into(),
                package: PackageId([29; 32]),
                version: altcanton_model::schema::Version::parse("2.10.3").unwrap(),
                source: SourceId([35; 32]) } },
        signature: Some(altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([30; 32]), [30; 64])),
        co_signatures: vec![altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([31; 32]), [32; 64]), altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([33; 32]), [34; 64])],
    }
}

#[test]
fn every_mapping_and_op_round_trips() {
    let keyless = SignedTopologyTransaction {
        tx: TopologyTransaction { op: Op::Replace, serial: 2,
            mapping: Mapping::Member { id: "p2".into(), key: None } },
        signature: Some(altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([1; 32]), [1; 64])),
        co_signatures: vec![altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([25; 32]), [26; 64]), altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([27; 32]), [28; 64])],
    };
    let params = SignedTopologyTransaction {
        tx: TopologyTransaction { op: Op::Replace, serial: 3,
            mapping: Mapping::DomainParameters { ledger_time_tolerance_micros: 45_000_000, reconciliation_interval_secs: altcanton_model::topology::DEFAULT_RECONCILIATION_INTERVAL_SECS,
                // Both schemes, so a dropped field, which reads as none, cannot round-trip.
                signing_schemes: [altcanton_model::SigningScheme::Ed25519, altcanton_model::SigningScheme::MlDsa65].into() } },
        signature: Some(altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([35; 32]), [35; 64])),
        co_signatures: vec![],
    };
    let domain_key = SignedTopologyTransaction {
        tx: TopologyTransaction { op: Op::Replace, serial: 4,
            mapping: Mapping::DomainKey { key: altcanton_model::PublicKey::ed25519([36; 32]) } },
        signature: Some(altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([37; 32]), [37; 64])),
        co_signatures: vec![altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([38; 32]), [38; 64])],
    };
    for s in [member(), hosting(), party_key(), vetted_package(), keyless, params, domain_key] {
        assert_eq!(decode_topology_transaction_bytes(&encode_topology_transaction_bytes(&s)).unwrap(), s);
    }
}

/// Op 0 is what a dropped op decodes to, so it is refused rather than read as
/// either op.
#[test]
fn an_op_outside_one_and_two_is_refused() {
    for n in [0, 3] {
        let mut wire = topo::TopologyTransaction::decode(
            encode_topology_transaction_bytes(&hosting()).as_slice()).unwrap();
        wire.op = n;
        assert_eq!(decode_topology_transaction_bytes(&wire.encode_to_vec()), Err(CodecError::UnknownOp(n)));
    }
}

#[test]
fn a_short_key_or_signature_is_refused() {
    let mut wire = topo::TopologyTransaction::decode(
        encode_topology_transaction_bytes(&member()).as_slice()).unwrap();
    if let Some(topo::topology_transaction::Mapping::Member(m)) = wire.mapping.as_mut() {
        m.key.as_mut().unwrap().key = vec![3; 31];
    }
    assert_eq!(decode_topology_transaction_bytes(&wire.encode_to_vec()),
        Err(CodecError::BadLength { field: "Member.key", len: 31 }));
    let mut wire = topo::TopologyTransaction::decode(
        encode_topology_transaction_bytes(&hosting()).as_slice()).unwrap();
    wire.signature.as_mut().unwrap().signature.clear();
    assert_eq!(decode_topology_transaction_bytes(&wire.encode_to_vec()),
        Err(CodecError::BadLength { field: "TopologyTransaction.signature", len: 0 }));
}

/// #315 R1: an owner's mapping its owners order themselves carries no topology signature,
/// and decodes as one without. The fold, not the codec, refuses a domain-owned mapping
/// without it, so a member decodes without one too, and is refused later.
#[test]
fn an_absent_topology_signature_decodes_as_none() {
    for s in [hosting(), member()] {
        let unsigned = SignedTopologyTransaction { signature: None, ..s };
        let bytes = encode_topology_transaction_bytes(&unsigned);
        assert!(topo::TopologyTransaction::decode(bytes.as_slice()).unwrap().signature.is_none());
        assert_eq!(decode_topology_transaction_bytes(&bytes).unwrap(), unsigned);
    }
}

/// Every fixed-width field piece 5 adds is checked on decode.
#[test]
fn a_short_party_key_or_co_signature_is_refused() {
    let mut wire = topo::TopologyTransaction::decode(
        encode_topology_transaction_bytes(&party_key()).as_slice()).unwrap();
    if let Some(topo::topology_transaction::Mapping::PartyKey(k)) = wire.mapping.as_mut() {
        k.keys[1].key = vec![19; 33];
    }
    assert_eq!(decode_topology_transaction_bytes(&wire.encode_to_vec()),
        Err(CodecError::BadLength { field: "PartyKey.keys", len: 33 }));
    // A4b: one key named twice is refused, so a set never reads as smaller than it was signed.
    if let Some(topo::topology_transaction::Mapping::PartyKey(k)) = wire.mapping.as_mut() {
        k.keys[1] = k.keys[0].clone();
    }
    assert_eq!(decode_topology_transaction_bytes(&wire.encode_to_vec()),
        Err(CodecError::DuplicatePartyKey("bob".into())));
    let mut wire = topo::TopologyTransaction::decode(
        encode_topology_transaction_bytes(&member()).as_slice()).unwrap();
    wire.co_signatures[1].signed_by.pop();
    assert_eq!(decode_topology_transaction_bytes(&wire.encode_to_vec()),
        Err(CodecError::BadLength { field: "TopologyTransaction.co_signatures", len: 31 }));
    let mut wire = topo::TopologyTransaction::decode(
        encode_topology_transaction_bytes(&member()).as_slice()).unwrap();
    wire.co_signatures[0].signature.clear();
    assert_eq!(decode_topology_transaction_bytes(&wire.encode_to_vec()),
        Err(CodecError::BadLength { field: "TopologyTransaction.co_signatures", len: 0 }));
}

/// Permission 0 is what a dropped field decodes to, so it is refused rather
/// than read as any permission (piece 6, H1).
#[test]
fn a_permission_outside_one_to_three_is_refused() {
    for n in [0, 4] {
        let mut wire = topo::TopologyTransaction::decode(
            encode_topology_transaction_bytes(&hosting()).as_slice()).unwrap();
        if let Some(topo::topology_transaction::Mapping::Hosting(h)) = wire.mapping.as_mut() {
            h.hosts[2].permission = n;
        }
        assert_eq!(decode_topology_transaction_bytes(&wire.encode_to_vec()),
            Err(CodecError::UnknownPermission(n)));
    }
}

/// A participant named twice is refused, never merged, whichever permission
/// each entry carries (H1).
#[test]
fn a_host_named_twice_is_refused() {
    let mut wire = topo::TopologyTransaction::decode(
        encode_topology_transaction_bytes(&hosting()).as_slice()).unwrap();
    if let Some(topo::topology_transaction::Mapping::Hosting(h)) = wire.mapping.as_mut() {
        h.hosts.push(topo::HostEntry { participant: "p2".into(), permission: 2 });
    }
    assert_eq!(decode_topology_transaction_bytes(&wire.encode_to_vec()),
        Err(CodecError::DuplicateHost("p2".into())));
}

/// Code identity C5: a vetting's package is a hash, and only 32 bytes decode.
#[test]
fn a_vetting_whose_package_is_not_32_bytes_is_refused() {
    for len in [0, 31, 33] {
        let mut wire = topo::TopologyTransaction::decode(
            encode_topology_transaction_bytes(&vetted_package()).as_slice()).unwrap();
        if let Some(topo::topology_transaction::Mapping::VettedPackage(v)) = wire.mapping.as_mut() {
            v.package = vec![29; len];
        }
        assert_eq!(decode_topology_transaction_bytes(&wire.encode_to_vec()),
            Err(CodecError::BadLength { field: "VettedPackage.package", len }));
    }
}

/// O2: a source is required on the wire, so a vetting sent without one fails to decode rather
/// than reading as an empty source.
#[test]
fn a_vetting_whose_source_is_not_32_bytes_is_refused() {
    for len in [0, 31, 33] {
        let mut wire = topo::TopologyTransaction::decode(
            encode_topology_transaction_bytes(&vetted_package()).as_slice()).unwrap();
        if let Some(topo::topology_transaction::Mapping::VettedPackage(v)) = wire.mapping.as_mut() {
            v.source = vec![35; len];
        }
        assert_eq!(decode_topology_transaction_bytes(&wire.encode_to_vec()),
            Err(CodecError::BadLength { field: "VettedPackage.source", len }));
    }
}

/// U1: a version is required on the wire in its one spelling, so a vetting sent without one
/// fails to decode rather than reading as some default.
#[test]
fn a_vetting_s_version_is_required_and_strict() {
    for bad in ["", "1.0.", "01.0", "v1"] {
        let mut wire = topo::TopologyTransaction::decode(
            encode_topology_transaction_bytes(&vetted_package()).as_slice()).unwrap();
        if let Some(topo::topology_transaction::Mapping::VettedPackage(v)) = wire.mapping.as_mut() {
            v.version = bad.into();
        }
        assert_eq!(decode_topology_transaction_bytes(&wire.encode_to_vec()),
            Err(CodecError::BadVersion { field: "VettedPackage.version", value: bad.into() }));
    }
}

#[test]
fn a_missing_mapping_is_refused() {
    let mut wire = topo::TopologyTransaction::decode(
        encode_topology_transaction_bytes(&hosting()).as_slice()).unwrap();
    wire.mapping = None;
    assert_eq!(decode_topology_transaction_bytes(&wire.encode_to_vec()),
        Err(CodecError::MissingField("TopologyTransaction.mapping")));
}

/// Both directions against every other payload a stream carries, so no decode
/// order in the apply loop can mistake one for the other.
#[test]
fn a_topology_transaction_and_every_other_payload_never_decode_as_each_other() {
    let view = encode_view_envelope_bytes(&ViewEnvelope { ledger_time: 1_764_000_000_000_000, request_signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]), party_signatures: vec![], root_hash: Hash([1; 32]),
        submitters: vec![PartyId("alice".into())], root_view_hashes: vec![Hash([2; 32])],
        tops: Vec::new() });
    let verdict = encode_verdict_bytes(&Verdict { signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]), root_hash: Hash([1; 32]), approve: false,
        reason: Some(ViewRejection::new(ReasonCode::Conflict, "x")), counted: Vec::new(),
        reject_view_hash: None });
    let notice = encode_settlement_notice_bytes(&SettlementNotice { signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]), root_hash: Hash([1; 32]),
        rejected: None });
    for other in [&view, &verdict, &notice] {
        assert!(decode_topology_transaction_bytes(other).is_err());
    }
    for t in [member(), hosting(), party_key(), vetted_package()] {
        let b = encode_topology_transaction_bytes(&t);
        assert!(decode_view_envelope_bytes(&b).is_err());
        assert!(decode_verdict_bytes(&b).is_err());
        assert!(decode_settlement_notice_bytes(&b).is_err());
        assert!(decode_reassignment_envelope_bytes(&b).is_err());
    }
}

/// The crypto agility design, A3: a scheme tag that names no scheme is the codec's to refuse,
/// and an empty set decodes, for the fold to refuse as it refuses every content fault.
#[test]
fn domain_parameters_refuse_an_unknown_signing_scheme() {
    use altcanton_proto::topology::domain_parameters_from_wire;
    use altcanton_proto::topology_proto::DomainParameters;
    let wire = |tags: Vec<u32>| DomainParameters { ledger_time_tolerance_micros: 1, reconciliation_interval_secs: 1,
        signing_schemes: tags };
    assert_eq!(domain_parameters_from_wire(wire(vec![1, 9])),
        Err(altcanton_proto::codec::CodecError::UnknownScheme { field: "DomainParameters.signing_schemes", tag: 9 }));
    assert_eq!(domain_parameters_from_wire(wire(vec![1, 2, 1])),
        Err(altcanton_proto::codec::CodecError::DuplicateScheme { tag: 1 }));
    assert!(matches!(domain_parameters_from_wire(wire(vec![])),
        Ok(Mapping::DomainParameters { signing_schemes, .. }) if signing_schemes.is_empty()));
}

/// #306 A4a: a rotated topology key sent without its key is refused, never read as a
/// rotation to nothing.
#[test]
fn a_domain_key_without_its_key_is_refused() {
    use altcanton_proto::topology::domain_key_from_wire;
    assert_eq!(domain_key_from_wire(topo::DomainKey { key: None }),
        Err(CodecError::MissingField("DomainKey.key")));
}
