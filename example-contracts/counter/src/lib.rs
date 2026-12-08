#![forbid(unsafe_code)]
#![cfg_attr(not(test), no_std)]

use altcanton_contract::prelude::*;

// ---- the author's contract ----
#[template(signatory(owner), ensure(count >= 0, "count must be >= 0"))]
pub struct Counter { pub owner: Party, pub count: Int }

#[derive(Payload)]
pub struct Increment;
#[choice(controller(owner))]
impl Choice for Increment {
    fn exercise(self, l: &dyn Ledger, t: Counter) -> Update<ContractId<Counter>> {
        l.create(&Counter { count: t.count + 1, ..t })
    }
}

/// `other` is a counter's contract id, and the type says both: a `Party` here does not compile,
/// and nor does another template's id (#215's D5).
#[derive(Payload)]
pub struct IncrementOther { pub other: ContractId<Counter> }
#[choice(nonconsuming, controller(owner))]
impl Choice for IncrementOther {
    fn exercise(self, l: &dyn Ledger, _t: Counter) -> Update<ContractId<Counter>> {
        l.exercise(&self.other, Increment)    // nested exercise; result threaded back
    }
}

#[derive(Payload)]
pub struct Recur;
#[choice(nonconsuming, controller(owner))]
impl Choice for Recur {
    fn exercise(self, l: &dyn Ledger, t: Counter) -> Update<ContractId<Counter>> {
        let child = l.create(&Counter { owner: t.owner, count: t.count })?;
        l.exercise(&child, Recur)                   // unbounded recursion
    }
}

altcanton_contract::guest! {
    module:    "counter",
    version:   "1.0.0",
    templates: [Counter],
    choices:   [Increment, IncrementOther, Recur],
}

#[cfg(test)]
mod tests {
    use super::*;
    use altcanton_contract::testing::MockLedger;

    fn alice() -> Party { "alice".into() }
    fn bob() -> Party { "bob".into() }

    /// The protocol identity this package answers for, written down as a fact.
    #[test]
    fn code_refs_are_the_ones_the_host_registers() {
        assert_eq!((Counter::MODULE, Counter::NAME), ("counter", "Counter"));
        assert_eq!(<Increment as Choice>::NAME, "Increment");
        assert_eq!(<IncrementOther as Choice>::NAME, "IncrementOther");
        assert_eq!(<Recur as Choice>::NAME, "Recur");
    }

    /// What `#[choice]` filled in from the signatures and the flags.
    #[test]
    fn the_choice_attribute_infers_consuming_and_the_flag_overrides_it() {
        let consuming = [<Increment as Choice>::CONSUMING, <IncrementOther as Choice>::CONSUMING,
                         <Recur as Choice>::CONSUMING];
        assert_eq!(consuming, [true, false, false]);
    }

    #[test]
    fn increment_archives_the_old_counter_and_creates_the_next() {
        let l = MockLedger::new();
        let c = l.create_as(&[alice()], &Counter { owner: alice(), count: Int::new(4) }).unwrap();
        let next = l.exercise_as(&[alice()], &c, Increment).unwrap();
        assert!(!l.is_active(&c));
        let n = l.get::<Counter>(&next).unwrap();
        assert_eq!((n.owner, n.count), (alice(), Int::new(5)));
    }

    #[test]
    fn a_negative_count_is_refused_with_the_ensure_message() {
        let l = MockLedger::new();
        let err = l.create_as(&[alice()], &Counter { owner: alice(), count: Int::new(-1) }).unwrap_err();
        assert_eq!(err, "count must be >= 0");
    }

    /// Only the owner controls `Increment`, and inside `IncrementOther` the authorizers are the
    /// outer counter's owner, not the inner one's.
    #[test]
    fn bob_cannot_increment_alices_counter_even_through_his_own() {
        let l = MockLedger::new();
        let a = l.create_as(&[alice()], &Counter { owner: alice(), count: Int::new(0) }).unwrap();
        let err = l.exercise_as(&[bob()], &a, Increment).unwrap_err();
        assert!(err.contains("controller alice not authorized"), "{err}");
        let b = l.create_as(&[bob()], &Counter { owner: bob(), count: Int::new(0) }).unwrap();
        let err = l.exercise_as(&[bob()], &b, IncrementOther { other: a.clone() }).unwrap_err();
        assert!(err.contains("controller alice not authorized"), "{err}");
        // The failed command left both counters as they were.
        assert!(l.is_active(&a) && l.is_active(&b));
    }

