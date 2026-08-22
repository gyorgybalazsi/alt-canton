use serde::{Serialize, de::DeserializeOwned};

mod guest;
pub use guest::{count_pair, count_triple, str_eq, ListedIn};
pub use altcanton_contract_macros::{choice, template, Payload as DerivePayload};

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

pub type Party = String;

pub trait Ledger {
    fn create(&self, module: &str, name: &str, args: &[u8]) -> String;
    fn fetch(&self, cid: &str) -> Result<Vec<u8>, String>;
    fn exercise(&self, cid: &str, choice: &str, arg: &[u8]) -> Result<Vec<u8>, String>;
    fn log(&self, msg: &str);
}

pub trait Template: Serialize + DeserializeOwned {
    /// The package that defines this template.
    const MODULE: &'static str;
    /// Its name inside that package. `Choice` also declares a `NAME`, so a type
    /// implementing both traits must qualify the const.
    const NAME: &'static str;
    fn signatories(&self) -> Vec<Party>;
    fn observers(&self) -> Vec<Party> { Vec::new() }
    fn precond(&self) -> Result<(), String> { Ok(()) }
}

pub trait Choice: Serialize + DeserializeOwned {
    type Tpl: Template;
    const NAME: &'static str;
    const CONSUMING: bool;
    fn controllers(&self, tpl: &Self::Tpl) -> Vec<Party>;
    fn choice_observers(&self, _tpl: &Self::Tpl) -> Vec<Party> { Vec::new() }
    fn exercise(self, ledger: &dyn Ledger, tpl: Self::Tpl) -> Result<Vec<u8>, String>;
}

pub fn encode<T: Serialize>(v: &T) -> Vec<u8> { serde_json::to_vec(v).expect("serialize") }
pub fn decode<T: DeserializeOwned>(b: &[u8]) -> Result<T, String> { serde_json::from_slice(b).map_err(|e| e.to_string()) }

pub fn create<T: Template>(l: &dyn Ledger, tpl: &T) -> String { l.create(T::MODULE, T::NAME, &encode(tpl)) }
pub fn fetch<T: Template>(l: &dyn Ledger, cid: &str) -> Result<T, String> { decode::<T>(&l.fetch(cid)?) }
pub fn exercise<C: Choice>(l: &dyn Ledger, cid: &str, arg: &C) -> Result<Vec<u8>, String> { l.exercise(cid, C::NAME, &encode(arg)) }

/// The code ref and the arguments a `Command::Create` is built from, taken from the template type.
///
/// A submitter used to write a code ref beside an untyped `serde_json::Value`, which is the same
/// pair the guests wrote before `guest!` derived their dispatch. A typo in either half compiled.
/// Both halves now come from `T`:
///
/// ```ignore
/// let (code_ref, args) = altcanton_contract::create_args(&Token { .. }, CodeRef::new)?;
/// Command::Create { code_ref, args }
/// ```
///
/// **The caller passes the constructor, and this calls it.** A `CodeRef` lives in
/// `altcanton-model`, and this crate must not depend on that crate: the edge would make **every
/// guest** compile the model crate, `sha2` included, into wasm. Taking the constructor as an
/// argument keeps the edge out and puts the module and the name in the right order on the ordinary
/// call, `create_args(&tpl, CodeRef::new)`, where the caller writes no order at all.
///
/// **That ordering is the point.** Returning the two as a bare `(&'static str, &'static str)` pair
/// would let a caller write `CodeRef::new(name, module)`, which compiles and then fails as
/// `ExErr::MissingModule` — a submitter's typo reported as a missing package.
///
/// **The pair does not vanish; it moves to the parameter position.** A caller passing
/// `|m, n| CodeRef::new(n, m)`, or a local helper whose parameters run the other way, still gets
/// that failure. What is gone is the *transposition*: on the ordinary path the caller has no two
/// same-typed values to put in the wrong order. `R` is whatever the constructor returns, so nothing
/// here has to name it.
///
/// **The constructor does not run when serialization fails.** `create_args` serializes first, so a
/// caller passing a constructor with a side effect — interning the code ref, bumping a metric —
/// does not see that effect for a command it never gets.
///
/// **Nothing types the returned arguments against the returned code ref.** With two templates in
/// scope a client can assemble one template's code ref beside the other's arguments, because
/// `serde_json::Value` is one type for every template. Issue #44 carries it. Destructure and use
/// field-init shorthand, as the sample above does.
///
/// Fails when the author's type does not serialize to JSON. Fewer values fail than you would
/// expect: an out-of-range `i128` errors, but a non-finite `f64` silently becomes `null` and an
/// integer map key silently becomes a string. Issue #36 carries that.
pub fn create_args<T: Template, R>(
    tpl: &T, code_ref: impl FnOnce(&'static str, &'static str) -> R,
) -> Result<(R, serde_json::Value), serde_json::Error> {
    // Serialize first. A tuple evaluates left to right, so calling the constructor before this can
    // fail would run a caller's side effect for a command that is never built.
    let args = serde_json::to_value(tpl)?;
    Ok((code_ref(T::MODULE, T::NAME), args))
}

