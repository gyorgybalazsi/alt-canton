//! The contract-author surface. It is `no_std` plus `alloc`, and so is every guest built on it:
//! a guest that reaches for `std::time`, `std::collections::HashMap` or any other piece of std
//! fails to compile, and a component that imports anything but `alt:contract/ledger` is refused
//! when a participant loads it (`altcanton_execution::admission`). PR #221 records why.
#![cfg_attr(not(test), no_std)]

extern crate alloc;
// A native build of a guest (the workspace build, and its tests) still needs std's panic handler
// and allocator. Linking std here supplies them without putting `std` in the guest's own scope.
#[cfg(all(not(test), not(target_arch = "wasm32")))]
extern crate std;

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
mod runtime;

/// What a contract body needs from `alloc`, which a `no_std` crate's prelude lacks.
/// Write `use altcanton_contract::prelude::*;` at the top of a guest.
pub mod prelude {
    pub use alloc::borrow::ToOwned;
    pub use alloc::boxed::Box;
    pub use alloc::collections::{BTreeMap, BTreeSet};
    pub use alloc::string::{String, ToString};
    pub use alloc::vec::Vec;
    pub use alloc::{format, vec};
    pub use crate::Int;
}

/// The paths `guest!` and `#[derive(Payload)]` expand to. Not for authors.
#[doc(hidden)]
pub mod __private {
    pub use alloc::format;
    pub use alloc::string::{String, ToString};
    pub use alloc::vec::Vec;
}

use prelude::*;

mod guest;
pub use guest::{count_pair, count_triple, str_eq, ListedIn};
pub use altcanton_contract_macros::{choice, template, Payload};

pub mod int;
pub use int::Int;

pub mod time;
pub use time::Duration;

pub mod payload;
pub use payload::{
    ChoiceResult, ContractId, Leaf, PartyId, Payload, PayloadField, PayloadInner,
    PayloadScalar, Scalar, ScalarLeaf, Timestamp, ToPayload, RESULT_LEAF,
};

/// Declares this package's module name, once per crate.
///
/// Invoke it at the **crate root**. `#[template]` derives `Template::MODULE` from
/// `crate::__ALTCANTON_MODULE`, so an invocation inside a module is not found, and rustc then
/// reports `cannot find value '__ALTCANTON_MODULE' in the crate root`.
#[macro_export]
macro_rules! module {
    ($m:literal) => {
        pub(crate) const __ALTCANTON_MODULE: &str = $m;
    };
}

// The `guest!` test module's templates derive their MODULE from this. A crate carries one derived
// module name, so `tests::Sample`/`tests::Bump` below stay hand-written on purpose — they are the
// example that keeps the promise that a hand-written impl stays legal.
#[cfg(test)]
crate::module!("demo");

/// Stands in for the `bindings` module `cargo component` generates in a guest crate, so the
/// `guest!` macro can be exercised here without `cargo component` or a Wasm target. The real
/// module is generated from `crates/altcanton-execution/wit/contract.wit`; these signatures must
/// match it, and the guest-fixture rebuild is what catches drift.
#[cfg(test)]
pub mod bindings;

// `#[derive(Payload)]` emits `::altcanton_contract::` paths, so this crate's own test
// module cannot use the derive without naming itself.
#[cfg(test)]
extern crate self as altcanton_contract;

/// A party. The alias is `PartyId`, not `String`, so an author who types a field as
/// `PartyId` can return it from `signatories()` without unwrapping it.
pub type Party = PartyId;

