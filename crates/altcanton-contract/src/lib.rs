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
    // The contract-author surface itself, so a guest needs one `use` line (the contract
    // boilerplate design, B3).
    pub use crate::{
        choice, ensure, template, Choice, ContractId, Ledger, Party, PartyId, Payload, Template,
        Timestamp, Update,
    };
    // Interfaces (#264).
    pub use crate::{implements, interface, Iface, InterfaceChoice};
}

/// The paths `guest!` and `#[derive(Payload)]` expand to. Not for authors.
#[doc(hidden)]
pub mod __private {
    pub use alloc::boxed::Box;
    pub use alloc::collections::BTreeMap;
    pub use alloc::{format, vec};
    pub use alloc::string::{String, ToString};
    pub use alloc::vec::Vec;
}

use prelude::*;

mod guest;
pub use guest::{all_listed, count_pair, count_quad, count_triple, instance_requires_listed, str_eq, ListedIn};
pub use altcanton_contract_macros::{choice, implements, interface, template, Payload};

pub mod int;
pub use int::Int;

pub mod time;
pub use time::Duration;

pub mod numeric;

pub mod schema;
pub use schema::PayloadType;

pub mod interface;
pub use interface::{Iface, Implements, Interface, InterfaceChoice, Requires};

pub mod payload;
pub use payload::{
    ContractId, Date, FromValue, MapKey, Numeric, PartyId, Payload, PayloadRecord, Timestamp,
    ToValue, Value,
};

#[doc(hidden)]
pub mod arena;

/// Declares this package's module name and version, once per crate.
///
/// Invoke it at the **crate root**. `#[template]` derives `Template::MODULE` from
/// `crate::__ALTCANTON_MODULE`, so an invocation inside a module is not found, and rustc then
/// reports `cannot find value '__ALTCANTON_MODULE' in the crate root`.
///
/// The version is Daml's: dot-separated non-negative integers, compared numerically (the smart
/// contract upgrading design, U1). `module!("token")` declares `0.0.0`. `#[derive(Payload)]`
/// records both in the schema, so every crate that derives a payload type declares them.
#[macro_export]
macro_rules! module {
    ($m:literal) => {
        $crate::module!($m, "0.0.0");
    };
    ($m:literal, $v:literal) => {
        const _: () = ::core::assert!($crate::schema::valid_module($m),
            "module!: a module name is an identifier [A-Za-z_][A-Za-z0-9_]*");
        const _: () = ::core::assert!($crate::schema::valid_version($v),
            "module!: a version is dot-separated non-negative integers without leading zeros, such as 1.2.0");
        pub(crate) const __ALTCANTON_MODULE: &str = $m;
        #[doc(hidden)]
        pub(crate) const __ALTCANTON_VERSION: &str = $v;
    };
}

// The `guest!` test module's templates derive their MODULE from this. A crate carries one derived
// module name, so `tests::Sample`/`tests::Bump` below stay hand-written on purpose — they are the
// example that keeps the promise that a hand-written impl stays legal.
#[cfg(test)]
crate::module!("demo");

/// Stands in for the generated `bindings` module below in this crate's own unit tests, whose
/// imports answer with fixed values, so a dispatch test needs no host. The real
/// module is generated from `crates/altcanton-execution/wit/contract.wit`; these signatures must
/// match it, and the guest-fixture rebuild is what catches drift.
#[cfg(test)]
pub mod bindings;

/// The contract world's bindings, generated here once for every guest from
/// `crates/altcanton-execution/wit/contract.wit`. `guest!` names them at `$crate::bindings`, so a
/// guest crate needs no `wit_bindgen::generate!` and no wit-bindgen dependency of its own.
#[cfg(not(test))]
#[doc(hidden)]
#[allow(missing_docs, clippy::all)]
pub mod bindings {
    wit_bindgen::generate!({
        path: "../altcanton-execution/wit",
        world: "contract",
        default_bindings_module: "::altcanton_contract::bindings",
        pub_export_macro: true,
        export_macro_name: "__export_contract",
    });
    #[doc(hidden)]
    pub use __export_contract as export;
}

// `#[derive(Payload)]` emits `::altcanton_contract::` paths, so this crate's own test
// module cannot use the derive without naming itself.
#[cfg(test)]
extern crate self as altcanton_contract;

/// A party. The alias is `PartyId`, not `String`, so an author who types a field as
/// `PartyId` can return it from `signatories()` without unwrapping it.
pub type Party = PartyId;

