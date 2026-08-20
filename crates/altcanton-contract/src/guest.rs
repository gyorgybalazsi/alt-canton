//! Generates a guest's WIT exports from its `Template` and `Choice` types.
//!
//! A guest must answer seven exported functions, each of which receives a template name as a
//! string and has to recover the Rust type it names. Writing that by hand means writing the same
//! name up to seven times, and an omission is silent in four of the seven. See
//! `docs/superpowers/specs/2026-08-20-altcanton-guest-dispatch-codegen-design.md` §2.

/// True when two code refs name the same module, which is the text before the first `#`.
///
/// A ref with no `#` is its own module, matching `altcanton_execution::wire::split_code_ref`.
pub const fn same_module(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut i = 0;
    loop {
        let (a_done, b_done) = (i >= a.len(), i >= b.len());
        if a_done || b_done {
            return a_done && b_done;
        }
        let (x, y) = (a[i], b[i]);
        if x == b'#' || y == b'#' {
            return x == y;
        }
        if x != y {
            return false;
        }
        i += 1;
    }
}

/// Generates a guest's `HostLedger`, its `impl Guest` dispatch, and its `export!` call.
///
/// The four per-choice exports iterate `choices`, and the three per-template exports iterate the
/// union of `templates` and every listed choice's `Choice::Tpl`. So no template and no choice can
/// be known to one export and unknown to another.
///
/// `templates` lists what this package defines, never what it imports. A `const` assertion rejects
/// a type whose `CODE_REF` names another module.
///
/// The expansion declares `HostLedger` and `Component` in the calling crate, and it resolves the
/// generated bindings at `crate::bindings`.
///
/// ```ignore
/// altcanton_contract::guest! {
///     templates: [Counter],
///     choices:   [Increment, IncrementOther, Recur],
/// }
/// ```
// `crate::bindings` is deliberate: a `macro_rules!` expansion resolves `crate` against the crate it
// expands into, which is the guest crate holding the generated bindings. `$crate` would resolve to
// `altcanton-contract`, which has no such module outside tests. Never apply clippy's suggestion here.
#[allow(clippy::crate_in_macro_def)]
#[macro_export]
macro_rules! guest {
    (templates: [] $(, choices: [$($ignored:ty),* $(,)?])? $(,)?) => {
        compile_error!("guest! needs at least one template; list every template this package defines");
    };
    (templates: [$first:ty $(, $tpl:ty)* $(,)?] $(,)?) => {
        compile_error!("guest! needs a choices: list; write choices: [] if this package declares no choice");
    };
    (
        templates: [$first:ty $(, $tpl:ty)* $(,)?],
        choices:   [$($ch:ty),* $(,)?]
        $(,)?
    ) => {
        const _: () = {
            $(assert!(
                $crate::same_module(
                    <$tpl as $crate::Template>::CODE_REF,
                    <$first as $crate::Template>::CODE_REF,
                ),
                "guest!: a listed template belongs to another module"
            );)*
            $(assert!(
                $crate::same_module(
                    <<$ch as $crate::Choice>::Tpl as $crate::Template>::CODE_REF,
                    <$first as $crate::Template>::CODE_REF,
                ),
                "guest!: a listed choice's template belongs to another module"
            );)*
        };

        struct HostLedger;
        impl $crate::Ledger for HostLedger {
            fn create(&self, code_ref: &str, args: &[u8]) -> String {
                crate::bindings::alt::contract::ledger::create(code_ref, args)
            }
            fn fetch(&self, cid: &str) -> Result<Vec<u8>, String> {
                crate::bindings::alt::contract::ledger::fetch(cid)
            }
            fn exercise(&self, cid: &str, choice: &str, arg: &[u8]) -> Result<Vec<u8>, String> {
                crate::bindings::alt::contract::ledger::exercise(cid, choice, arg)
            }
            fn log(&self, msg: &str) {
                crate::bindings::alt::contract::ledger::log(msg)
            }
        }

        struct Component;
        impl crate::bindings::Guest for Component {
            fn exercise_choice(t: String, ca: Vec<u8>, c: String, a: Vec<u8>) -> Result<Vec<u8>, String> {
                $(if t == <<$ch as $crate::Choice>::Tpl as $crate::Template>::name()
                    && c == <$ch as $crate::Choice>::NAME
                {
                    return $crate::run_choice::<$ch>(&HostLedger, &ca, &a);
                })*
                Err(format!("no choice {c} on {t}"))
            }
            fn controllers(t: String, ca: Vec<u8>, c: String, a: Vec<u8>) -> Vec<String> {
                $(if t == <<$ch as $crate::Choice>::Tpl as $crate::Template>::name()
                    && c == <$ch as $crate::Choice>::NAME
                {
                    return $crate::choice_controllers::<$ch>(&ca, &a);
                })*
                Vec::new()
            }
            fn choice_observers(t: String, ca: Vec<u8>, c: String, a: Vec<u8>) -> Vec<String> {
                $(if t == <<$ch as $crate::Choice>::Tpl as $crate::Template>::name()
                    && c == <$ch as $crate::Choice>::NAME
                {
                    return $crate::choice_observers_of::<$ch>(&ca, &a);
                })*
                Vec::new()
            }
            fn consuming(t: String, c: String) -> bool {
                $(if t == <<$ch as $crate::Choice>::Tpl as $crate::Template>::name()
                    && c == <$ch as $crate::Choice>::NAME
                {
                    return $crate::choice_consuming::<$ch>();
                })*
                false
            }
            fn signatories(t: String, ca: Vec<u8>) -> Vec<String> {
                if t == <$first as $crate::Template>::name() {
                    return $crate::tpl_signatories::<$first>(&ca);
                }
                $(if t == <$tpl as $crate::Template>::name() {
                    return $crate::tpl_signatories::<$tpl>(&ca);
                })*
                $(if t == <<$ch as $crate::Choice>::Tpl as $crate::Template>::name() {
                    return $crate::tpl_signatories::<<$ch as $crate::Choice>::Tpl>(&ca);
                })*
                Vec::new()
            }
            fn observers(t: String, ca: Vec<u8>) -> Vec<String> {
                if t == <$first as $crate::Template>::name() {
                    return $crate::tpl_observers::<$first>(&ca);
                }
                $(if t == <$tpl as $crate::Template>::name() {
                    return $crate::tpl_observers::<$tpl>(&ca);
                })*
                $(if t == <<$ch as $crate::Choice>::Tpl as $crate::Template>::name() {
                    return $crate::tpl_observers::<<$ch as $crate::Choice>::Tpl>(&ca);
                })*
                Vec::new()
            }
            fn precond(t: String, ca: Vec<u8>) -> Result<(), String> {
                if t == <$first as $crate::Template>::name() {
                    return $crate::tpl_precond::<$first>(&ca);
                }
                $(if t == <$tpl as $crate::Template>::name() {
                    return $crate::tpl_precond::<$tpl>(&ca);
                })*
                $(if t == <<$ch as $crate::Choice>::Tpl as $crate::Template>::name() {
                    return $crate::tpl_precond::<<$ch as $crate::Choice>::Tpl>(&ca);
                })*
                Err(format!("unknown template {t}"))
            }
        }

        crate::bindings::export!(Component with_types_in crate::bindings);
    };
}