    /// Canton's one level: alice submits too, but her authority stops at the root. Inside
    /// `IncrementOther` on bob's counter only bob authorizes, so the nested `Increment` on alice's
    /// counter is refused. A mock that let the submitters reach down would accept it.
    #[test]
    fn a_submitters_authority_does_not_reach_into_a_body() {
        let l = MockLedger::new();
        let a = l.create_as(&[alice()], &Counter { owner: alice(), count: Int::new(0) }).unwrap();
        let b = l.create_as(&[bob()], &Counter { owner: bob(), count: Int::new(0) }).unwrap();
        let err = l.exercise_as(&[alice(), bob()], &b, IncrementOther { other: a.clone() }).unwrap_err();
        assert!(err.contains("controller alice not authorized"), "{err}");
    }

    /// A body that creates and then fails. Not listed in `guest!`: it exists for the mock only.
    #[derive(Payload)]
    struct CreateThenFail;
    #[choice(controller(owner))]
    impl Choice for CreateThenFail {
        fn exercise(self, l: &dyn Ledger, t: Counter) -> Update<()> {
            l.create(&Counter { count: t.count + 1, ..t })?;
            Err("failed after the create".into())
        }
    }

    /// A nested record, as N5 allows: the struct form reads parties through it, and the mock
    /// round-trips it. Test-only, so no fixture carries it.
    #[derive(Payload, Clone, Debug, PartialEq)]
    struct Terms { issuer: Party, holders: Vec<Party>, limit: Option<Int> }
    #[template(signatory(terms.issuer), observer(terms.holders),
               ensure(terms.limit.is_none_or(|l| l > Int::new(0)), "limit must be positive"))]
    struct Facility { terms: Terms, tags: BTreeMap<String, Vec<Int>> }

    #[test]
    fn a_template_reads_its_parties_through_a_nested_struct() {
        let l = MockLedger::new();
        let terms = Terms { issuer: alice(), holders: vec![bob()], limit: Some(Int::new(3)) };
        let mut tags = BTreeMap::new();
        tags.insert("a".to_string(), vec![Int::new(1), Int::new(2)]);
        let f = Facility { terms: terms.clone(), tags: tags.clone() };
        assert_eq!((f.signatories(), f.observers()), (vec![alice()], vec![bob()]));
        assert!(l.create_as(&[bob()], &f).unwrap_err().contains("signatory alice not authorized"));
        let cid = l.create_as(&[alice()], &f).unwrap();
        let got = l.get::<Facility>(&cid).unwrap();
        assert_eq!((got.terms, got.tags), (terms, tags));
        let bad = Facility { terms: Terms { limit: Some(Int::new(0)), ..f.terms.clone() }, tags: BTreeMap::new() };
        assert_eq!(l.create_as(&[alice()], &bad).unwrap_err(), "limit must be positive");
    }

    /// Exercises `CreateThenFail` on `other` and answers whether it failed, carrying on either way.
    #[derive(Payload)]
    struct TryNested { other: ContractId<Counter> }
    #[choice(nonconsuming, controller(owner))]
    impl Choice for TryNested {
        fn exercise(self, l: &dyn Ledger, _t: Counter) -> Update<bool> {
            Ok(l.exercise(&self.other, CreateThenFail).is_err())
        }
    }

    /// A nested exercise that fails, and that the body catches, leaves nothing behind, as the
    /// interpreter discards the failed sub-tree: the consuming exercise did not consume, and its
    /// create did not happen.
    #[test]
    fn a_caught_nested_failure_leaves_no_effect() {
        let l = MockLedger::new();
        let a = l.create_as(&[alice()], &Counter { owner: alice(), count: Int::new(0) }).unwrap();
        let a2 = l.create_as(&[alice()], &Counter { owner: alice(), count: Int::new(5) }).unwrap();
        assert!(l.exercise_as(&[alice()], &a, TryNested { other: a2.clone() }).unwrap());
        assert!(l.is_active(&a2));
        assert_eq!(l.active::<Counter>().len(), 2);
    }

    /// An authorization failure cannot be caught: the interpreter traps on it, so the whole
    /// command fails even though `TryNested` would carry on.
    #[test]
    fn a_caught_authorization_failure_still_fails_the_command() {
        let l = MockLedger::new();
        let a = l.create_as(&[alice()], &Counter { owner: alice(), count: Int::new(0) }).unwrap();
        let b = l.create_as(&[bob()], &Counter { owner: bob(), count: Int::new(0) }).unwrap();
        let err = l.exercise_as(&[alice()], &a, TryNested { other: b }).unwrap_err();
        assert!(err.contains("controller bob not authorized"), "{err}");
    }

    /// A rejected transaction leaves the ledger as it was: the consumed input is active again and
    /// the create inside the body never happened.
    #[test]
    fn a_failed_command_leaves_the_mock_as_it_was() {
        let l = MockLedger::new();
        let a = l.create_as(&[alice()], &Counter { owner: alice(), count: Int::new(0) }).unwrap();
        assert_eq!(l.exercise_as(&[alice()], &a, CreateThenFail).unwrap_err(), "failed after the create");
        let all = l.active::<Counter>();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].0, a);
    }

    /// Increments `other`, then tries again and carries on whatever the second try answers.
    #[derive(Payload)]
    struct IncrementTwice { other: ContractId<Counter> }
    #[choice(nonconsuming, controller(owner))]
    impl Choice for IncrementTwice {
        fn exercise(self, l: &dyn Ledger, _t: Counter) -> Update<bool> {
            l.exercise(&self.other, Increment)?;
            Ok(l.exercise(&self.other, Increment).is_err())
        }
    }

    /// Using a contract this command already consumed is a consistency failure, which Layer 1
    /// rejects for the whole transaction, so a body cannot catch it and carry on.
    #[test]
    fn a_caught_reuse_of_a_consumed_contract_still_fails_the_command() {
        let l = MockLedger::new();
        let a = l.create_as(&[alice()], &Counter { owner: alice(), count: Int::new(0) }).unwrap();
        let a2 = l.create_as(&[alice()], &Counter { owner: alice(), count: Int::new(0) }).unwrap();
        let err = l.exercise_as(&[alice()], &a, IncrementTwice { other: a2.clone() }).unwrap_err();
        assert!(err.contains("consumed earlier in this command"), "{err}");
        assert!(l.is_active(&a2));
        assert_eq!(l.active::<Counter>().len(), 2);
    }

    /// Increments `other`, then exercises `CreateThenFail` on it, which this command consumed, and
    /// catches the failure.
    #[derive(Payload)]
    struct IncrementThenTryFail { other: ContractId<Counter> }
    #[choice(nonconsuming, controller(owner))]
    impl Choice for IncrementThenTryFail {
        fn exercise(self, l: &dyn Ledger, _t: Counter) -> Update<bool> {
            l.exercise(&self.other, Increment)?;
            Ok(l.exercise(&self.other, CreateThenFail).is_err())
        }
    }

    /// A reuse the transaction never records is no reuse: the interpreter records an exercise only
    /// once its body returns, and discards a failed one, so Layer 1 sees one consumption and the
    /// command commits.
    #[test]
    fn a_reuse_inside_a_failed_exercise_leaves_the_command_standing() {
        let l = MockLedger::new();
        let a = l.create_as(&[alice()], &Counter { owner: alice(), count: Int::new(0) }).unwrap();
        let a2 = l.create_as(&[alice()], &Counter { owner: alice(), count: Int::new(0) }).unwrap();
        assert!(l.exercise_as(&[alice()], &a, IncrementThenTryFail { other: a2.clone() }).unwrap());
        assert!(!l.is_active(&a2));
        assert_eq!(l.active::<Counter>().len(), 2);
    }

    fn refuse_if(no: bool) -> &'static str {
        assert!(!no, "the agreement refused");
        "agreed"
    }

    /// The interpreter evaluates the agreement text on every create, so a panic in it fails the
    /// create, in the mock as in a guest.
    #[template(signatory(owner), agreement(refuse_if(no)))]
    struct Picky { owner: Party, no: bool }

    #[test]
    #[should_panic(expected = "the agreement refused")]
    fn a_create_evaluates_its_agreement() {
        let l = MockLedger::new();
        l.create_as(&[alice()], &Picky { owner: alice(), no: false }).unwrap();
        let _ = l.create_as(&[alice()], &Picky { owner: alice(), no: true });
    }

    /// Uses `other` after optionally consuming it, by a fetch or by an archive, and carries on
    /// whatever the use answers.
    #[derive(Payload)]
    struct UseAfter { other: ContractId<Counter>, consume_first: bool, archive: bool }
    #[choice(nonconsuming, controller(owner))]
    impl Choice for UseAfter {
        fn exercise(self, l: &dyn Ledger, _t: Counter) -> Update<()> {
            if self.consume_first { l.exercise(&self.other, Increment)?; }
            let _ = if self.archive { l.archive::<Counter>(&self.other) }
                    else { l.fetch::<Counter>(&self.other).map(|_| ()) };
            Ok(())
        }
    }

    /// A fetch and an archive are recorded whether or not the body reads their answer, so a use of
    /// an archived contract fails the command at Layer 1, whoever archived it.
    #[test]
    fn a_recorded_use_of_an_archived_contract_fails_the_command() {
        let l = MockLedger::new();
        let a = l.create_as(&[alice()], &Counter { owner: alice(), count: Int::new(0) }).unwrap();
        for (consume_first, archive) in [(true, false), (true, true), (false, false), (false, true)] {
            let other = l.create_as(&[alice()], &Counter { owner: alice(), count: Int::new(0) }).unwrap();
            if !consume_first { l.exercise_as(&[alice()], &other, Increment).unwrap(); }
            let err = l.exercise_as(&[alice()], &a, UseAfter { other: other.clone(), consume_first, archive })
                .unwrap_err();
            let want = if consume_first { "consumed earlier in this command" } else { "is archived" };
            assert!(err.contains(want), "{consume_first} {archive}: {err}");
        }
    }

    /// A consuming exercise of a contract an earlier command archived says so, though the
    /// exercise consumes it again before its body runs.
    #[test]
    fn a_consuming_exercise_of_an_archived_contract_names_the_earlier_archive() {
        let l = MockLedger::new();
        let o = l.create_as(&[alice()], &Counter { owner: alice(), count: Int::new(0) }).unwrap();
        l.archive_as::<Counter>(&[alice()], &o).unwrap();
        let err = l.exercise_as(&[alice()], &o, Increment).unwrap_err();
        assert!(err.contains("is archived"), "{err}");
    }

    /// Fetches `other` as a `Facility` and carries on whatever the fetch answers.
    #[derive(Payload)]
    struct TryFetchFacility { other: ContractId<Counter> }
    #[choice(nonconsuming, controller(owner))]
    impl Choice for TryFetchFacility {
        fn exercise(self, l: &dyn Ledger, _t: Counter) -> Update<bool> {
            // A counter's id claimed to name a facility, as Daml's `coerceContractId` claims; the
            // host's runtime template check is what refuses it.
            Ok(l.fetch::<Facility>(&self.other.clone().coerce()).is_err())
        }
    }

    /// The interpreter checks a fetch's stakeholders before its template, so a fetch by a
    /// non-stakeholder fails the command even when the contract is of another template, which
    /// alone a body could catch.
    #[test]
    fn a_fetch_by_a_non_stakeholder_is_fatal_before_the_template_check() {
        let l = MockLedger::new();
        let a = l.create_as(&[alice()], &Counter { owner: alice(), count: Int::new(0) }).unwrap();
        let mine = l.create_as(&[alice()], &Counter { owner: alice(), count: Int::new(1) }).unwrap();
        let bobs = l.create_as(&[bob()], &Counter { owner: bob(), count: Int::new(0) }).unwrap();
        assert!(l.exercise_as(&[alice()], &a, TryFetchFacility { other: mine }).unwrap());
        let err = l.exercise_as(&[alice()], &a, TryFetchFacility { other: bobs }).unwrap_err();
        assert!(err.contains("no authorizer is a stakeholder"), "{err}");
    }

    /// `Recur` nests without end; the mock stops it at the interpreter's depth, not with a stack
    /// overflow, and the stop fails the command.
    #[test]
    fn unbounded_recursion_stops_at_the_interpreters_depth() {
        let l = MockLedger::new();
        let a = l.create_as(&[alice()], &Counter { owner: alice(), count: Int::new(0) }).unwrap();
        let err = l.exercise_as(&[alice()], &a, Recur).unwrap_err();
        assert!(err.contains("max exercise depth 100 exceeded"), "{err}");
        assert_eq!(l.active::<Counter>().len(), 1);
    }

    #[test]
    fn increment_other_runs_the_nested_exercise_with_the_owners_authority() {
        let l = MockLedger::new();
        let a = l.create_as(&[alice()], &Counter { owner: alice(), count: Int::new(0) }).unwrap();
        let a2 = l.create_as(&[alice()], &Counter { owner: alice(), count: Int::new(7) }).unwrap();
        let next = l.exercise_as(&[alice()], &a, IncrementOther { other: a2.clone() }).unwrap();
        assert!(l.is_active(&a) && !l.is_active(&a2));
        assert_eq!(l.get::<Counter>(&next).unwrap().count, Int::new(8));
    }
}
