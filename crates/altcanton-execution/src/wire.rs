use altcanton_model::ContractId;

pub fn parse_ref(s: &str) -> ContractId {
    ContractId(s.to_string())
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
    fn parse_ref_is_a_contract_id() {
        assert_eq!(parse_ref("3#0"), ContractId("3#0".into()));
    }
    #[test]
    fn code_ref_split() {
        assert_eq!(split_code_ref("counter#Counter"), ("counter", "Counter"));
        assert_eq!(split_code_ref("solo"), ("solo", "solo"));
    }
}
