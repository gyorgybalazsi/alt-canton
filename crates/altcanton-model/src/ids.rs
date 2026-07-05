use serde::{Deserialize, Serialize};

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

#[cfg(test)]
mod tests {
    use super::*;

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
}