pub trait Ledger {
    fn create(&self, args: &Payload) -> String;
    fn fetch(&self, cid: &str) -> Result<Payload, String>;
    fn exercise(&self, cid: &str, choice: &str, arg: &Payload) -> Result<Vec<Leaf>, String>;
    fn log(&self, msg: &str);
    /// The transaction's ledger time (the ledger time design, L6): the time its submitter chose
    /// before running it, the same at every confirmer. Daml's `getTime`. Fails in a party-set or
    /// precondition function.
    fn time(&self) -> Timestamp;
    /// Whether the ledger time is before `t`. Daml 3's `isLedgerTimeLT`. Prefer it to reading
    /// [`Ledger::time`] for a deadline: it answers the same today, and a contract written with it
    /// keeps working if a later design lets the ledger time be chosen inside bounds.
    fn time_before(&self, t: Timestamp) -> bool;
    /// `Ok` while the ledger time is before `deadline`, else an error naming it. Daml's
    /// `assertWithinDeadline`. A deadline is soft by the domain's tolerance, 60 s by default.
    fn require_before(&self, deadline: Timestamp) -> Result<(), String> {
        if self.time_before(deadline) { Ok(()) }
        else { Err(alloc::format!("the deadline {} µs has passed", deadline.micros())) }
    }
    /// `Ok` once the ledger time is at or after `t`, else an error naming it. Daml's
    /// `assertDeadlineExceeded`.
    fn require_not_before(&self, t: Timestamp) -> Result<(), String> {
        if self.time_before(t) { Err(alloc::format!("it is not yet {} µs", t.micros())) }
        else { Ok(()) }
    }
}

pub trait Template: ToPayload {
    /// The package that defines this template.
    const MODULE: &'static str;
    /// Its name inside that package. `Choice` also declares a `NAME`, so a type
    /// implementing both traits must qualify the const.
    const NAME: &'static str;
    fn signatories(&self) -> Vec<Party>;
    fn observers(&self) -> Vec<Party> { Vec::new() }
    fn precond(&self) -> Result<(), String> { Ok(()) }
    /// The contract's agreement text: what its signatories agree to by creating it, in words,
    /// after Daml's `agreement` clause. Optional, so the default declares none.
    ///
    /// It is a pure function of the contract argument. The host evaluates it at create time, so
    /// a body that fails rejects the create, and again whenever a reader asks for the text. No
    /// transaction or store carries it: every participant holding the contract recomputes the
    /// same text from the same argument and the same component.
    fn agreement(&self) -> Option<String> { None }
}

pub trait Choice: ToPayload {
    type Tpl: Template;
    /// What the choice body returns. `()` emits no leaf; any payload field emits one
    /// named `result`; a derived struct emits its own. Nothing crosses as bytes.
    type Result: ChoiceResult;
    const NAME: &'static str;
    const CONSUMING: bool;
    fn controllers(&self, tpl: &Self::Tpl) -> Vec<Party>;
    fn choice_observers(&self, _tpl: &Self::Tpl) -> Vec<Party> { Vec::new() }
    fn exercise(self, ledger: &dyn Ledger, tpl: Self::Tpl) -> Result<Self::Result, String>;
}

/// A template's payload: its leaves, named by its own code ref.
pub fn payload_of<T: Template>(tpl: &T) -> Payload {
    Payload { module: T::MODULE.into(), name: T::NAME.into(), choice: None, leaves: tpl.leaves() }
}

/// A choice argument's payload: its leaves, named by its **template's** code ref and its
/// own choice name. That pairing is what issue #40 says is missing, and the host checks it.
pub fn choice_payload<C: Choice>(arg: &C) -> Payload {
    Payload {
        module: <C::Tpl as Template>::MODULE.into(),
        name: <C::Tpl as Template>::NAME.into(),
        choice: Some(<C as Choice>::NAME.into()),
        leaves: arg.leaves(),
    }
}

/// The party list an export answers with. The WIT declares `list<string>`, and the
/// helpers below return `Vec<PartyId>`, so one of the two has to give.
pub fn party_strings(parties: Vec<Party>) -> Vec<String> {
    parties.into_iter().map(|p| p.0).collect()
}

