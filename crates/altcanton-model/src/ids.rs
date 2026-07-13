use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

macro_rules! string_id {
    ($name:ident) => {
        #[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub String);
    };
}

string_id!(PartyId);
string_id!(ContractId);
string_id!(CodeRef);

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Offset(pub i64);

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(transparent)]
pub struct LocalId(pub u32);

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Seed(pub [u8; 32]);

impl Seed { pub const ZERO: Seed = Seed([0u8; 32]); }

const CID_DS: &[u8] = b"altcanton-cid-v1";

/// Authenticated, content-addressed contract id (§4.1):
/// `SHA-256(DS ‖ seed ‖ create_index ‖ code_ref ‖ args_canonical ‖ sigs ‖ obs)`,
/// hex-rendered. Party sets are sorted (they are sets). All variable-length
/// fields are length-prefixed.
pub fn derive_contract_id(
    seed: &Seed, create_index: u32, code_ref: &CodeRef, args_canonical: &[u8],
    signatories: &[PartyId], observers: &[PartyId],
) -> ContractId {
    let mut h = Sha256::new();
    h.update(CID_DS);
    h.update(seed.0);
    h.update(create_index.to_be_bytes());
    put_lp(&mut h, code_ref.0.as_bytes());
    put_lp(&mut h, args_canonical);
    put_parties(&mut h, signatories);
    put_parties(&mut h, observers);
    let digest = h.finalize();
    ContractId(hex(digest.as_slice()))
}

fn put_lp(h: &mut Sha256, b: &[u8]) { h.update((b.len() as u32).to_be_bytes()); h.update(b); }

fn put_parties(h: &mut Sha256, parties: &[PartyId]) {
    let mut names: Vec<&str> = parties.iter().map(|p| p.0.as_str()).collect();
    names.sort_unstable();
    h.update((names.len() as u32).to_be_bytes());
    for n in names { put_lp(h, n.as_bytes()); }
}

fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes { s.push_str(&format!("{b:02x}")); }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fieldmap::{canonical_bytes, lower};
    use serde_json::json;

    fn canon(v: serde_json::Value) -> Vec<u8> { canonical_bytes(&lower(&v).unwrap()) }

    #[test]
    fn ids_roundtrip_through_json() {
        let p = PartyId("alice".into());
        let json = serde_json::to_string(&p).unwrap();
        assert_eq!(json, "\"alice\"");
        assert_eq!(serde_json::from_str::<PartyId>(&json).unwrap(), p);
    }

    #[test]
    fn contract_id_is_hashable_key() {
        let mut set = std::collections::HashSet::new();
        set.insert(ContractId("7#0".into()));
        assert!(set.contains(&ContractId("7#0".into())));
    }

    #[test]
    fn derive_is_deterministic() {
        let seed = Seed([7u8; 32]);
        let cr = CodeRef("m#Iou".into());
        let a = canon(json!({"amount": 5}));
        let id1 = derive_contract_id(&seed, 0, &cr, &a, &[PartyId("alice".into())], &[]);
        let id2 = derive_contract_id(&seed, 0, &cr, &a, &[PartyId("alice".into())], &[]);
        assert_eq!(id1, id2);
    }

    #[test]
    fn identical_creates_differ_by_index() {
        let seed = Seed([7u8; 32]);
        let cr = CodeRef("m#Iou".into());
        let a = canon(json!({"amount": 5}));
        let id0 = derive_contract_id(&seed, 0, &cr, &a, &[PartyId("alice".into())], &[]);
        let id1 = derive_contract_id(&seed, 1, &cr, &a, &[PartyId("alice".into())], &[]);
        assert_ne!(id0, id1);
    }

    #[test]
    fn differ_by_seed_and_by_contents_and_by_parties() {
        let cr = CodeRef("m#Iou".into());
        let a = canon(json!({"amount": 5}));
        let base = derive_contract_id(&Seed([1u8;32]), 0, &cr, &a, &[PartyId("alice".into())], &[]);
        assert_ne!(base, derive_contract_id(&Seed([2u8;32]), 0, &cr, &a, &[PartyId("alice".into())], &[]));
        assert_ne!(base, derive_contract_id(&Seed([1u8;32]), 0, &cr, &canon(json!({"amount": 6})), &[PartyId("alice".into())], &[]));
        assert_ne!(base, derive_contract_id(&Seed([1u8;32]), 0, &cr, &a, &[PartyId("bob".into())], &[]));
    }

    #[test]
    fn party_set_order_does_not_matter() {
        let cr = CodeRef("m#Iou".into());
        let a = canon(json!({"amount": 5}));
        let s1 = vec![PartyId("alice".into()), PartyId("bob".into())];
        let s2 = vec![PartyId("bob".into()), PartyId("alice".into())];
        assert_eq!(
            derive_contract_id(&Seed([1u8;32]), 0, &cr, &a, &s1, &[]),
            derive_contract_id(&Seed([1u8;32]), 0, &cr, &a, &s2, &[]),
        );
    }

    #[test]
    fn seed_roundtrips_through_json() {
        let seed = Seed([9u8; 32]);
        let j = serde_json::to_string(&seed).unwrap();
        assert_eq!(serde_json::from_str::<Seed>(&j).unwrap(), seed);
    }
}
