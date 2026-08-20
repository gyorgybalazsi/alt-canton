use altcanton_model::{CodeRef, ContractId};

pub fn parse_ref(s: &str) -> ContractId {
    ContractId(s.to_string())
}

/// The model type crossing to the WIT record, for an export call. Named
/// functions rather than `From` impls, because `tests/toolchain.rs` carries its
/// own `bindgen!` and so its own, distinct WIT type.
pub fn to_wit(c: &CodeRef) -> crate::host::ledger::CodeRef {
    crate::host::ledger::CodeRef { module: c.module.clone(), name: c.name.clone() }
}

/// The WIT record crossing back, for the `create` import.
pub fn from_wit(c: crate::host::ledger::CodeRef) -> CodeRef {
    CodeRef { module: c.module, name: c.name }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parse_ref_is_a_contract_id() {
        assert_eq!(parse_ref("3#0"), ContractId("3#0".into()));
    }
    /// Field identity, not a round trip: both fields are `String`, so a swap in
    /// both directions round-trips cleanly and proves nothing.
    #[test]
    fn wit_conversions_keep_each_field_in_place() {
        let w = to_wit(&CodeRef::new("counter", "Counter"));
        assert_eq!(w.module, "counter");
        assert_eq!(w.name, "Counter");
        let back = from_wit(crate::host::ledger::CodeRef {
            module: "iou".into(),
            name: "Iou".into(),
        });
        assert_eq!(back, CodeRef::new("iou", "Iou"));
    }
}