pub fn create<T: Template>(l: &dyn Ledger, tpl: &T) -> String { l.create(&payload_of(tpl)) }
/// Reads a contract and decodes it as `T`.
///
/// **The identity check here has two real sources**, unlike the one `ToPayload::from_leaves`
/// deliberately omits. The caller names `T`; the host answers with the contract it resolved
/// for `cid`, which names itself. `from_leaves` has only the payload it was handed, so a
/// check there could compare a value with itself; this one cannot.
///
/// Without it a fetch across templates succeeds whenever the field names happen to line up.
/// Measured on this repo's own contracts: `fetch::<Iou>` against a `token#Token` returned an
/// `Iou` carrying the Token's `amount`, because `Token` has both `owner` and `amount`.
pub fn fetch<T: Template>(l: &dyn Ledger, cid: &str) -> Result<T, String> {
    let p = l.fetch(cid)?;
    if p.module != T::MODULE || p.name != T::NAME {
        return Err(format!(
            "contract {cid} is a {}#{}, but it was fetched as a {}#{}",
            p.module, p.name, T::MODULE, T::NAME,
        ));
    }
    // Qualified on purpose. `#[derive(Payload)]` implements `ToPayload` *and*
    // `ChoiceResult`, and both declare `from_leaves`, so a bare `T::from_leaves`
    // is an E0034 ambiguity on every derived type. The same holds at each call below.
    <T as ToPayload>::from_leaves(&p)
}
pub fn exercise<C: Choice>(l: &dyn Ledger, cid: &str, arg: &C) -> Result<C::Result, String> {
    let leaves = l.exercise(cid, <C as Choice>::NAME, &choice_payload(arg))?;
    <C::Result as ChoiceResult>::from_leaves(&leaves)
}

/// The parts a client's `Command::Create` is built from, taken from the template type and
/// handed to a constructor the caller supplies.
///
/// ```ignore
/// let cmd = altcanton_contract::create_args(&Token { .. }, |module, name, leaves| {
///     Command::Create { code_ref: CodeRef::new(module, name), args: leaves.into() }
/// });
/// ```
///
/// **The caller passes the constructor, and this calls it.** A `CodeRef` and a `Command`
/// live in other crates, and this crate must not depend on `altcanton-model`: the edge would
/// make **every guest** compile that crate, `sha2` included, into wasm. Taking the constructor
/// as an argument keeps the edge out.
///
/// **Every part arrives in one call, derived from one `T`.** A client never holds a code ref
/// and an argument set separately, so it cannot pair one template's ref with another's values.
/// That is what closes issue #44.
///
/// It cannot fail. `leaves()` is total, because the payload traits reject at compile time
/// whatever `serde_json` used to reject at run time.
pub fn create_args<T: Template, R>(
    tpl: &T, make: impl FnOnce(&'static str, &'static str, Vec<Leaf>) -> R,
) -> R {
    make(T::MODULE, T::NAME, tpl.leaves())
}

