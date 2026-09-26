//! §7.2's closed set of rejection codes.
//!
//! A code is added by editing §7.2's table and this enum, and nowhere else. A
//! reason code that reaches the wire without a row there is a bug, because
//! §11's warnings and the mediator's aggregation both key on it.
//!
//! The free text beside a code is never parsed. It is attacker-influenced, and
//! treating it as data would repeat the fault the logging branch found on the
//! submission path.

use std::fmt;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum ReasonCode {
    ViewHash,
    ContractId,
    Conformance,
    Consistency,
    RootAuthorization,
    Grounding,
    Informees,
    Conflict,
    Payload,
    DuplicateContract,
    MalformedTree,
    UnanswerableView,
    Timeout,
    VerdictEvidence,
    DuplicateRequest,
    Reassembly,
    /// Piece 2a. A view consumes, exercises or fetches a contract this
    /// participant holds on another domain. Last, so no earlier code's position
    /// moves.
    WrongDomain,
}

impl ReasonCode {
    /// The spelling §7.2's table gives. The wire carries this string.
    pub fn as_str(self) -> &'static str {
        match self {
            ReasonCode::ViewHash => "view_hash",
            ReasonCode::ContractId => "contract_id",
            ReasonCode::Conformance => "conformance",
            ReasonCode::Consistency => "consistency",
            ReasonCode::RootAuthorization => "root_authorization",
            ReasonCode::Grounding => "grounding",
            ReasonCode::Informees => "informees",
            ReasonCode::Conflict => "conflict",
            ReasonCode::Payload => "payload",
            ReasonCode::DuplicateContract => "duplicate_contract",
            ReasonCode::MalformedTree => "malformed_tree",
            ReasonCode::UnanswerableView => "unanswerable_view",
            ReasonCode::Timeout => "timeout",
            ReasonCode::VerdictEvidence => "verdict_evidence",
            ReasonCode::DuplicateRequest => "duplicate_request",
            ReasonCode::Reassembly => "reassembly",
            ReasonCode::WrongDomain => "wrong_domain",
        }
    }

    /// Every variant, so a test can quantify over the set without a second list
    /// that drifts from the enum.
    pub const ALL: [ReasonCode; 17] = [
        ReasonCode::ViewHash, ReasonCode::ContractId, ReasonCode::Conformance,
        ReasonCode::Consistency, ReasonCode::RootAuthorization, ReasonCode::Grounding,
        ReasonCode::Informees, ReasonCode::Conflict, ReasonCode::Payload,
        ReasonCode::DuplicateContract, ReasonCode::MalformedTree, ReasonCode::UnanswerableView,
        ReasonCode::Timeout, ReasonCode::VerdictEvidence, ReasonCode::DuplicateRequest,
        ReasonCode::Reassembly, ReasonCode::WrongDomain,
    ];

    /// The inverse of `as_str`, over §7.2's closed set. A string outside it is a
    /// malformed message: the mediator and §11's warnings both key on the code,
    /// so a code nothing recognises has nothing to key on.
    pub fn from_wire(s: &str) -> Option<ReasonCode> {
        ReasonCode::ALL.into_iter().find(|c| c.as_str() == s)
    }
}

impl fmt::Display for ReasonCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(self.as_str()) }
}

/// One rejection, in §7.2's shape: a code from the closed set, and free text.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ViewRejection {
    pub code: ReasonCode,
    pub detail: String,
}

impl ViewRejection {
    pub fn new(code: ReasonCode, detail: impl Into<String>) -> ViewRejection {
        ViewRejection { code, detail: detail.into() }
    }
}

impl fmt::Display for ViewRejection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.detail)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn every_reason_code_has_its_own_spelling() {
        let spellings: BTreeSet<&str> = ReasonCode::ALL.iter().map(|c| c.as_str()).collect();
        assert_eq!(spellings.len(), ReasonCode::ALL.len());
    }

    /// The seventeen rows of §7.2's table, written out. If somebody renames a
    /// variant's string without editing the design, this is what says so.
    #[test]
    fn the_spellings_are_the_ones_the_design_table_gives() {
        let listed: Vec<&str> = ReasonCode::ALL.iter().map(|c| c.as_str()).collect();
        assert_eq!(listed, vec![
            "view_hash", "contract_id", "conformance", "consistency", "root_authorization",
            "grounding", "informees", "conflict", "payload", "duplicate_contract",
            "malformed_tree", "unanswerable_view", "timeout", "verdict_evidence",
            "duplicate_request", "reassembly", "wrong_domain",
        ]);
    }

    /// `ALL` must hold every variant, or a test quantifying over it silently
    /// skips one. The compiler cannot check an array against an enum, so the
    /// count is the guard.
    #[test]
    fn the_all_array_holds_seventeen_distinct_variants() {
        let distinct: BTreeSet<ReasonCode> = ReasonCode::ALL.into_iter().collect();
        assert_eq!(distinct.len(), 17);
    }

    // The wire carries `as_str`'s spelling. A reader must be able to get back
    // the code, and §7.2's set is closed, so a code outside it is a malformed
    // message rather than an unknown-but-tolerable one.
    #[test]
    fn every_reason_code_round_trips_through_its_wire_spelling() {
        for code in ReasonCode::ALL {
            assert_eq!(ReasonCode::from_wire(code.as_str()), Some(code));
        }
    }

    #[test]
    fn a_code_outside_the_closed_set_does_not_parse() {
        assert_eq!(ReasonCode::from_wire("nonsense"), None);
        assert_eq!(ReasonCode::from_wire(""), None);
    }
}