/// What a choice body returns: its result, or the reason the transaction is rejected. The
/// rejection is a message, which the host reports as the transaction's rejection.
pub type Update<T> = Result<T, String>;

/// Rejects the transaction unless `cond` holds, Daml's `assertMsg`. The message is a `format!`
/// string with its arguments, or, when left out, the condition's own source text.
///
/// ```ignore
/// ensure!(self.amount > 0, "amount must be positive, got {}", self.amount);
/// ```
#[macro_export]
macro_rules! ensure {
    ($cond:expr $(,)?) => {
        if !($cond) {
            return ::core::result::Result::Err($crate::__private::format!(
                "precondition failed: {}", ::core::stringify!($cond)));
        }
    };
    ($cond:expr, $($msg:tt)+) => {
        if !($cond) {
            return ::core::result::Result::Err($crate::__private::format!($($msg)+));
        }
    };
}

/// The ledger a choice body runs against. A body takes it as `l: &dyn Ledger` and calls the
/// typed methods on it: [`create`](#method.create), [`fetch`](#method.fetch),
/// [`exercise`](#method.exercise) and [`archive`](#method.archive), beside the time calls here.
///
/// The trait's own `*_payload` methods are what a host implements: `guest!`'s, the probe guest's
/// and a test's mock. An author does not call them.
pub trait Ledger {
    fn create_payload(&self, args: &Payload) -> String;
    fn fetch_payload(&self, cid: &str) -> Result<Payload, String>;
    /// Exercises `choice` on `cid` and answers the choice's result, one value.
    fn exercise_payload(&self, cid: &str, choice: &str, arg: &Payload) -> Result<Value, String>;
    fn log(&self, msg: &str);
    /// The transaction's ledger time (the ledger time design, L6): the time its submitter chose
    /// before running it, the same at every confirmer. Daml's `getTime`. Fails in a party-set or
    /// precondition function.
    fn time(&self) -> Timestamp;
    /// Whether the ledger time is before `t`. Daml 3's `isLedgerTimeLT`. Prefer it to reading
    /// [`Ledger::time`] for a deadline: it answers the same today, and a contract written with it
    /// keeps working if a later design lets the ledger time be chosen inside bounds.
    fn time_before(&self, t: Timestamp) -> bool;
    /// Fetches `cid` through interface `module:name` and answers the host's handle to it (#264).
    /// A ledger that serves no interface refuses.
    fn fetch_interface_handle(&self, _cid: &str, _module: &str, _name: &str) -> Result<u32, String> {
        Err("this ledger serves no interface".into())
    }
    /// Exercises interface choice `choice` of `module:name` on `cid`, with its argument as one
    /// value, and answers the choice's result.
    fn exercise_interface_value(&self, _cid: &str, _module: &str, _name: &str, _choice: &str, _arg: &Value)
        -> Result<Value, String>
    {
        Err("this ledger serves no interface".into())
    }
    /// Calls an update method through the handle `handle`, with the calling body's authority.
    fn call_method_value(&self, _handle: u32, _method: &str, _arg: &Value) -> Result<Value, String> {
        Err("this ledger serves no interface".into())
    }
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
    /// The test ledger behind this handle, if it is one. The typed calls below need the
    /// template and choice types to run a nested exercise natively, and only a generic method
    /// has them, so they ask the handle rather than going through the payload methods.
    #[cfg(feature = "testing")]
    #[doc(hidden)]
    fn __mock(&self) -> Option<&testing::MockLedger> { None }
}

