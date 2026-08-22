//! Generates a guest's WIT exports from its `Template` and `Choice` types.
//!
//! A guest must answer seven exported functions, each of which receives a code ref and has to
//! recover the Rust type it names. Writing that by hand means writing the same name up to seven
//! times, and an omission used to be silent in five of the seven. See
//! `docs/superpowers/specs/2026-08-20-altcanton-guest-dispatch-codegen-design.md` §2.
//!
//! All seven now carry an error channel, so a derived table reports the key it does not know. A
//! hand-written table can still answer emptily, because its author chooses what each fall-through
//! returns. `adversarial-guests/probes` does exactly that, on purpose.

/// Byte equality, usable in a `const` assertion. `str::eq` is not const on this
/// toolchain, which is why this exists.
pub const fn str_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// How many entries of `listed` hold this template key. The dispatch key is
/// unique when the answer is one.
pub const fn count_pair(listed: &[(&str, &str)], module: &str, name: &str) -> usize {
    let mut count = 0;
    let mut i = 0;
    while i < listed.len() {
        if str_eq(listed[i].0, module) && str_eq(listed[i].1, name) {
            count += 1;
        }
        i += 1;
    }
    count
}

/// The same, for a choice key.
pub const fn count_triple(
    listed: &[(&str, &str, &str)], module: &str, name: &str, choice: &str,
) -> usize {
    let mut count = 0;
    let mut i = 0;
    while i < listed.len() {
        if str_eq(listed[i].0, module) && str_eq(listed[i].1, name) && str_eq(listed[i].2, choice) {
            count += 1;
        }
        i += 1;
    }
    count
}

/// Marks a template as listed by one particular `guest!` invocation.
///
/// The macro implements it for every listed template, then asserts the bound for every listed
/// choice's `Choice::Tpl`. That is what makes the list type-level. A string comparison would let
/// two different Rust types with the same `MODULE` and `NAME` satisfy each other, and then one
/// export family would answer as one type while another answered as the other. Never implement
/// this by hand.
///
/// **The type parameter is what makes this work across crates.** A component crate that merely
/// imports its templates cannot write `impl Listed for Token`: the trait is foreign and so is the
/// type, which the orphan rule rejects with `E0117`. `impl ListedIn<AltcantonGuest> for Token`
/// names a local type in the parameter position, which the rule permits. So a package's templates
/// can live in a plain library crate that a guest and another package both import, and guard 4
/// keeps checking type identity rather than comparing two strings.
pub trait ListedIn<G> {}

