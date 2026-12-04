#![cfg_attr(not(test), no_std)]

use altcanton_contract::prelude::*;

#[allow(warnings)]
mod bindings;

// ---- the author's contract ----
#[template(signatory(owner), ensure(count >= 0, "count must be >= 0"))]
pub struct Counter { pub owner: Party, pub count: Int }

#[derive(Payload)]
pub struct Increment;
#[choice(controller(owner))]
impl Choice for Increment {
    fn exercise(self, l: &dyn Ledger, t: Counter) -> Update<ContractId> {
        l.create(&Counter { count: t.count + 1, ..t })
    }
}

/// `other` is a contract id, and the type now says so. A `Party` here would compile
/// before this change.
#[derive(Payload)]
pub struct IncrementOther { pub other: ContractId }
#[choice(nonconsuming, controller(owner))]
impl Choice for IncrementOther {
    fn exercise(self, l: &dyn Ledger, _t: Counter) -> Update<ContractId> {
        l.exercise(&self.other, Increment)    // nested exercise; result threaded back
    }
}

#[derive(Payload)]
pub struct Recur;
#[choice(nonconsuming, controller(owner))]
impl Choice for Recur {
    fn exercise(self, l: &dyn Ledger, t: Counter) -> Update<ContractId> {
        let child = l.create(&Counter { owner: t.owner, count: t.count })?;
        l.exercise(&child, Recur)                   // unbounded recursion
    }
}

altcanton_contract::guest! {
    module: "counter",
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
        assert!(<Increment as Choice>::CONSUMING);
        assert!(!<IncrementOther as Choice>::CONSUMING);
        assert!(!<Recur as Choice>::CONSUMING);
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