impl dyn Ledger + '_ {
    /// Creates a contract and answers its id. The host checks the precondition and the
    /// signatories' authority, and rejects the transaction on either.
    pub fn create<T: Template>(&self, tpl: &T) -> Update<ContractId<T>> {
        #[cfg(feature = "testing")]
        if let Some(m) = self.__mock() { return m.create_typed(tpl); }
        Ok(ContractId::new(self.create_payload(&payload_of(tpl))))
    }

    /// Reads a contract and decodes it as `T`.
    ///
    /// **The identity check here has two real sources**, unlike the one
    /// `PayloadRecord::from_fields` deliberately omits. The caller names `T`; the host answers
    /// with the contract it resolved for `cid`, which names itself. `from_fields` has only the
    /// fields it was handed, so a check there could compare a value with itself; this one cannot.
    ///
    /// Without it a fetch across templates succeeds whenever the field names happen to line up.
    /// Measured on this repo's own contracts: `fetch::<Iou>` against a `token#Token` returned an
    /// `Iou` carrying the Token's `amount`, because `Token` has both `owner` and `amount`.
    pub fn fetch<T: Template>(&self, cid: &ContractId<T>) -> Update<T> {
        #[cfg(feature = "testing")]
        if let Some(m) = self.__mock() { return m.fetch_typed(cid); }
        let p = self.fetch_payload(&cid.0)?;
        if p.module != T::MODULE || p.name != T::NAME {
            return Err(format!(
                "contract {} is a {}#{}, but it was fetched as a {}#{}",
                cid.0, p.module, p.name, T::MODULE, T::NAME,
            ));
        }
        T::from_fields(p.fields)
    }

    /// Exercises the choice `arg` on `cid` and answers the choice's result.
    pub fn exercise<C: Choice>(&self, cid: &ContractId<C::Tpl>, arg: C) -> Update<C::Result> {
        #[cfg(feature = "testing")]
        if let Some(m) = self.__mock() { return m.exercise_typed(cid, arg); }
        let v = self.exercise_payload(&cid.0, <C as Choice>::NAME, &choice_payload(&arg))?;
        <C::Result as FromValue>::from_value(v)
    }

    /// Archives `cid`, which must be a `T`, through its implicit [`ARCHIVE`] choice. The body
    /// runs with this choice's authority, so the archive succeeds when every signatory of `T`
    /// is among the body's signatories and controllers.
    pub fn archive<T: Template>(&self, cid: &ContractId<T>) -> Update<()> {
        #[cfg(feature = "testing")]
        if let Some(m) = self.__mock() { return m.archive_typed::<T>(cid); }
        self.exercise_payload(&cid.0, ARCHIVE, &archive_payload::<T>())?;
        Ok(())
    }

    /// Exercises interface choice `arg` on `cid`, whatever template the contract is (#264, I5).
    /// The host refuses a contract whose template does not implement the choice's interface.
    pub fn exercise_interface<C: InterfaceChoice>(&self, cid: &ContractId<C::Iface>, arg: C) -> Update<C::Result> {
        #[cfg(feature = "testing")]
        if let Some(m) = self.__mock() { return m.exercise_interface_typed(cid, arg); }
        let i = (<C::Iface as Interface>::MODULE, <C::Iface as Interface>::NAME);
        let v = self.exercise_interface_value(&cid.0, i.0, i.1, <C as InterfaceChoice>::NAME, &arg.to_value())?;
        <C::Result as FromValue>::from_value(v)
    }

    /// Fetches `cid` as interface `I` and answers the interface value, as Daml's `fetch` on a
    /// `ContractId I` does (#264, I7). The fetch is recorded with the interface.
    pub fn fetch_interface<I: Interface + ?Sized>(&self, cid: &ContractId<I>) -> Update<Iface<I>> {
        #[cfg(feature = "testing")]
        if let Some(m) = self.__mock() { return m.fetch_interface_typed(cid); }
        Ok(Iface::from_handle(self.fetch_interface_handle(&cid.0, I::MODULE, I::NAME)?))
    }

    /// Fetches `cid` as interface `I` and answers its view.
    pub fn fetch_view<I: Interface + ?Sized>(&self, cid: &ContractId<I>) -> Update<I::View> {
        self.fetch_interface(cid)?.view()
    }

    /// Fetches `cid` and answers it as a `T`, or `None` when it is a contract of another template:
    /// Daml's `fetchFromInterface`. **A departure:** the fetch is recorded as a fetch of the
    /// contract's template, without the interface, because a handle never carries the payload.
    pub fn fetch_from_interface<T: Implements<I>, I: Interface + ?Sized>(&self, cid: &ContractId<I>)
        -> Update<Option<T>>
    {
        #[cfg(feature = "testing")]
        if let Some(m) = self.__mock() { return m.fetch_from_interface_typed::<T, I>(cid); }
        let p = self.fetch_payload(&cid.0)?;
        if p.module != T::MODULE || p.name != T::NAME {
            return Ok(None);
        }
        T::from_fields(p.fields).map(Some)
    }
}

