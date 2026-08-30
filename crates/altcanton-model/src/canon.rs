//! The canonical byte convention, shared by every hash in this project.
//!
//! §6.6 of the 3d design fixes it: length-prefixed fields concatenated in a
//! fixed order, with `canonical_bytes` for any field map inside. `ids.rs` set
//! the convention and `fieldmap.rs` held the first copy of the primitives.
//! This module is the one public copy, because two implementations that
//! disagree compute different view hashes and every participant then rejects
//! every view.
//!
//! Every function appends. A caller builds one `Vec<u8>` per field it hashes.

use crate::fieldmap::{canonical_bytes, FieldMap};
use crate::{CodeRef, PartyId, Seed};

pub fn put_u32(out: &mut Vec<u8>, n: u32) { out.extend_from_slice(&n.to_be_bytes()); }

/// Length-prefixed, so the boundary between two adjacent fields is committed to.
pub fn put_bytes(out: &mut Vec<u8>, b: &[u8]) {
    put_u32(out, b.len() as u32);
    out.extend_from_slice(b);
}

pub fn put_str(out: &mut Vec<u8>, s: &str) { put_bytes(out, s.as_bytes()); }

pub fn put_bool(out: &mut Vec<u8>, b: bool) { out.push(b as u8); }

/// Fixed width, so no length prefix. A seed is always 32 bytes.
pub fn put_seed(out: &mut Vec<u8>, s: &Seed) { out.extend_from_slice(&s.0); }

/// Module then name, each length-prefixed, so the split is committed to: the
/// pair `("a", "b#c")` and the pair `("a#b", "c")` canonicalise differently.
/// `derive_contract_id` commits to the same split for the same reason.
pub fn put_code_ref(out: &mut Vec<u8>, c: &CodeRef) {
    put_str(out, &c.module);
    put_str(out, &c.name);
}

/// Sorted, because a party list is a set. `derive_contract_id` sorts for the
/// same reason, at `ids.rs:96`.
pub fn put_parties(out: &mut Vec<u8>, parties: &[PartyId]) {
    let mut names: Vec<&str> = parties.iter().map(|p| p.0.as_str()).collect();
    names.sort_unstable();
    put_u32(out, names.len() as u32);
    for n in names { put_str(out, n); }
}

pub fn put_field_map(out: &mut Vec<u8>, fm: &FieldMap) { put_bytes(out, &canonical_bytes(fm)); }

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fm;

    fn p(s: &str) -> PartyId { PartyId(s.into()) }

    /// The property every other hash in this project rests on: two different
    /// splits of the same characters produce different bytes.
    #[test]
    fn a_length_prefix_commits_to_where_two_fields_divide() {
        let mut a = Vec::new();
        put_str(&mut a, "ab");
        put_str(&mut a, "c");
        let mut b = Vec::new();
        put_str(&mut b, "a");
        put_str(&mut b, "bc");
        assert_ne!(a, b);
    }

    #[test]
    fn a_party_list_canonicalises_regardless_of_its_order() {
        let mut a = Vec::new();
        put_parties(&mut a, &[p("alice"), p("bob")]);
        let mut b = Vec::new();
        put_parties(&mut b, &[p("bob"), p("alice")]);
        assert_eq!(a, b);
    }

    #[test]
    fn a_different_party_set_canonicalises_differently() {
        let mut a = Vec::new();
        put_parties(&mut a, &[p("alice")]);
        let mut b = Vec::new();
        put_parties(&mut b, &[p("alice"), p("bob")]);
        assert_ne!(a, b);
    }

    /// A code ref's two halves are committed to separately, which is the
    /// property `derive_contract_id` documents at `ids.rs:52`.
    #[test]
    fn a_code_refs_module_and_name_do_not_run_together() {
        let mut a = Vec::new();
        put_code_ref(&mut a, &CodeRef::new("a", "b#c"));
        let mut b = Vec::new();
        put_code_ref(&mut b, &CodeRef::new("a#b", "c"));
        assert_ne!(a, b);
    }

    #[test]
    fn a_field_map_canonicalises_through_canonical_bytes() {
        let fm = fm!{"n" => 1i64};
        let mut out = Vec::new();
        put_field_map(&mut out, &fm);
        let mut expected = Vec::new();
        put_bytes(&mut expected, &canonical_bytes(&fm));
        assert_eq!(out, expected);
    }

    /// A field map is length-prefixed as a whole, so a map cannot borrow bytes
    /// from the field written after it.
    #[test]
    fn a_field_map_is_length_prefixed_as_one_field() {
        let mut a = Vec::new();
        put_field_map(&mut a, &fm!{"n" => 1i64});
        put_str(&mut a, "x");
        let mut b = Vec::new();
        put_field_map(&mut b, &fm!{"n" => 1i64, "x" => 2i64});
        assert_ne!(a, b);
    }

    #[test]
    fn a_seed_is_written_whole_and_at_fixed_width() {
        let mut out = Vec::new();
        put_seed(&mut out, &Seed([7u8; 32]));
        assert_eq!(out, vec![7u8; 32]);
    }
}