/// The choice name and the argument a `Command::Exercise` carries, taken from the choice type.
///
/// It does not return the `target`. Only the caller knows which contract it means.
///
/// ```ignore
/// let (choice, arg) = altcanton_contract::exercise_args(&Transfer { .. })?;
/// Command::Exercise { target: cid.into(), choice: choice.into(), arg }
/// ```
///
/// The choice's template never appears, because the host resolves the target's own code ref and
/// routes by that. **So this removes the typo hazard, not the wrong-target one**: nothing here ties
/// `target` to a contract the choice belongs to. Issue #40 carries that.
///
/// §14 names only `create_args`. This is its counterpart, because a choice name written as a
/// string carries the hazard a code ref written as a string did.
///
/// **Nothing types the returned argument against the returned name.** With two choices in scope a
/// client can assemble one choice's name beside the other's argument, exactly as it can cross
/// `create_args`' pair. Issue #44 carries both. Destructure and use field-init shorthand, as the
/// sample above does.
///
/// Fails when the author's choice type does not serialize to JSON, on the terms `create_args`
/// describes.
pub fn exercise_args<C: Choice>(
    arg: &C,
) -> Result<(&'static str, serde_json::Value), serde_json::Error> {
    Ok((<C as Choice>::NAME, serde_json::to_value(arg)?))
}