/// Collects the parties a value holds, for the party lists `#[template(signatory(..))]` and
/// `#[choice(controller(..))]` generate, after Daml's `IsParties`. A `Party` gives itself, and a
/// `Vec`, an `Option` or a `BTreeSet` of parties gives each it holds. A reference gives what its
/// target gives, and an array what each element gives, so a clause can name fields without
/// cloning them: `if big { &owner } else { &approver }` or `[&issuer, &owner]` (the #372 design,
/// E4).
pub trait Parties {
    fn extend_into(&self, out: &mut Vec<Party>);
}
impl Parties for PartyId {
    fn extend_into(&self, out: &mut Vec<Party>) { out.push(self.clone()); }
}
impl Parties for Vec<PartyId> {
    fn extend_into(&self, out: &mut Vec<Party>) { out.extend(self.iter().cloned()); }
}
impl Parties for Option<PartyId> {
    fn extend_into(&self, out: &mut Vec<Party>) { out.extend(self.iter().cloned()); }
}
impl Parties for BTreeSet<PartyId> {
    fn extend_into(&self, out: &mut Vec<Party>) { out.extend(self.iter().cloned()); }
}
impl<T: Parties + ?Sized> Parties for &T {
    fn extend_into(&self, out: &mut Vec<Party>) { (**self).extend_into(out); }
}
impl<T: Parties, const N: usize> Parties for [T; N] {
    fn extend_into(&self, out: &mut Vec<Party>) { self.iter().for_each(|p| p.extend_into(out)); }
}

#[cfg(feature = "testing")]
pub mod testing;

pub trait Template: PayloadRecord {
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
    /// a body that panics aborts the create, and again whenever a reader asks for the text. No
    /// transaction or store carries it: every participant holding the contract recomputes the
    /// same text from the same argument and the same component.
    fn agreement(&self) -> Option<String> { None }
}

pub trait Choice: PayloadRecord {
    type Tpl: Template;
    /// What the choice body returns: any payload type, which crosses as one value. `()` is
    /// the unit value.
    type Result: ToValue + FromValue;
    const NAME: &'static str;
    const CONSUMING: bool;
    fn controllers(&self, tpl: &Self::Tpl) -> Vec<Party>;
    fn choice_observers(&self, _tpl: &Self::Tpl) -> Vec<Party> { Vec::new() }
    /// Runs the body. `self_id` is the id of the contract the choice is exercised on, Daml's
    /// `self`, typed by this choice's template. `#[choice]` adds it as `_` when a body leaves it
    /// out, so a body names it only when it uses it (the #284 design, S2 and S3).
    fn exercise(self, ledger: &dyn Ledger, tpl: Self::Tpl, self_id: ContractId<Self::Tpl>)
        -> Result<Self::Result, String>;
}

/// A template's payload: its fields, named by its own code ref.
pub fn payload_of<T: Template>(tpl: &T) -> Payload {
    Payload { module: T::MODULE.into(), name: T::NAME.into(), choice: None, fields: tpl.to_fields() }
}

/// A choice argument's payload: its fields, named by its **template's** code ref and its
/// own choice name. That pairing is what issue #40 says is missing, and the host checks it.
pub fn choice_payload<C: Choice>(arg: &C) -> Payload {
    Payload {
        module: <C::Tpl as Template>::MODULE.into(),
        name: <C::Tpl as Template>::NAME.into(),
        choice: Some(<C as Choice>::NAME.into()),
        fields: arg.to_fields(),
    }
}

/// The party list an export answers with. The WIT declares `list<string>`, and the
/// helpers below return `Vec<PartyId>`, so one of the two has to give.
pub fn party_strings(parties: Vec<Party>) -> Vec<String> {
    parties.into_iter().map(|p| p.0).collect()
}

/// The parts a client's `Command::Create` is built from, taken from the template type and
/// handed to a constructor the caller supplies.
///
/// ```ignore
/// let cmd = altcanton_contract::create_args(&Token { .. }, |module, name, fields| {
///     Command::Create { code_ref: CodeRef::new(module, name), args: FieldMap::from_guest(fields)? }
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
/// It cannot fail. `to_fields()` is total, because the payload traits reject at compile time
/// whatever `serde_json` used to reject at run time.
pub fn create_args<T: Template, R>(
    tpl: &T, make: impl FnOnce(&'static str, &'static str, BTreeMap<String, Value>) -> R,
) -> R {
    make(T::MODULE, T::NAME, tpl.to_fields())
}