#[cfg(test)]
mod tests {

    use crate::bindings::Guest as _;
    use crate::{Choice, Ledger, Party, Template, encode};
    use serde::{Deserialize, Serialize};

    #[derive(Serialize, Deserialize)]
    pub struct Counter { pub owner: String, pub count: i64 }
    impl Template for Counter {
        const CODE_REF: &'static str = "demo#Counter";
        fn signatories(&self) -> Vec<Party> { vec![self.owner.clone()] }
        fn observers(&self) -> Vec<Party> { vec!["watcher".to_string()] }
        fn precond(&self) -> Result<(), String> {
            if self.count < 0 { Err("count must be >= 0".into()) } else { Ok(()) }
        }
    }

    /// A template with no choices, so it reaches the table only through `templates`.
    #[derive(Serialize, Deserialize)]
    pub struct Note { pub owner: String }
    impl Template for Note {
        const CODE_REF: &'static str = "demo#Note";
        fn signatories(&self) -> Vec<Party> { vec![self.owner.clone()] }
    }

    #[derive(Serialize, Deserialize)]
    pub struct Bump;
    impl Choice for Bump {
        type Tpl = Counter;
        const NAME: &'static str = "Bump";
        const CONSUMING: bool = true;
        fn controllers(&self, t: &Counter) -> Vec<Party> { vec![t.owner.clone()] }
        fn choice_observers(&self, _t: &Counter) -> Vec<Party> { vec!["peer".to_string()] }
        fn exercise(self, _l: &dyn Ledger, _t: Counter) -> Result<Vec<u8>, String> { Ok(Vec::new()) }
    }

    /// Known to the macro only through `Tick::Tpl`, never listed in `templates:`. Covers the
    /// third per-template repetition group, which the other fixtures never reach because
    /// `Counter` (the only `Choice::Tpl` in play elsewhere) is also listed directly.
    #[derive(Serialize, Deserialize)]
    pub struct Ping { pub owner: String }
    impl Template for Ping {
        const CODE_REF: &'static str = "demo#Ping";
        fn signatories(&self) -> Vec<Party> { vec![self.owner.clone()] }
        fn observers(&self) -> Vec<Party> { vec!["listener".to_string()] }
        fn precond(&self) -> Result<(), String> {
            if self.owner.is_empty() { Err("owner required".into()) } else { Ok(()) }
        }
    }