// These four propagate a decode failure rather than answering emptily. An
// undecodable argument used to reach the host as an empty party set, which the
// host reported as an author who computed no parties.
pub fn tpl_signatories<T: Template>(ca: &[u8]) -> Result<Vec<Party>, String> { Ok(decode::<T>(ca)?.signatories()) }
pub fn tpl_observers<T: Template>(ca: &[u8]) -> Result<Vec<Party>, String> { Ok(decode::<T>(ca)?.observers()) }
pub fn tpl_precond<T: Template>(ca: &[u8]) -> Result<(), String> { decode::<T>(ca)?.precond() }
// The contract argument decodes first in both, matching `run_choice` below. When
// both arguments are malformed, every export then reports the same one.
pub fn choice_controllers<C: Choice>(ca: &[u8], a: &[u8]) -> Result<Vec<Party>, String> {
    let tpl = decode::<C::Tpl>(ca)?;
    Ok(decode::<C>(a)?.controllers(&tpl))
}
pub fn choice_observers_of<C: Choice>(ca: &[u8], a: &[u8]) -> Result<Vec<Party>, String> {
    let tpl = decode::<C::Tpl>(ca)?;
    Ok(decode::<C>(a)?.choice_observers(&tpl))
}
pub fn choice_consuming<C: Choice>() -> bool { C::CONSUMING }
pub fn run_choice<C: Choice>(l: &dyn Ledger, ca: &[u8], a: &[u8]) -> Result<Vec<u8>, String> {
    let tpl = decode::<C::Tpl>(ca)?;
    decode::<C>(a)?.exercise(l, tpl)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use serde::{Serialize, Deserialize};

    // Hand-written on purpose. A hand-written impl stays legal, and this is the example that
    // proves it: a crate carries one derived module name, and `guest.rs`'s test module already
    // claims "demo".
    #[derive(Serialize, Deserialize)] struct Sample { owner: String, count: i64 }
    impl Template for Sample {
        const MODULE: &'static str = "sample";
        const NAME: &'static str = "Sample";
        fn signatories(&self) -> Vec<Party> { vec![self.owner.clone()] }
    }
    #[derive(Serialize, Deserialize)] struct Bump;
    impl Choice for Bump {
        type Tpl = Sample; const NAME: &'static str = "Bump"; const CONSUMING: bool = true;
        fn controllers(&self, t: &Sample) -> Vec<Party> { vec![t.owner.clone()] }
        fn exercise(self, l: &dyn Ledger, t: Sample) -> Result<Vec<u8>, String> {
            let next = Sample { owner: t.owner, count: t.count + 1 };
            Ok(create(l, &next).into_bytes())
        }
    }

    // Carries a field, unlike `Bump`, so `exercise_args`' argument half has something to pin.
    #[derive(Serialize, Deserialize)] struct Rename { to: String }
    impl Choice for Rename {
        type Tpl = Sample; const NAME: &'static str = "Rename"; const CONSUMING: bool = false;
        fn controllers(&self, t: &Sample) -> Vec<Party> { vec![t.owner.clone()] }
        fn exercise(self, l: &dyn Ledger, t: Sample) -> Result<Vec<u8>, String> {
            let next = Sample { owner: self.to, count: t.count };
            Ok(create(l, &next).into_bytes())
        }
    }

    // Serializing an `i128` outside `i64`/`u64` fails, which is the case both helpers' rustdoc
    // names. Without it their `Err` branch has no test: replacing either `?` with `.unwrap()` left
    // the whole workspace green.
    //
    // It implements both traits, which the `Template` rustdoc says is legal, and the two `NAME`s
    // differ on purpose. A helper reading the other trait's constant would answer `VastChoice`
    // where `Vast` is expected, or the reverse, so the dual impl is covered rather than merely
    // present.
    #[derive(Serialize, Deserialize)] struct Vast { big: i128 }
    impl Template for Vast {
        const MODULE: &'static str = "sample";
        const NAME: &'static str = "Vast";
        fn signatories(&self) -> Vec<Party> { Vec::new() }
    }
    impl Choice for Vast {
        type Tpl = Sample; const NAME: &'static str = "VastChoice"; const CONSUMING: bool = false;
        fn controllers(&self, t: &Sample) -> Vec<Party> { vec![t.owner.clone()] }
        fn exercise(self, _l: &dyn Ledger, _t: Sample) -> Result<Vec<u8>, String> { Ok(Vec::new()) }
    }

    // A flat 3-tuple, not a nested pair: `RefCell<Vec<((String, String), Vec<u8>)>>`
    // trips clippy::type_complexity.
    #[derive(Default)] struct MockLedger { created: RefCell<Vec<(String, String, Vec<u8>)>> }
    impl Ledger for MockLedger {
        fn create(&self, module: &str, name: &str, args: &[u8]) -> String {
            let mut c = self.created.borrow_mut();
            c.push((module.into(), name.into(), args.to_vec()));
            format!("local:{}", c.len() - 1)
        }
        fn fetch(&self, _cid: &str) -> Result<Vec<u8>, String> { Err("no fetch".into()) }
        fn exercise(&self, _cid: &str, _ch: &str, _a: &[u8]) -> Result<Vec<u8>, String> { Err("no exercise".into()) }
        fn log(&self, _msg: &str) {}
    }

    #[test]
    fn author_choice_runs_against_mock_ledger() {
        let l = MockLedger::default();
        let ca = encode(&Sample { owner: "alice".into(), count: 4 });
        let a = encode(&Bump);
        assert!(choice_consuming::<Bump>());
        assert_eq!(choice_controllers::<Bump>(&ca, &a), Ok(vec!["alice".to_string()]));
        let out = run_choice::<Bump>(&l, &ca, &a).unwrap();
        assert_eq!(out, b"local:0");
        let created = l.created.borrow();
        assert_eq!((&created[0].0[..], &created[0].1[..]), ("sample", "Sample"));
        let made: Sample = serde_json::from_slice(&created[0].2).unwrap();
        assert_eq!(made.count, 5);
    }

    // The caller passes the constructor and never orders the pair itself. That is what closes the
    // swap hazard: this crate cannot build a `CodeRef`, but it can call one.
    #[test]
    fn create_args_hands_the_module_and_the_name_to_the_constructor_in_order() {
        let (pair, args) =
            create_args(&Sample { owner: "alice".into(), count: 4 }, |m, n| (m, n)).unwrap();
        assert_eq!(pair, ("sample", "Sample"));
        assert_eq!(args, serde_json::json!({ "owner": "alice", "count": 4 }));
    }

    #[test]
    fn exercise_args_reads_the_choice_name_and_the_argument_from_the_choice_type() {
        let (choice, arg) = exercise_args(&Rename { to: "bob".into() }).unwrap();
        assert_eq!(choice, "Rename");
        assert_eq!(arg, serde_json::json!({ "to": "bob" }));
    }

    // `Vast` implements `Template` and `Choice` with different `NAME`s, so this pins that each
    // helper reads its own trait's constant on a type carrying both.
    #[test]
    fn each_helper_reads_its_own_traits_name_on_a_type_implementing_both() {
        let (pair, _) = create_args(&Vast { big: 1 }, |m, n| (m, n)).unwrap();
        assert_eq!(pair, ("sample", "Vast"));
        let (choice, _) = exercise_args(&Vast { big: 1 }).unwrap();
        assert_eq!(choice, "VastChoice");
    }

    // The constructor is a caller's code and may have a side effect, so it must not run for a
    // command the caller never receives. A tuple evaluates left to right, which is what would run
    // it before the `?`.
    #[test]
    fn create_args_does_not_call_the_constructor_when_serialization_fails() {
        let called = std::cell::Cell::new(false);
        let out = create_args(&Vast { big: i128::MAX }, |m, n| {
            called.set(true);
            (m, n)
        });
        assert!(out.is_err());
        assert!(!called.get(), "the constructor ran for a command that was never built");
    }

    // Both helpers promise to return the error rather than panic. Replacing either `?` with
    // `.unwrap()` left the whole workspace green until these two existed.
    #[test]
    fn create_args_returns_the_serialization_error_rather_than_panicking() {
        let err = create_args(&Vast { big: i128::MAX }, |m, n| (m, n)).unwrap_err();
        assert!(err.to_string().contains("out of range"), "got: {err}");
    }

    #[test]
    fn exercise_args_returns_the_serialization_error_rather_than_panicking() {
        let err = exercise_args(&Vast { big: i128::MAX }).unwrap_err();
        assert!(err.to_string().contains("out of range"), "got: {err}");
    }

    // `Bump` carries no field, so it cannot pin the argument half at all: discarding `arg` and
    // answering `Value::Null` left this crate's suite green. `Rename` exists to close that.
    #[test]
    fn exercise_args_answers_null_for_a_fieldless_choice() {
        let (choice, arg) = exercise_args(&Bump).unwrap();
        assert_eq!(choice, "Bump");
        assert_eq!(arg, serde_json::Value::Null);
    }
}