/// The same, for a choice. It passes the **template's** module and name beside the choice's
/// own name, which is the pairing issue #40 says is missing.
///
/// ```ignore
/// let cmd = altcanton_contract::exercise_args(&Transfer { .. }, |module, name, choice, fields| {
///     Command::Exercise { target, code_ref: Some(CodeRef::new(module, name)),
///                         choice: choice.into(), arg: FieldMap::from_guest(fields)?, interface: None }
/// });
/// ```
pub fn exercise_args<C: Choice, R>(
    arg: &C, make: impl FnOnce(&'static str, &'static str, &'static str, BTreeMap<String, Value>) -> R,
) -> R {
    make(
        <C::Tpl as Template>::MODULE,
        <C::Tpl as Template>::NAME,
        <C as Choice>::NAME,
        arg.to_fields(),
    )
}

/// The same, for an interface choice (#264, I11): it passes the **interface's** module and name
/// beside the choice's name, so a client exercises the choice on a contract of any template that
/// implements the interface, without naming the template.
pub fn interface_exercise_args<C: InterfaceChoice, R>(
    arg: &C, make: impl FnOnce(&'static str, &'static str, &'static str, BTreeMap<String, Value>) -> R,
) -> R {
    make(
        <C::Iface as Interface>::MODULE,
        <C::Iface as Interface>::NAME,
        <C as InterfaceChoice>::NAME,
        arg.to_fields(),
    )
}

/// The name of the choice every template a `guest!` lists has without declaring it: consuming,
/// with no argument, controlled by the template's signatories, and doing nothing but archive.
/// Daml's compiler gives every template the same choice (`DA/Internal/Template.daml`, `Archive`,
/// in digital-asset/daml at 9d1d92a, read 2026-12-04), so no
/// contract is ever stuck: its signatories can always end it together. A listed choice of this
/// name is a compile error.
pub const ARCHIVE: &str = "Archive";

/// The parts of a client's `Command::Exercise` of `T`'s implicit [`ARCHIVE`] choice, as
/// [`exercise_args`] gives them for a declared choice.
pub fn archive_args<T: Template, R>(
    make: impl FnOnce(&'static str, &'static str, &'static str, BTreeMap<String, Value>) -> R,
) -> R {
    make(T::MODULE, T::NAME, ARCHIVE, BTreeMap::new())
}

pub(crate) fn archive_payload<T: Template>() -> Payload {
    Payload { module: T::MODULE.into(), name: T::NAME.into(), choice: Some(ARCHIVE.into()), fields: BTreeMap::new() }
}

/// `Archive` takes no argument, so a field is refused as an unknown field would be.
fn no_archive_argument(a: &Payload) -> Result<(), String> {
    match a.fields.keys().next() {
        None => Ok(()),
        Some(k) => Err(format!("Archive takes no argument, but got the field {k}")),
    }
}

// The contract argument decodes first in all three, as `run_choice` and its siblings do.
pub fn archive_controllers<T: Template>(ca: Payload, a: Payload) -> Result<Vec<Party>, String> {
    let tpl = T::from_fields(ca.fields)?;
    no_archive_argument(&a)?;
    Ok(tpl.signatories())
}
pub fn archive_choice_observers<T: Template>(ca: Payload, a: Payload) -> Result<Vec<Party>, String> {
    T::from_fields(ca.fields)?;
    no_archive_argument(&a)?;
    Ok(Vec::new())
}
pub fn run_archive<T: Template>(ca: Payload, a: Payload) -> Result<Value, String> {
    T::from_fields(ca.fields)?;
    no_archive_argument(&a)?;
    Ok(Value::Unit)
}

// These propagate a decode failure rather than answering emptily. An undecodable
// argument used to reach the host as an empty party set, which the host reported as
// an author who computed no parties.
pub fn tpl_signatories<T: Template>(ca: Payload) -> Result<Vec<Party>, String> {
    Ok(T::from_fields(ca.fields)?.signatories())
}
pub fn tpl_observers<T: Template>(ca: Payload) -> Result<Vec<Party>, String> {
    Ok(T::from_fields(ca.fields)?.observers())
}
pub fn tpl_precond<T: Template>(ca: Payload) -> Result<(), String> {
    T::from_fields(ca.fields)?.precond()
}
pub fn tpl_agreement<T: Template>(ca: Payload) -> Result<Option<String>, String> {
    Ok(T::from_fields(ca.fields)?.agreement())
}
// The contract argument decodes first in all three, matching `run_choice` below. When
// both arguments are malformed, every export then reports the same one.
pub fn choice_controllers<C: Choice>(ca: Payload, a: Payload) -> Result<Vec<Party>, String> {
    let tpl = <C::Tpl as PayloadRecord>::from_fields(ca.fields)?;
    Ok(<C as PayloadRecord>::from_fields(a.fields)?.controllers(&tpl))
}
pub fn choice_observers_of<C: Choice>(ca: Payload, a: Payload) -> Result<Vec<Party>, String> {
    let tpl = <C::Tpl as PayloadRecord>::from_fields(ca.fields)?;
    Ok(<C as PayloadRecord>::from_fields(a.fields)?.choice_observers(&tpl))
}
pub fn choice_consuming<C: Choice>() -> bool { C::CONSUMING }
/// `cid` is the exercised contract's id as the host resolved it. It is the host's own value, not
/// the guest's input, so nothing compares it with anything (the #284 design, S6).
pub fn run_choice<C: Choice>(l: &dyn Ledger, cid: String, ca: Payload, a: Payload) -> Result<Value, String> {
    let tpl = <C::Tpl as PayloadRecord>::from_fields(ca.fields)?;
    Ok(<C as PayloadRecord>::from_fields(a.fields)?.exercise(l, tpl, ContractId::new(cid))?.to_value())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn party(s: &str) -> PartyId { PartyId(s.to_string()) }

    // Hand-written `Template`/`Choice` impls on purpose. A hand-written impl stays legal, and
    // this is the example that proves it: a crate carries one derived module name, and
    // `guest.rs`'s test module already claims "demo". Only the payload conversion is derived.
    #[derive(Payload)] struct Sample { owner: PartyId, count: Int }
    impl Template for Sample {
        const MODULE: &'static str = "sample";
        const NAME: &'static str = "Sample";
        fn signatories(&self) -> Vec<Party> { vec![self.owner.clone()] }
    }
    #[derive(Payload)] struct Bump;
    impl Choice for Bump {
        type Tpl = Sample; type Result = ContractId<Sample>;
        const NAME: &'static str = "Bump"; const CONSUMING: bool = true;
        fn controllers(&self, t: &Sample) -> Vec<Party> { vec![t.owner.clone()] }
        fn exercise(self, l: &dyn Ledger, t: Sample, _: ContractId<Sample>) -> Result<ContractId<Sample>, String> {
            let next = Sample { owner: t.owner, count: t.count + 1 };
            l.create(&next)
        }
    }

    // Carries a field, unlike `Bump`, so `exercise_args`' field half has something to pin.
    #[derive(Payload)] struct Rename { to: PartyId }
    impl Choice for Rename {
        type Tpl = Sample; type Result = ContractId<Sample>;
        const NAME: &'static str = "Rename"; const CONSUMING: bool = false;
        fn controllers(&self, t: &Sample) -> Vec<Party> { vec![t.owner.clone()] }
        fn exercise(self, l: &dyn Ledger, t: Sample, _: ContractId<Sample>) -> Result<ContractId<Sample>, String> {
            let next = Sample { owner: self.to, count: t.count };
            l.create(&next)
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
        fn exercise(self, _l: &dyn Ledger, _t: Sample, _: ContractId<Sample>) -> Result<(), String> { Ok(()) }
    }

    // Answers the id it was exercised on, so `run_choice` passing the host's `cid` is pinned.
    #[derive(Payload)] struct Me;
    impl Choice for Me {
        type Tpl = Sample; type Result = ContractId<Sample>;
        const NAME: &'static str = "Me"; const CONSUMING: bool = false;
        fn controllers(&self, t: &Sample) -> Vec<Party> { vec![t.owner.clone()] }
        fn exercise(self, _l: &dyn Ledger, _t: Sample, me: ContractId<Sample>) -> Result<ContractId<Sample>, String> { Ok(me) }
    }

    #[derive(Default)] struct MockLedger { created: RefCell<Vec<Payload>>, exercised: RefCell<Vec<(String, String, Payload)>> }
    impl Ledger for MockLedger {
        fn create_payload(&self, args: &Payload) -> String {
            let mut c = self.created.borrow_mut();
            c.push(args.clone());
            format!("local:{}", c.len() - 1)
        }
        fn fetch_payload(&self, _cid: &str) -> Result<Payload, String> { Err("no fetch".into()) }
        fn exercise_payload(&self, cid: &str, ch: &str, a: &Payload) -> Result<Value, String> {
            self.exercised.borrow_mut().push((cid.into(), ch.into(), a.clone()));
            Ok(Value::Unit)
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
        (&l as &dyn Ledger).archive::<Sample>(&ContractId::new("c7")).unwrap();
        let ex = l.exercised.borrow();
        assert_eq!(ex.len(), 1);
        let (cid, ch, a) = &ex[0];
        assert_eq!((cid.as_str(), ch.as_str()), ("c7", ARCHIVE));
        assert_eq!((&a.module[..], &a.name[..], a.choice.as_deref()), ("sample", "Sample", Some(ARCHIVE)));
        assert!(a.fields.is_empty());
    }

    #[test]
    fn author_choice_runs_against_mock_ledger() {
        let l = MockLedger::default();
        let ca = sample("alice", 4);
        let a = choice_payload(&Bump);
        assert!(choice_consuming::<Bump>());
        assert_eq!(choice_controllers::<Bump>(ca.clone(), a.clone()), Ok(vec![party("alice")]));
        let out = run_choice::<Bump>(&l, "c1".into(), ca, a).unwrap();
        // A result is one value, of the result type's own kind.
        assert_eq!(out, Value::ContractId("local:0".into()));
        let created = l.created.borrow();
        assert_eq!((&created[0].module[..], &created[0].name[..]), ("sample", "Sample"));
        assert_eq!(created[0].get("count"), Some(&Value::Int64(5)));
    }

    /// The body's `self_id` is the `cid` the host passed, not anything the payloads carry.
    #[test]
    fn run_choice_hands_the_body_the_id_the_host_passed() {
        let l = MockLedger::default();
        let out = run_choice::<Me>(&l, "c42".into(), sample("alice", 1), choice_payload(&Me)).unwrap();
        assert_eq!(out, Value::ContractId("c42".into()));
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
    fn create_args_hands_the_module_the_name_and_the_fields_to_the_constructor_in_order() {
        let (module, name, fields) =
            create_args(&Sample { owner: party("alice"), count: Int::new(4) }, |m, n, l| (m, n, l));
        assert_eq!((module, name), ("sample", "Sample"));
        assert_eq!(fields, BTreeMap::from([
            ("owner".to_string(), Value::Party("alice".into())),
            ("count".to_string(), Value::Int64(4)),
        ]));
    }

    #[test]
    fn exercise_args_passes_the_templates_key_beside_the_choices_own_name() {
        let (module, name, choice, fields) =
            exercise_args(&Rename { to: party("bob") }, |m, n, c, l| (m, n, c, l));
        assert_eq!((module, name, choice), ("sample", "Sample", "Rename"));
        assert_eq!(fields, BTreeMap::from([("to".to_string(), Value::Party("bob".into()))]));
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

    // `Bump` carries no field, so it cannot pin the field half at all: discarding the argument
    // and answering an empty list left this crate's suite green. `Rename` exists to close that.
    #[test]
    fn exercise_args_answers_no_field_for_a_fieldless_choice() {
        let (_, _, choice, fields) = exercise_args(&Bump, |m, n, c, l| (m, n, c, l));
        assert_eq!(choice, "Bump");
        assert!(fields.is_empty());
    }

    // A missing field is the decode failure the four dispatch helpers propagate. Answering
    // emptily instead would reach the host as an author who computed no parties.
    #[test]
    fn a_dispatch_helper_returns_the_decode_error_rather_than_an_empty_party_set() {
        let missing = Payload {
            module: "sample".into(), name: "Sample".into(), choice: None,
            fields: BTreeMap::from([("count".to_string(), Value::Int64(1))]),
        };
        let err = tpl_signatories::<Sample>(missing).unwrap_err();
        assert!(err.contains("owner"), "got: {err}");
    }

    // The WIT says `list<string>` and the trait says `Vec<PartyId>`. One conversion, one place.
    #[test]
    fn party_strings_unwraps_each_party_in_order() {
        assert_eq!(party_strings(vec![party("alice"), party("bob")]), vec!["alice", "bob"]);
    }
}

// Last in the file on purpose: a line added above the guest code shifts the panic locations
// every guest embeds, and with them every committed fixture's bytes.
#[cfg(kani)]
mod proofs;