    #[derive(Serialize, Deserialize)]
    pub struct Tick;
    impl Choice for Tick {
        type Tpl = Ping;
        const NAME: &'static str = "Tick";
        const CONSUMING: bool = false;
        fn controllers(&self, t: &Ping) -> Vec<Party> { vec![t.owner.clone()] }
        fn exercise(self, _l: &dyn Ledger, _t: Ping) -> Result<Vec<u8>, String> { Ok(Vec::new()) }
    }

    crate::guest! {
        templates: [Counter, Note],
        choices:   [Bump, Tick],
    }

    fn counter_args() -> Vec<u8> { encode(&Counter { owner: "alice".into(), count: 1 }) }

    #[test]
    fn every_per_choice_export_answers_for_a_listed_choice() {
        let (ca, a) = (counter_args(), encode(&Bump));
        assert!(Component::consuming("Counter".into(), "Bump".into()));
        assert_eq!(
            Component::controllers("Counter".into(), ca.clone(), "Bump".into(), a.clone()),
            vec!["alice".to_string()]
        );
        assert_eq!(
            Component::choice_observers("Counter".into(), ca.clone(), "Bump".into(), a.clone()),
            vec!["peer".to_string()]
        );
        assert!(Component::exercise_choice("Counter".into(), ca, "Bump".into(), a).is_ok());
    }

    #[test]
    fn every_per_template_export_answers_for_a_listed_template() {
        let ca = counter_args();
        assert_eq!(Component::signatories("Counter".into(), ca.clone()), vec!["alice".to_string()]);
        assert_eq!(Component::observers("Counter".into(), ca.clone()), vec!["watcher".to_string()]);
        assert_eq!(Component::precond("Counter".into(), ca), Ok(()));
    }

    #[test]
    fn a_template_known_only_through_a_choices_tpl_still_gets_its_rows() {
        let pa = encode(&Ping { owner: "carol".into() });
        assert_eq!(Component::signatories("Ping".into(), pa.clone()), vec!["carol".to_string()]);
        assert_eq!(Component::observers("Ping".into(), pa.clone()), vec!["listener".to_string()]);
        assert_eq!(Component::precond("Ping".into(), pa), Ok(()));
    }

    #[test]
    fn a_template_with_no_choices_still_gets_its_rows() {
        let ca = encode(&Note { owner: "bob".into() });
        assert_eq!(Component::signatories("Note".into(), ca.clone()), vec!["bob".to_string()]);
        assert_eq!(Component::observers("Note".into(), ca.clone()), Vec::<String>::new());
        assert_eq!(Component::precond("Note".into(), ca), Ok(()));
    }

    #[test]
    fn precond_still_reports_an_author_failure() {
        let ca = encode(&Counter { owner: "alice".into(), count: -1 });
        assert_eq!(Component::precond("Counter".into(), ca), Err("count must be >= 0".to_string()));
    }

    #[test]
    fn an_unknown_template_is_rejected_by_precond_and_named() {
        let err = Component::precond("Nope".into(), counter_args()).unwrap_err();
        assert!(err.contains("Nope"), "message should name the template, got: {err}");
    }

    #[test]
    fn an_unknown_choice_is_rejected_by_exercise_choice_and_named() {
        let err = Component::exercise_choice("Counter".into(), counter_args(), "Ghost".into(), b"null".to_vec())
            .unwrap_err();
        assert!(err.contains("Ghost"), "message should name the choice, got: {err}");
    }

    // Sub-project 2 gives these five exports an error channel. Pinning today's answers makes that
    // change visible in a diff. See the spec, §9.1 and §14 item 1.
    #[test]
    fn the_five_channelless_exports_stay_silent_for_now() {
        let (ca, a) = (counter_args(), encode(&Bump));
        assert_eq!(Component::signatories("Nope".into(), ca.clone()), Vec::<String>::new());
        assert_eq!(Component::observers("Nope".into(), ca.clone()), Vec::<String>::new());
        assert_eq!(
            Component::controllers("Counter".into(), ca.clone(), "Ghost".into(), a.clone()),
            Vec::<String>::new()
        );
        assert_eq!(
            Component::choice_observers("Counter".into(), ca, "Ghost".into(), a),
            Vec::<String>::new()
        );
        assert!(!Component::consuming("Counter".into(), "Ghost".into()));
    }

    #[test]
    fn same_module_separates_packages() {
        assert!(super::same_module("demo#Counter", "demo#Note"));
        assert!(super::same_module("solo", "solo"));
        assert!(!super::same_module("counter#C", "count#C"));
        assert!(!super::same_module("demo#C", "otherpkg#C"));
        assert!(!super::same_module("demo#C", "demo2#C"));
    }
}
