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
    /// Piece 2c. A reassignment failed a check a recipient can judge: its
    /// counter, its id, its contract copy, its submitter, or an assignment
    /// already completed. A rejection, not an abstain.
    Reassignment,
    /// Piece 2c, and an abstain. This participant hosts no stakeholder on both
    /// of the reassignment's domains, or a stakeholder has no participant that
    /// does, so it cannot judge the target side.
    NotReassigning,
    /// Piece 2c, and an abstain. A reassigning participant received an
    /// assignment whose unassignment it has not applied, which one domain
    /// running ahead of the other produces on honest traffic.
    UnassignmentUnknown,
    /// Piece 4, N7. A view consumes a contract this participant holds, and the
    /// ordered item declared no nullifier for it, so the order-time lock set
    /// never saw the consume. Distinct from `Conflict`, so a client can tell a
    /// race it lost from a request its own node built wrong.
    UndeclaredConsumption,
    /// Piece 5-2, K10's check 0. The request's signature does not verify
    /// against its sender's member key, or the sender does not host every
    /// submitter, at the request's sequence. It rejects every view, and the
    /// mediator uses it for a tree whose signature fails.
    SubmitterAuthentication,
    /// Code identity, part 2 (issue #71). A contract the view declares as an input
    /// differs from this participant's own record of it: its package, code ref,
    /// arguments, signatories or observers.
    InputContract,
    /// Code identity, part 3 (design C5). A package the view's subtree runs is not
    /// vetted by a participant hosting one of the view's informees, at the
    /// request's sequence. Canton's `UnvettedPackages`.
    UnvettedPackage,
    /// The ledger time design, L5. The request's ledger time is more than the
    /// domain's tolerance from the record time it was ordered at. Canton's
    /// `LedgerTimeRecordTimeDeltaTooLargeError` (`participant/protocol/validation/TimeValidator.scala`,
    /// read 2026-12-03 at `3694e3f`).
    LedgerTime,
    /// The ledger time design, L5. An input contract the view declares was created
    /// after the request's ledger time. Canton's `ReferenceToFutureContractError`, from
    /// `ContractConsistencyChecker.assertInputContractsInPast`
    /// (`participant/protocol/validation/ContractConsistencyChecker.scala`, read
    /// 2026-12-04 at `3694e3f`).
    InputFromTheFuture,
    /// Issue #95. The mediator already holds as many live aggregations, or as many
    /// bytes of informee trees, as its configuration allows, so it rejects a new tree
    /// rather than start one. It names the mediator's load, not the transaction:
    /// the same transaction may succeed when resubmitted later. Canton's nearest is the
    /// sequencer's `SequencerErrors.Overloaded`, which refuses a submission before it
    /// is ordered; here the tree is already ordered, so a verdict is what releases
    /// its recipients' pending requests and locks.
    MediatorOverloaded,
    /// The smart contract upgrading design, U4 and U5. A view runs a contract under a build
    /// other than its creation build, and the contract cannot run there: its argument does
    /// not translate to the build's types, or the build gives it other signatories, other
    /// non-signatory observers, or a failing precondition. Canton's
    /// `checkContractUpgradable`, which Speedy reports as an interpretation error. Canton keeps
    /// a translation failure (`TranslationFailed`) apart from a validation failure
    /// (`ValidationFailed`); here one code covers both, as the upgrading design's U5 says.
    UpgradeValidation,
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
            ReasonCode::Reassignment => "reassignment",
            ReasonCode::NotReassigning => "not_reassigning",
            ReasonCode::UnassignmentUnknown => "unassignment_unknown",
            ReasonCode::UndeclaredConsumption => "undeclared_consumption",
            ReasonCode::SubmitterAuthentication => "submitter_authentication",
            ReasonCode::InputContract => "input_contract",
            ReasonCode::UnvettedPackage => "unvetted_package",
            ReasonCode::LedgerTime => "ledger_time",
            ReasonCode::InputFromTheFuture => "input_from_the_future",
            ReasonCode::MediatorOverloaded => "mediator_overloaded",
            ReasonCode::UpgradeValidation => "upgrade_validation",
        }
    }

    /// Every variant, so a test can quantify over the set without a second list
    /// that drifts from the enum.
    pub const ALL: [ReasonCode; 28] = [
        ReasonCode::ViewHash, ReasonCode::ContractId, ReasonCode::Conformance,
        ReasonCode::Consistency, ReasonCode::RootAuthorization, ReasonCode::Grounding,
        ReasonCode::Informees, ReasonCode::Conflict, ReasonCode::Payload,
        ReasonCode::DuplicateContract, ReasonCode::MalformedTree, ReasonCode::UnanswerableView,
        ReasonCode::Timeout, ReasonCode::VerdictEvidence, ReasonCode::DuplicateRequest,
        ReasonCode::Reassembly, ReasonCode::WrongDomain, ReasonCode::Reassignment,
        ReasonCode::NotReassigning, ReasonCode::UnassignmentUnknown,
        ReasonCode::UndeclaredConsumption, ReasonCode::SubmitterAuthentication,
        ReasonCode::InputContract, ReasonCode::UnvettedPackage, ReasonCode::LedgerTime,
        ReasonCode::InputFromTheFuture, ReasonCode::MediatorOverloaded,
        ReasonCode::UpgradeValidation,
    ];

    /// Whether this code is an abstain: the participant did not judge the view,
    /// rather than judging it invalid. **The mediator settles an abstain as it
    /// settles a reject**, because every threshold here is unanimous and one
    /// confirming party that does not approve leaves it unreachable. The class
    /// is what tells a client to retry rather than give up. Piece 2c, R6.
    pub fn is_abstain(self) -> bool {
        matches!(self, ReasonCode::NotReassigning | ReasonCode::UnassignmentUnknown)
    }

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

    /// The twenty-eight rows of §7.2's table, written out. If somebody renames a
    /// variant's string without editing the design, this is what says so.
    #[test]
    fn the_spellings_are_the_ones_the_design_table_gives() {
        let listed: Vec<&str> = ReasonCode::ALL.iter().map(|c| c.as_str()).collect();
        assert_eq!(listed, vec![
            "view_hash", "contract_id", "conformance", "consistency", "root_authorization",
            "grounding", "informees", "conflict", "payload", "duplicate_contract",
            "malformed_tree", "unanswerable_view", "timeout", "verdict_evidence",
            "duplicate_request", "reassembly", "wrong_domain", "reassignment",
            "not_reassigning", "unassignment_unknown", "undeclared_consumption",
            "submitter_authentication", "input_contract", "unvetted_package", "ledger_time",
            "input_from_the_future", "mediator_overloaded", "upgrade_validation",
        ]);
    }

    /// `ALL` must hold every variant, or a test quantifying over it silently
    /// skips one. The compiler cannot check an array against an enum, so the
    /// count is the guard.
    #[test]
    fn the_all_array_holds_twenty_eight_distinct_variants() {
        let distinct: BTreeSet<ReasonCode> = ReasonCode::ALL.into_iter().collect();
        assert_eq!(distinct.len(), 28);
    }

    /// Exactly two codes abstain. A third would let a participant that judged a
    /// request invalid tell the client to retry it.
    #[test]
    fn exactly_the_two_reassignment_abstains_are_abstains() {
        let abstains: Vec<ReasonCode> =
            ReasonCode::ALL.into_iter().filter(|c| c.is_abstain()).collect();
        assert_eq!(abstains, vec![ReasonCode::NotReassigning, ReasonCode::UnassignmentUnknown]);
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