/// Generates a guest's `HostLedger`, its `impl Guest` dispatch, and its `export!` call.
///
/// The four per-choice exports iterate `choices`; the three per-template exports iterate
/// `templates`. Five guards keep the two lists honest: every listed template belongs to the package
/// this crate's `module!` declares, every listed choice's template has a row in `templates:`, no two
/// templates share a dispatch key, no two choices share one, and every listed choice's template is
/// itself listed by type identity. The first four are `const`-evaluated assertions; the fifth is a
/// trait bound.
///
/// Guard 1b exists because `ListedIn` can be implemented by hand, where the bare `Listed` could not.
/// It asks by dispatch key what guard 4 asks by type identity, so a hand-written marker cannot
/// export choice keys for a template the package never lists.
///
/// **The calling crate must declare `module!`**, even when every template it lists is defined in
/// another crate. Guard 1 reads that declaration.
///
/// A duplicate `match` arm is *not* what catches a colliding key. rustc suppresses
/// `unreachable_patterns` for code expanded from a macro defined in another crate, which every
/// guest is, so `#[deny(unreachable_patterns)]` inside this expansion would be inert. A
/// const-evaluation panic is a hard error and crosses the crate boundary. See the design spec §7.5.
///
/// `templates` lists what this **package** defines, never what another package defines. A component
/// crate that merely imports its package's templates from a library crate still lists them — that is
/// the cross-package shape, and `example-contracts/token` is it.
///
/// The expansion declares `HostLedger`, `Component` and `AltcantonGuest` in the calling crate, and
/// it resolves the generated bindings at `crate::bindings`.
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
        /// Names this `guest!` invocation, so `ListedIn` can carry a type local to the calling
        /// crate and the orphan rule permits listing another crate's template.
        struct AltcantonGuest;
        impl $crate::ListedIn<AltcantonGuest> for $first {}
        $(impl $crate::ListedIn<AltcantonGuest> for $tpl {})*

        const _: () = {
            const TPL_KEYS: &[(&str, &str)] = &[
                (<$first as $crate::Template>::MODULE, <$first as $crate::Template>::NAME),
                $((<$tpl as $crate::Template>::MODULE, <$tpl as $crate::Template>::NAME),)*
            ];
            const CHOICE_KEYS: &[(&str, &str, &str)] = &[
                $((<<$ch as $crate::Choice>::Tpl as $crate::Template>::MODULE,
                   <<$ch as $crate::Choice>::Tpl as $crate::Template>::NAME,
                   <$ch as $crate::Choice>::NAME),)*
            ];

            // 1. every listed template belongs to the package this crate declares.
            //
            //    Compared against `crate::__ALTCANTON_MODULE`, not against the first listed
            //    template. Comparing against the first left the first itself unchecked, and while
            //    the marker was the bare `Listed` the orphan rule covered that gap by accident:
            //    `impl Listed for X` needed a local `X`, so a foreign template could not be listed
            //    at all. `ListedIn<AltcantonGuest>` removes that accident on purpose, so the guard
            //    has to state the rule itself. See the cross-package design spec §4.
            //
            //    This is why every crate invoking `guest!` declares `module!`, including one whose
            //    templates all come from a library crate. A missing declaration reports
            //    `cannot find value '__ALTCANTON_MODULE' in the crate root`, the same error
            //    `#[template]` already gives.
            assert!(
                $crate::str_eq(<$first as $crate::Template>::MODULE, crate::__ALTCANTON_MODULE),
                concat!("guest!: ", stringify!($first),
                        " belongs to a different package than this crate's module!() declares")
            );
            $(assert!(
                $crate::str_eq(<$tpl as $crate::Template>::MODULE, crate::__ALTCANTON_MODULE),
                concat!("guest!: ", stringify!($tpl),
                        " belongs to a different package than this crate's module!() declares")
            );)*

            // 1b. every listed choice's template has a row in `templates:`.
            //
            //     Guard 4 below asks the same question by type identity, through a trait bound. This
            //     asks it by dispatch key, through a `const`, and the difference is what makes it
            //     worth having: guard 4's bound is satisfiable by hand.
            //     `ListedIn<AltcantonGuest>` takes a type parameter local to the calling crate,
            //     which is what lets a component list a library crate's templates — and which also
            //     makes `impl ListedIn<AltcantonGuest> for Whatever {}` a line anyone can write. The
            //     bare `Listed` it replaced could not be written: it needed a local type, and the
            //     orphan rule rejected the rest with `E0117`.
            //
            //     So without this, a crate could hand-write the marker for a template it never
            //     lists and export that template's choice keys anyway. `exercise_choice` and
            //     `controllers` would answer for `("demo", "Hidden", "Poke")` while `signatories`
            //     and `precond` had no row for `("demo", "Hidden")` — the exact incoherence guard 4
            //     exists to prevent, and the reason the per-template exports were allowed to drop
            //     their union with `Choice::Tpl`.
            //
            //     Membership subsumes a module comparison: guard 1 already pins every listed
            //     template to this crate's `module!`, so a choice's template that is listed is in
            //     this package by construction. It does **not** subsume guard 4, which separates
            //     two distinct Rust types that share one key.
            //
            //     **One member of this family stays open, and no guard closes it.** A twin type
            //     whose marker is hand-written passes both: guard 1b because the twin's *key* is
            //     listed, guard 4 because the impl exists. The component then answers the
            //     per-template exports as one type and the per-choice exports as the other.
            //     Separating them needs type identity, type identity needs a trait bound, and the
            //     trait must be implementable in the guest crate or the cross-package pattern stops
            //     working. Issue #38 carries it. Do not add a sixth guard here expecting to close
            //     it — measure first.
            //
            //     The test is `>= 1`, not `== 1`, on purpose. Guard 2 owns uniqueness, and it runs
            //     after this one. With `== 1` a template listed *twice* failed here instead, and the
            //     message told the author to add a row they already had.
            //
            //     Found by review of PR #35, in three passes: the cross-package half, the
            //     same-package half, then the conflation with guard 2.
            $(assert!(
                $crate::count_pair(
                    TPL_KEYS,
                    <<$ch as $crate::Choice>::Tpl as $crate::Template>::MODULE,
                    <<$ch as $crate::Choice>::Tpl as $crate::Template>::NAME,
                ) >= 1,
                concat!("guest!: ", stringify!($ch),
                        "'s template is not listed in templates:, so this package would answer for \
                         its choices and not for the template itself")
            );)*

            // 2. no two listed templates share a dispatch key.
            assert!(
                $crate::count_pair(TPL_KEYS,
                    <$first as $crate::Template>::MODULE,
                    <$first as $crate::Template>::NAME) == 1,
                concat!("guest!: ", stringify!($first),
                        " shares its MODULE and NAME with another listed template")
            );
            $(assert!(
                $crate::count_pair(TPL_KEYS,
                    <$tpl as $crate::Template>::MODULE,
                    <$tpl as $crate::Template>::NAME) == 1,
                concat!("guest!: ", stringify!($tpl),
                        " shares its MODULE and NAME with another listed template")
            );)*

            // 3. no two listed choices share a dispatch key.
            $(assert!(
                $crate::count_triple(CHOICE_KEYS,
                    <<$ch as $crate::Choice>::Tpl as $crate::Template>::MODULE,
                    <<$ch as $crate::Choice>::Tpl as $crate::Template>::NAME,
                    <$ch as $crate::Choice>::NAME) == 1,
                concat!("guest!: ", stringify!($ch),
                        " shares its template and NAME with another listed choice")
            );)*

            // 4. every listed choice's template is itself listed, by type identity
            //    rather than by name. This is what makes the per-template list
            //    sufficient, so the exports need no union with Choice::Tpl.
            //    Two distinct Rust types can share a MODULE and a NAME, because
            //    `#[template]` derives NAME from the identifier and two modules of
            //    one crate can each define a `Counter`. A key comparison would
            //    accept the wrong one, and then one export family would answer as
            //    one type while another answered as the other.
            const fn listed<T: $crate::ListedIn<AltcantonGuest>>() {}
            $(listed::<<$ch as $crate::Choice>::Tpl>();)*
        };

        struct HostLedger;
        impl $crate::Ledger for HostLedger {
            fn create(&self, module: &str, name: &str, args: &[u8]) -> String {
                crate::bindings::alt::contract::ledger::create(
                    &crate::bindings::CodeRef { module: module.to_string(), name: name.to_string() },
                    args,
                )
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
            fn exercise_choice(code: crate::bindings::CodeRef, ca: Vec<u8>, c: String, a: Vec<u8>) -> Result<Vec<u8>, String> {
                match (code.module.as_str(), code.name.as_str(), c.as_str()) {
                    $((<<$ch as $crate::Choice>::Tpl as $crate::Template>::MODULE,
                       <<$ch as $crate::Choice>::Tpl as $crate::Template>::NAME,
                       <$ch as $crate::Choice>::NAME)
                        => $crate::run_choice::<$ch>(&HostLedger, &ca, &a),)*
                    _ => Err(format!("no choice {c}")),
                }
            }
            fn controllers(code: crate::bindings::CodeRef, ca: Vec<u8>, c: String, a: Vec<u8>) -> Result<Vec<String>, String> {
                match (code.module.as_str(), code.name.as_str(), c.as_str()) {
                    $((<<$ch as $crate::Choice>::Tpl as $crate::Template>::MODULE,
                       <<$ch as $crate::Choice>::Tpl as $crate::Template>::NAME,
                       <$ch as $crate::Choice>::NAME)
                        => $crate::choice_controllers::<$ch>(&ca, &a),)*
                    _ => Err(format!("no choice {c}")),
                }
            }
            fn choice_observers(code: crate::bindings::CodeRef, ca: Vec<u8>, c: String, a: Vec<u8>) -> Result<Vec<String>, String> {
                match (code.module.as_str(), code.name.as_str(), c.as_str()) {
                    $((<<$ch as $crate::Choice>::Tpl as $crate::Template>::MODULE,
                       <<$ch as $crate::Choice>::Tpl as $crate::Template>::NAME,
                       <$ch as $crate::Choice>::NAME)
                        => $crate::choice_observers_of::<$ch>(&ca, &a),)*
                    _ => Err(format!("no choice {c}")),
                }
            }
            fn consuming(code: crate::bindings::CodeRef, c: String) -> Result<bool, String> {
                match (code.module.as_str(), code.name.as_str(), c.as_str()) {
                    $((<<$ch as $crate::Choice>::Tpl as $crate::Template>::MODULE,
                       <<$ch as $crate::Choice>::Tpl as $crate::Template>::NAME,
                       <$ch as $crate::Choice>::NAME)
                        => Ok($crate::choice_consuming::<$ch>()),)*
                    _ => Err(format!("no choice {c}")),
                }
            }
            fn signatories(code: crate::bindings::CodeRef, ca: Vec<u8>) -> Result<Vec<String>, String> {
                match (code.module.as_str(), code.name.as_str()) {
                    (<$first as $crate::Template>::MODULE, <$first as $crate::Template>::NAME)
                        => $crate::tpl_signatories::<$first>(&ca),
                    $((<$tpl as $crate::Template>::MODULE, <$tpl as $crate::Template>::NAME)
                        => $crate::tpl_signatories::<$tpl>(&ca),)*
                    _ => Err("unknown template".to_string()),
                }
            }
            fn observers(code: crate::bindings::CodeRef, ca: Vec<u8>) -> Result<Vec<String>, String> {
                match (code.module.as_str(), code.name.as_str()) {
                    (<$first as $crate::Template>::MODULE, <$first as $crate::Template>::NAME)
                        => $crate::tpl_observers::<$first>(&ca),
                    $((<$tpl as $crate::Template>::MODULE, <$tpl as $crate::Template>::NAME)
                        => $crate::tpl_observers::<$tpl>(&ca),)*
                    _ => Err("unknown template".to_string()),
                }
            }
            fn precond(code: crate::bindings::CodeRef, ca: Vec<u8>) -> Result<(), String> {
                match (code.module.as_str(), code.name.as_str()) {
                    (<$first as $crate::Template>::MODULE, <$first as $crate::Template>::NAME)
                        => $crate::tpl_precond::<$first>(&ca),
                    $((<$tpl as $crate::Template>::MODULE, <$tpl as $crate::Template>::NAME)
                        => $crate::tpl_precond::<$tpl>(&ca),)*
                    _ => Err("unknown template".to_string()),
                }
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
    #[crate::template]
    impl Template for Counter {
        fn signatories(&self) -> Vec<Party> { vec![self.owner.clone()] }
        fn observers(&self) -> Vec<Party> { vec!["watcher".to_string()] }
        fn precond(&self) -> Result<(), String> {
            if self.count < 0 { Err("count must be >= 0".into()) } else { Ok(()) }
        }
    }

    /// A template with no choices, so it reaches the table only through `templates`.
    #[derive(Serialize, Deserialize)]
    pub struct Note { pub owner: String }
    #[crate::template]
    impl Template for Note {
        fn signatories(&self) -> Vec<Party> { vec![self.owner.clone()] }
    }

    #[derive(Serialize, Deserialize)]
    pub struct Bump;
    #[crate::choice]
    impl Choice for Bump {
        type Tpl = Counter;
        const CONSUMING: bool = true;
        fn controllers(&self, t: &Counter) -> Vec<Party> { vec![t.owner.clone()] }
        fn choice_observers(&self, _t: &Counter) -> Vec<Party> { vec!["peer".to_string()] }
        fn exercise(self, _l: &dyn Ledger, _t: Counter) -> Result<Vec<u8>, String> { Ok(Vec::new()) }
    }

    /// Reached through `Tick::Tpl` as well as through `templates:`. Guard 4 requires
    /// the second: a choice's template must be listed, by type.
    #[derive(Serialize, Deserialize)]
    pub struct Ping { pub owner: String }
    #[crate::template]
    impl Template for Ping {
        fn signatories(&self) -> Vec<Party> { vec![self.owner.clone()] }
        fn observers(&self) -> Vec<Party> { vec!["listener".to_string()] }
        fn precond(&self) -> Result<(), String> {
            if self.owner.is_empty() { Err("owner required".into()) } else { Ok(()) }
        }
    }

    #[derive(Serialize, Deserialize)]
    pub struct Tick;
    #[crate::choice]
    impl Choice for Tick {
        type Tpl = Ping;
        const CONSUMING: bool = false;
        fn controllers(&self, t: &Ping) -> Vec<Party> { vec![t.owner.clone()] }
        fn exercise(self, _l: &dyn Ledger, _t: Ping) -> Result<Vec<u8>, String> { Ok(Vec::new()) }
    }

    crate::guest! {
        templates: [Counter, Note, Ping],
        choices:   [Bump, Tick],
    }

    fn counter_args() -> Vec<u8> { encode(&Counter { owner: "alice".into(), count: 1 }) }

    fn demo(name: &str) -> crate::bindings::CodeRef {
        crate::bindings::CodeRef { module: "demo".into(), name: name.into() }
    }
    /// A matching template name under a module this guest does not define.
    fn foreign(name: &str) -> crate::bindings::CodeRef {
        crate::bindings::CodeRef { module: "other".into(), name: name.into() }
    }

    #[test]
    fn every_per_choice_export_answers_for_a_listed_choice() {
        let (ca, a) = (counter_args(), encode(&Bump));
        assert_eq!(Component::consuming(demo("Counter"), "Bump".into()), Ok(true));
        assert_eq!(
            Component::controllers(demo("Counter"), ca.clone(), "Bump".into(), a.clone()),
            Ok(vec!["alice".to_string()])
        );
        assert_eq!(
            Component::choice_observers(demo("Counter"), ca.clone(), "Bump".into(), a.clone()),
            Ok(vec!["peer".to_string()])
        );
        assert!(Component::exercise_choice(demo("Counter"), ca, "Bump".into(), a).is_ok());
    }

    #[test]
    fn every_per_template_export_answers_for_a_listed_template() {
        let ca = counter_args();
        assert_eq!(Component::signatories(demo("Counter"), ca.clone()), Ok(vec!["alice".to_string()]));
        assert_eq!(Component::observers(demo("Counter"), ca.clone()), Ok(vec!["watcher".to_string()]));
        assert_eq!(Component::precond(demo("Counter"), ca), Ok(()));
    }

    /// A template a choice reaches through `Choice::Tpl` is now also listed, and it
    /// answers on all three per-template exports. Guard 4 is what forces the listing.
    #[test]
    fn a_choices_template_is_listed_and_answers() {
        let pa = encode(&Ping { owner: "carol".into() });
        assert_eq!(Component::signatories(demo("Ping"), pa.clone()), Ok(vec!["carol".to_string()]));
        assert_eq!(Component::observers(demo("Ping"), pa.clone()), Ok(vec!["listener".to_string()]));
        assert_eq!(Component::precond(demo("Ping"), pa), Ok(()));
    }

    #[test]
    fn a_template_with_no_choices_still_gets_its_rows() {
        let ca = encode(&Note { owner: "bob".into() });
        assert_eq!(Component::signatories(demo("Note"), ca.clone()), Ok(vec!["bob".to_string()]));
        assert_eq!(Component::observers(demo("Note"), ca.clone()), Ok(Vec::<String>::new()));
        assert_eq!(Component::precond(demo("Note"), ca), Ok(()));
    }

    #[test]
    fn precond_still_reports_an_author_failure() {
        let ca = encode(&Counter { owner: "alice".into(), count: -1 });
        assert_eq!(Component::precond(demo("Counter"), ca), Err("count must be >= 0".to_string()));
    }

    /// A guest never names the code ref, because the host prefix carries it. So
    /// these assert the bare message, and `error_kinds.rs` asserts the composed one.
    #[test]
    fn an_unknown_template_is_rejected_by_precond() {
        assert_eq!(Component::precond(demo("Nope"), counter_args()), Err("unknown template".into()));
    }

    #[test]
    fn an_unknown_choice_is_rejected_by_exercise_choice_and_named() {
        let err = Component::exercise_choice(demo("Counter"), counter_args(), "Ghost".into(), b"null".to_vec())
            .unwrap_err();
        assert_eq!(err, "no choice Ghost");
    }

    /// The module is part of the dispatch key, so a matching name under another
    /// module must not answer.
    #[test]
    fn a_foreign_module_is_rejected_by_precond() {
        assert_eq!(Component::precond(foreign("Counter"), counter_args()), Err("unknown template".into()));
    }

    #[test]
    fn a_foreign_module_is_rejected_by_exercise_choice() {
        let (ca, a) = (counter_args(), encode(&Bump));
        assert!(Component::exercise_choice(foreign("Counter"), ca, "Bump".into(), a).is_err());
    }

    #[test]
    fn a_foreign_module_is_rejected_by_signatories() {
        assert_eq!(
            Component::signatories(foreign("Counter"), counter_args()),
            Err("unknown template".into())
        );
    }

    #[test]
    fn a_foreign_module_is_rejected_by_consuming() {
        assert_eq!(
            Component::consuming(foreign("Counter"), "Bump".into()),
            Err("no choice Bump".into())
        );
    }

    /// A known module with an unknown template name, on a per-choice export. The
    /// dispatch key is a triple, so this falls through the same arm as an unknown
    /// choice, and the guest cannot separate the two. Only the host's code ref
    /// prefix does, which is why the message names the choice rather than both.
    #[test]
    fn an_unknown_template_is_rejected_by_controllers() {
        let (ca, a) = (counter_args(), encode(&Bump));
        assert_eq!(
            Component::controllers(demo("Nope"), ca, "Bump".into(), a),
            Err("no choice Bump".into())
        );
    }

    // These five exports had no error channel until the codegen spec's §14 item 1.
    // Each answered emptily for a key it did not know, and the host could not tell
    // that apart from an author who computed no parties. The test this replaces was
    // written to pin that silence, so this rename is the change made visible.
    #[test]
    fn the_five_exports_report_a_key_they_do_not_know() {
        let (ca, a) = (counter_args(), encode(&Bump));
        assert_eq!(Component::signatories(demo("Nope"), ca.clone()), Err("unknown template".into()));
        assert_eq!(Component::observers(demo("Nope"), ca.clone()), Err("unknown template".into()));
        assert_eq!(
            Component::controllers(demo("Counter"), ca.clone(), "Ghost".into(), a.clone()),
            Err("no choice Ghost".into())
        );
        assert_eq!(
            Component::choice_observers(demo("Counter"), ca, "Ghost".into(), a),
            Err("no choice Ghost".into())
        );
        assert_eq!(Component::consuming(demo("Counter"), "Ghost".into()), Err("no choice Ghost".into()));
    }

    /// The decode failure the four list exports used to swallow. `Bump` is a
    /// listed choice, so this reaches its arm and fails inside the helper rather
    /// than falling through. Before the change it answered an empty list, which
    /// the host reported as an author who computed no parties.
    #[test]
    fn an_undecodable_choice_argument_is_reported_not_swallowed() {
        let err = Component::controllers(demo("Counter"), counter_args(), "Bump".into(), b"[]".to_vec())
            .unwrap_err();
        assert!(err.contains("expected"), "message should carry the decode fault, got: {err}");
    }

    #[test]
    fn str_eq_separates_a_prefix_collision() {
        assert!(super::str_eq("counter", "counter"));
        assert!(!super::str_eq("counter", "count"));
        assert!(!super::str_eq("count", "counter"));
        assert!(!super::str_eq("demo", "demo2"));
    }

    /// Zero, one, more than one — the three answers guard 2 and guard 3 tell apart.
    #[test]
    fn a_derived_template_takes_its_name_from_the_identifier_and_its_module_from_the_crate() {
        assert_eq!((Counter::MODULE, Counter::NAME), ("demo", "Counter"));
        assert_eq!((Note::MODULE, Note::NAME), ("demo", "Note"));
        assert_eq!((Ping::MODULE, Ping::NAME), ("demo", "Ping"));
    }

    #[test]
    fn a_derived_choice_takes_its_name_and_keeps_its_template_and_consuming_flag() {
        assert_eq!(<Bump as Choice>::NAME, "Bump");
        assert_eq!(<Tick as Choice>::NAME, "Tick");
        // A tuple, not two `assert!`s: clippy rejects an assertion over a constant.
        assert_eq!(
            (<Bump as Choice>::CONSUMING, <Tick as Choice>::CONSUMING),
            (true, false)
        );
        // `type Tpl` still pairs a choice with its template, which is what guard 4 reads.
        fn pairs<C: Choice<Tpl = Counter>>() {}
        pairs::<Bump>();
    }

    #[test]
    fn count_pair_and_count_triple_distinguish_absent_unique_and_duplicated() {
        let tpls = [("m", "T"), ("m", "U"), ("m", "T")];
        assert_eq!(super::count_pair(&tpls, "m", "U"), 1);
        assert_eq!(super::count_pair(&tpls, "m", "T"), 2);
        assert_eq!(super::count_pair(&tpls, "m", "Nope"), 0);
        let chs = [("m", "T", "Go"), ("m", "T", "Go"), ("m", "U", "Go")];
        assert_eq!(super::count_triple(&chs, "m", "U", "Go"), 1);
        assert_eq!(super::count_triple(&chs, "m", "T", "Go"), 2);
        assert_eq!(super::count_triple(&chs, "m", "T", "Stop"), 0);
    }
}