/// The same, for a choice. It passes the **template's** module and name beside the choice's
/// own name, which is the pairing issue #40 says is missing.
///
/// ```ignore
/// let cmd = altcanton_contract::exercise_args(&Transfer { .. }, |module, name, choice, leaves| {
///     Command::Exercise { target, code_ref: Some(CodeRef::new(module, name)),
///                         choice: choice.into(), arg: leaves.into() }
/// });
/// ```
pub fn exercise_args<C: Choice, R>(
    arg: &C, make: impl FnOnce(&'static str, &'static str, &'static str, Vec<Leaf>) -> R,
) -> R {
    make(
        <C::Tpl as Template>::MODULE,
        <C::Tpl as Template>::NAME,
        <C as Choice>::NAME,
        arg.leaves(),
    )
}

/// The name of the choice every template a `guest!` lists has without declaring it: consuming,
/// with no argument, controlled by the template's signatories, and doing nothing but archive.
/// Daml's compiler gives every template the same choice (`DA/Internal/Template.daml`, `Archive`,
/// in digital-asset/daml at 9d1d92a, read 2026-12-04), so no
/// contract is ever stuck: its signatories can always end it together. A listed choice of this
/// name is a compile error.
pub const ARCHIVE: &str = "Archive";

/// Archives `cid`, which must be a `T`, through its implicit [`ARCHIVE`] choice. The body runs
/// with this choice's authority, so the archive succeeds when every signatory of `T` is among
/// the body's signatories and controllers.
pub fn archive<T: Template>(l: &dyn Ledger, cid: &str) -> Result<(), String> {
    l.exercise(cid, ARCHIVE, &archive_payload::<T>())?;
    Ok(())
}

/// The parts of a client's `Command::Exercise` of `T`'s implicit [`ARCHIVE`] choice, as
/// [`exercise_args`] gives them for a declared choice.
pub fn archive_args<T: Template, R>(
    make: impl FnOnce(&'static str, &'static str, &'static str, Vec<Leaf>) -> R,
) -> R {
    make(T::MODULE, T::NAME, ARCHIVE, Vec::new())
}

fn archive_payload<T: Template>() -> Payload {
    Payload { module: T::MODULE.into(), name: T::NAME.into(), choice: Some(ARCHIVE.into()), leaves: Vec::new() }
}

/// `Archive` takes no argument, so a leaf is refused as an unknown field would be.
fn no_archive_argument(a: &Payload) -> Result<(), String> {
    match a.leaves.first() {
        None => Ok(()),
        Some(l) => Err(format!("Archive takes no argument, but got the field {}", l.path)),
    }
}

// The contract argument decodes first in all three, as `run_choice` and its siblings do.
pub fn archive_controllers<T: Template>(ca: &Payload, a: &Payload) -> Result<Vec<Party>, String> {
    let tpl = <T as ToPayload>::from_leaves(ca)?;
    no_archive_argument(a)?;
    Ok(tpl.signatories())
}
pub fn archive_choice_observers<T: Template>(ca: &Payload, a: &Payload) -> Result<Vec<Party>, String> {
    <T as ToPayload>::from_leaves(ca)?;
    no_archive_argument(a)?;
    Ok(Vec::new())
}
pub fn run_archive<T: Template>(ca: &Payload, a: &Payload) -> Result<Vec<Leaf>, String> {
    <T as ToPayload>::from_leaves(ca)?;
    no_archive_argument(a)?;
    Ok(Vec::new())
}

// These propagate a decode failure rather than answering emptily. An undecodable
// argument used to reach the host as an empty party set, which the host reported as
// an author who computed no parties.
pub fn tpl_signatories<T: Template>(ca: &Payload) -> Result<Vec<Party>, String> {
    Ok(<T as ToPayload>::from_leaves(ca)?.signatories())
}
pub fn tpl_observers<T: Template>(ca: &Payload) -> Result<Vec<Party>, String> {
    Ok(<T as ToPayload>::from_leaves(ca)?.observers())
}
pub fn tpl_precond<T: Template>(ca: &Payload) -> Result<(), String> {
    <T as ToPayload>::from_leaves(ca)?.precond()
}
pub fn tpl_agreement<T: Template>(ca: &Payload) -> Result<Option<String>, String> {
    Ok(<T as ToPayload>::from_leaves(ca)?.agreement())
}
// The contract argument decodes first in all three, matching `run_choice` below. When
// both arguments are malformed, every export then reports the same one.
pub fn choice_controllers<C: Choice>(ca: &Payload, a: &Payload) -> Result<Vec<Party>, String> {
    let tpl = <C::Tpl as ToPayload>::from_leaves(ca)?;
    Ok(<C as ToPayload>::from_leaves(a)?.controllers(&tpl))
}
pub fn choice_observers_of<C: Choice>(ca: &Payload, a: &Payload) -> Result<Vec<Party>, String> {
    let tpl = <C::Tpl as ToPayload>::from_leaves(ca)?;
    Ok(<C as ToPayload>::from_leaves(a)?.choice_observers(&tpl))
}
pub fn choice_consuming<C: Choice>() -> bool { C::CONSUMING }
pub fn run_choice<C: Choice>(l: &dyn Ledger, ca: &Payload, a: &Payload) -> Result<Vec<Leaf>, String> {
    let tpl = <C::Tpl as ToPayload>::from_leaves(ca)?;
    Ok(<C as ToPayload>::from_leaves(a)?.exercise(l, tpl)?.to_leaves())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn party(s: &str) -> PartyId { PartyId(s.to_string()) }

    // Hand-written `Template`/`Choice` impls on purpose. A hand-written impl stays legal, and
    // this is the example that proves it: a crate carries one derived module name, and
    // `guest.rs`'s test module already claims "demo". Only `ToPayload` is derived.
    #[derive(Payload)] struct Sample { owner: PartyId, count: Int }
    impl Template for Sample {
        const MODULE: &'static str = "sample";
        const NAME: &'static str = "Sample";
        fn signatories(&self) -> Vec<Party> { vec![self.owner.clone()] }
    }
    #[derive(Payload)] struct Bump;
    impl Choice for Bump {
        type Tpl = Sample; type Result = ContractId;
        const NAME: &'static str = "Bump"; const CONSUMING: bool = true;
        fn controllers(&self, t: &Sample) -> Vec<Party> { vec![t.owner.clone()] }
        fn exercise(self, l: &dyn Ledger, t: Sample) -> Result<ContractId, String> {
            let next = Sample { owner: t.owner, count: t.count + 1 };
            Ok(ContractId(create(l, &next)))
        }
    }

    // Carries a field, unlike `Bump`, so `exercise_args`' leaf half has something to pin.
    #[derive(Payload)] struct Rename { to: PartyId }
    impl Choice for Rename {
        type Tpl = Sample; type Result = ContractId;
        const NAME: &'static str = "Rename"; const CONSUMING: bool = false;
        fn controllers(&self, t: &Sample) -> Vec<Party> { vec![t.owner.clone()] }
        fn exercise(self, l: &dyn Ledger, t: Sample) -> Result<ContractId, String> {
            let next = Sample { owner: self.to, count: t.count };
            Ok(ContractId(create(l, &next)))
        }
    }

    // Implements both traits, which the `Template` rustdoc says is legal, and the two `NAME`s
    // differ on purpose. A helper reading the other trait's constant would answer `DualChoice`
    // where `Dual` is expected, or the reverse, so the dual impl is covered rather than merely
    // present.
    #[derive(Payload)] struct Dual { tag: String }
    impl Template for Dual {
        const MODULE: &'static str = "sample";
        const NAME: &'static str = "Dual";
        fn signatories(&self) -> Vec<Party> { Vec::new() }
    }
    impl Choice for Dual {
        type Tpl = Sample; type Result = ();
        const NAME: &'static str = "DualChoice"; const CONSUMING: bool = false;
        fn controllers(&self, t: &Sample) -> Vec<Party> { vec![t.owner.clone()] }
        fn exercise(self, _l: &dyn Ledger, _t: Sample) -> Result<(), String> { Ok(()) }
    }

    #[derive(Default)] struct MockLedger { created: RefCell<Vec<Payload>>, exercised: RefCell<Vec<(String, String, Payload)>> }
    impl Ledger for MockLedger {
        fn create(&self, args: &Payload) -> String {
            let mut c = self.created.borrow_mut();
            c.push(args.clone());
            format!("local:{}", c.len() - 1)
        }
        fn fetch(&self, _cid: &str) -> Result<Payload, String> { Err("no fetch".into()) }
        fn exercise(&self, cid: &str, ch: &str, a: &Payload) -> Result<Vec<Leaf>, String> {
            self.exercised.borrow_mut().push((cid.into(), ch.into(), a.clone()));
            Ok(Vec::new())
        }
        fn log(&self, _msg: &str) {}
        fn time(&self) -> Timestamp { Timestamp::from_micros(1_700_000_000_000_000) }
        fn time_before(&self, t: Timestamp) -> bool { self.time() < t }
    }

    fn sample(owner: &str, count: i64) -> Payload {
        payload_of(&Sample { owner: party(owner), count: Int::new(count) })
    }

    /// A body archives through the ledger's `exercise`, naming the template, the `Archive`
    /// choice and no argument, which is the payload the host's claim check compares.
    #[test]
    fn archive_exercises_the_implicit_choice_with_an_empty_argument() {
        let l = MockLedger::default();
        archive::<Sample>(&l, "c7").unwrap();
        let ex = l.exercised.borrow();
        assert_eq!(ex.len(), 1);
        let (cid, ch, a) = &ex[0];
        assert_eq!((cid.as_str(), ch.as_str()), ("c7", ARCHIVE));
        assert_eq!((&a.module[..], &a.name[..], a.choice.as_deref()), ("sample", "Sample", Some(ARCHIVE)));
        assert!(a.leaves.is_empty());
    }

    #[test]
    fn author_choice_runs_against_mock_ledger() {
        let l = MockLedger::default();
        let ca = sample("alice", 4);
        let a = choice_payload(&Bump);
        assert!(choice_consuming::<Bump>());
        assert_eq!(choice_controllers::<Bump>(&ca, &a), Ok(vec![party("alice")]));
        let out = run_choice::<Bump>(&l, &ca, &a).unwrap();
        assert_eq!(out, vec![Leaf { path: RESULT_LEAF.into(), val: Scalar::Text("local:0".into()) }]);
        let created = l.created.borrow();
        assert_eq!((&created[0].module[..], &created[0].name[..]), ("sample", "Sample"));
        assert_eq!(created[0].get("count"), Some(&Scalar::Num(5)));
    }

    /// A template payload names itself and no choice; a choice payload names its
    /// **template** and its own choice. The host compares both against what it resolved.
    #[test]
    fn a_template_payload_and_a_choice_payload_name_different_things() {
        let tpl = payload_of(&Sample { owner: party("alice"), count: Int::new(1) });
        assert_eq!((&tpl.module[..], &tpl.name[..], tpl.choice.as_deref()), ("sample", "Sample", None));
        let arg = choice_payload(&Rename { to: party("bob") });
        assert_eq!(
            (&arg.module[..], &arg.name[..], arg.choice.as_deref()),
            ("sample", "Sample", Some("Rename")),
        );
    }

    // The caller passes the constructor and never orders the parts itself. That is what closes
    // the swap hazard: this crate cannot build a `CodeRef`, but it can call one.
    #[test]
    fn create_args_hands_the_module_the_name_and_the_leaves_to_the_constructor_in_order() {
        let (module, name, leaves) =
            create_args(&Sample { owner: party("alice"), count: Int::new(4) }, |m, n, l| (m, n, l));
        assert_eq!((module, name), ("sample", "Sample"));
        // Declaration order, not sorted. The host sorts into a `BTreeMap` at the
        // boundary, so leaf order on the wire carries no meaning.
        assert_eq!(leaves, vec![
            Leaf { path: "owner".into(), val: Scalar::Text("alice".into()) },
            Leaf { path: "count".into(), val: Scalar::Num(4) },
        ]);
    }

    #[test]
    fn exercise_args_passes_the_templates_key_beside_the_choices_own_name() {
        let (module, name, choice, leaves) =
            exercise_args(&Rename { to: party("bob") }, |m, n, c, l| (m, n, c, l));
        assert_eq!((module, name, choice), ("sample", "Sample", "Rename"));
        assert_eq!(leaves, vec![Leaf { path: "to".into(), val: Scalar::Text("bob".into()) }]);
    }

    // `Dual` implements `Template` and `Choice` with different `NAME`s, so this pins that each
    // helper reads its own trait's constant on a type carrying both.
    #[test]
    fn each_helper_reads_its_own_traits_name_on_a_type_implementing_both() {
        let (module, name, _) = create_args(&Dual { tag: "x".into() }, |m, n, l| (m, n, l));
        assert_eq!((module, name), ("sample", "Dual"));
        // The template half of `exercise_args` is `Dual::Tpl`, which is `Sample`, not `Dual`.
        let (tm, tn, choice, _) = exercise_args(&Dual { tag: "x".into() }, |m, n, c, l| (m, n, c, l));
        assert_eq!((tm, tn, choice), ("sample", "Sample", "DualChoice"));
    }

    // `Bump` carries no field, so it cannot pin the leaf half at all: discarding the argument
    // and answering an empty list left this crate's suite green. `Rename` exists to close that.
    #[test]
    fn exercise_args_answers_no_leaf_for_a_fieldless_choice() {
        let (_, _, choice, leaves) = exercise_args(&Bump, |m, n, c, l| (m, n, c, l));
        assert_eq!(choice, "Bump");
        assert!(leaves.is_empty());
    }

    // A missing leaf is the decode failure the four dispatch helpers propagate. Answering
    // emptily instead would reach the host as an author who computed no parties.
    #[test]
    fn a_dispatch_helper_returns_the_decode_error_rather_than_an_empty_party_set() {
        let missing = Payload {
            module: "sample".into(), name: "Sample".into(), choice: None,
            leaves: vec![Leaf { path: "count".into(), val: Scalar::Num(1) }],
        };
        let err = tpl_signatories::<Sample>(&missing).unwrap_err();
        assert!(err.contains("owner"), "got: {err}");
    }

    // The WIT says `list<string>` and the trait says `Vec<PartyId>`. One conversion, one place.
    #[test]
    fn party_strings_unwraps_each_party_in_order() {
        assert_eq!(party_strings(vec![party("alice"), party("bob")]), vec!["alice", "bob"]);
    }
}
