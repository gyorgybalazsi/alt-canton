use altcanton_model::transaction::ContractRef;
use altcanton_model::{ContractId, LocalId};

pub fn local_cid(id: LocalId) -> String {
    format!("local:{}", id.0)
}

pub fn parse_ref(s: &str) -> ContractRef {
    match s.strip_prefix("local:") {
        Some(n) => ContractRef::Local(LocalId(n.parse().expect("malformed local id"))),
        None => ContractRef::Existing(ContractId(s.to_string())),
    }
}

pub fn split_code_ref(code_ref: &str) -> (&str, &str) {
    match code_ref.split_once('#') {
        Some((m, t)) => (m, t),
        None => (code_ref, code_ref),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_roundtrip() {
        assert_eq!(local_cid(LocalId(7)), "local:7");
        assert_eq!(parse_ref("local:7"), ContractRef::Local(LocalId(7)));
    }
    #[test]
    fn existing_ref() {
        assert_eq!(parse_ref("3#0"), ContractRef::Existing(ContractId("3#0".into())));
    }
    #[test]
    fn code_ref_split() {
        assert_eq!(split_code_ref("counter#Counter"), ("counter", "Counter"));
        assert_eq!(split_code_ref("solo"), ("solo", "solo"));
    }
}
