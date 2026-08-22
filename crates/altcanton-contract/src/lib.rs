use serde::{Serialize, de::DeserializeOwned};

mod guest;
pub use guest::{count_pair, count_triple, str_eq, ListedIn};
pub use altcanton_contract_macros::{choice, template};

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
}
