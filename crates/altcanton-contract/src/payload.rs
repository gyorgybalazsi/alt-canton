//! The guest-side payload value, and the sealed traits that restrict what a
//! payload field may be.
//!
//! `altcanton-contract` cannot name `crate::bindings`, because that module belongs
//! to the guest crate. So it owns these types and `guest!` converts at the
//! boundary, the same reason `CodeRef` is built inside that expansion.

use crate::prelude::*;

#[derive(Clone, Debug, PartialEq)]
pub enum ScalarLeaf { Boolean(bool), Num(i64), Text(String), Timestamp(i64) }

#[derive(Clone, Debug, PartialEq)]
pub enum Scalar { Boolean(bool), Num(i64), Text(String), Items(Vec<ScalarLeaf>), Timestamp(i64) }

#[derive(Clone, Debug, PartialEq)]
pub struct Leaf { pub path: String, pub val: Scalar }

#[derive(Clone, Debug, PartialEq)]
pub struct Payload {
    pub module: String,
    pub name: String,
    pub choice: Option<String>,
    pub leaves: Vec<Leaf>,
}

impl Payload {
    pub fn get(&self, path: &str) -> Option<&Scalar> {
        self.leaves.iter().find(|l| l.path == path).map(|l| &l.val)
    }
}

/// A party, distinct from `String` so an author cannot pass one for the other.
#[derive(Clone, Debug, PartialEq)]
pub struct PartyId(pub String);
/// A contract id, distinct from `String` for the same reason.
#[derive(Clone, Debug, PartialEq)]
pub struct ContractId(pub String);
pub use crate::time::Timestamp;

// `"alice".into()` is how an author writes a party, and the newtype should not make
// that harder than the `String` field it replaced. The conversion only wraps: it is
// not a parse, and nothing about a party id is validated here.
impl From<&str> for PartyId { fn from(s: &str) -> Self { PartyId(s.to_string()) } }
impl From<String> for PartyId { fn from(s: String) -> Self { PartyId(s) } }
impl From<&str> for ContractId { fn from(s: &str) -> Self { ContractId(s.to_string()) } }
impl From<String> for ContractId { fn from(s: String) -> Self { ContractId(s) } }

mod sealed {
    pub trait Scalar {}
    pub trait Inner {}
    pub trait Field {}
}

/// One leaf value. No struct implements it, which is what makes a nested record
/// a compile error.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot appear in a contract payload",
    label = "not a payload type",
    note = "a payload field is bool, Int, String, PartyId, ContractId, Timestamp, Vec of those, or Option of those; an integer field is `Int`, not `i64`, because `Int` fails on overflow whatever the build"
)]
pub trait PayloadScalar: sealed::Scalar + Sized {
    fn to_scalar(&self) -> Scalar;
    fn from_scalar(s: &Scalar) -> Result<Self, String>;
    fn to_leaf_scalar(&self) -> ScalarLeaf;
    fn from_leaf_scalar(s: &ScalarLeaf) -> Result<Self, String>;
}

/// May sit inside an `Option`.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be nested inside Option or Vec in a payload",
    note = "a payload list cannot hold an absent element, and Some(None) is indistinguishable from None"
)]
pub trait PayloadInner: sealed::Inner + Sized {
    fn to_scalar(&self) -> Scalar;
    fn from_scalar(s: &Scalar) -> Result<Self, String>;
}

/// May be a payload field.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot appear in a contract payload",
    label = "not a payload type",
    note = "a payload field is bool, Int, String, PartyId, ContractId, Timestamp, Vec of those, or Option of those; an integer field is `Int`, not `i64`, because `Int` fails on overflow whatever the build"
)]
pub trait PayloadField: sealed::Field + Sized {
    /// `None` writes no leaf. Absence is how an optional field says `None`.
    fn to_leaf(&self) -> Option<Scalar>;
    fn from_leaf(s: Option<&Scalar>) -> Result<Self, String>;
}

macro_rules! scalar_kind {
    ($t:ty, $var:ident, $to:expr, $from:expr) => {
        impl sealed::Scalar for $t {}
        impl PayloadScalar for $t {
            fn to_scalar(&self) -> Scalar { let f: fn(&$t) -> Scalar = $to; f(self) }
            fn from_scalar(s: &Scalar) -> Result<Self, String> {
                match s {
                    Scalar::$var(v) => { let g: fn(&_) -> $t = $from; Ok(g(v)) }
                    other => Err(format!("expected {}, found {:?}", stringify!($var), other)),
                }
            }
            fn to_leaf_scalar(&self) -> ScalarLeaf {
                match <$t as PayloadScalar>::to_scalar(self) {
                    Scalar::Boolean(b) => ScalarLeaf::Boolean(b),
                    Scalar::Num(n) => ScalarLeaf::Num(n),
                    Scalar::Text(t) => ScalarLeaf::Text(t),
                    Scalar::Timestamp(t) => ScalarLeaf::Timestamp(t),
                    Scalar::Items(_) => unreachable!("a PayloadScalar never lowers to Items"),
                }
            }
            fn from_leaf_scalar(s: &ScalarLeaf) -> Result<Self, String> {
                let widened = match s {
                    ScalarLeaf::Boolean(b) => Scalar::Boolean(*b),
                    ScalarLeaf::Num(n) => Scalar::Num(*n),
                    ScalarLeaf::Text(t) => Scalar::Text(t.clone()),
                    ScalarLeaf::Timestamp(t) => Scalar::Timestamp(*t),
                };
                <$t as PayloadScalar>::from_scalar(&widened)
            }
        }
        // A scalar is also an inner type and a field type.
        impl sealed::Inner for $t {}
        impl PayloadInner for $t {
            fn to_scalar(&self) -> Scalar { <$t as PayloadScalar>::to_scalar(self) }
            fn from_scalar(s: &Scalar) -> Result<Self, String> { <$t as PayloadScalar>::from_scalar(s) }
        }
        impl sealed::Field for $t {}
        impl PayloadField for $t {
            fn to_leaf(&self) -> Option<Scalar> { Some(<$t as PayloadScalar>::to_scalar(self)) }
            fn from_leaf(s: Option<&Scalar>) -> Result<Self, String> {
                match s {
                    Some(v) => <$t as PayloadScalar>::from_scalar(v),
                    None => Err("missing field".to_string()),
                }
            }
        }
    };
}

scalar_kind!(bool, Boolean, |v| Scalar::Boolean(*v), |v: &bool| *v);
// `Int`, not `i64`: a ledger integer fails on overflow whatever the build profile says.
scalar_kind!(crate::Int, Num, |v: &crate::Int| Scalar::Num(v.get()), |v: &i64| crate::Int::new(*v));
scalar_kind!(String, Text, |v: &String| Scalar::Text(v.clone()), |v: &String| v.clone());

impl sealed::Scalar for PartyId {}
impl PayloadScalar for PartyId {
    fn to_scalar(&self) -> Scalar { Scalar::Text(self.0.clone()) }
    fn from_scalar(s: &Scalar) -> Result<Self, String> {
        match s { Scalar::Text(t) => Ok(PartyId(t.clone())), other => Err(format!("expected Text, found {other:?}")) }
    }
    fn to_leaf_scalar(&self) -> ScalarLeaf { ScalarLeaf::Text(self.0.clone()) }
    fn from_leaf_scalar(s: &ScalarLeaf) -> Result<Self, String> {
        match s { ScalarLeaf::Text(t) => Ok(PartyId(t.clone())), other => Err(format!("expected Text, found {other:?}")) }
    }
}
impl sealed::Inner for PartyId {}
impl PayloadInner for PartyId {
    fn to_scalar(&self) -> Scalar { <PartyId as PayloadScalar>::to_scalar(self) }
    fn from_scalar(s: &Scalar) -> Result<Self, String> { <PartyId as PayloadScalar>::from_scalar(s) }
}
impl sealed::Field for PartyId {}
impl PayloadField for PartyId {
    fn to_leaf(&self) -> Option<Scalar> { Some(<PartyId as PayloadScalar>::to_scalar(self)) }
    fn from_leaf(s: Option<&Scalar>) -> Result<Self, String> {
        match s { Some(v) => <PartyId as PayloadScalar>::from_scalar(v), None => Err("missing field".to_string()) }
    }
}

impl sealed::Scalar for ContractId {}
impl PayloadScalar for ContractId {
    fn to_scalar(&self) -> Scalar { Scalar::Text(self.0.clone()) }
    fn from_scalar(s: &Scalar) -> Result<Self, String> {
        match s { Scalar::Text(t) => Ok(ContractId(t.clone())), other => Err(format!("expected Text, found {other:?}")) }
    }
    fn to_leaf_scalar(&self) -> ScalarLeaf { ScalarLeaf::Text(self.0.clone()) }
    fn from_leaf_scalar(s: &ScalarLeaf) -> Result<Self, String> {
        match s { ScalarLeaf::Text(t) => Ok(ContractId(t.clone())), other => Err(format!("expected Text, found {other:?}")) }
    }
}
impl sealed::Inner for ContractId {}
impl PayloadInner for ContractId {
    fn to_scalar(&self) -> Scalar { <ContractId as PayloadScalar>::to_scalar(self) }
    fn from_scalar(s: &Scalar) -> Result<Self, String> { <ContractId as PayloadScalar>::from_scalar(s) }
}
impl sealed::Field for ContractId {}
impl PayloadField for ContractId {
    fn to_leaf(&self) -> Option<Scalar> { Some(<ContractId as PayloadScalar>::to_scalar(self)) }
    fn from_leaf(s: Option<&Scalar>) -> Result<Self, String> {
        match s { Some(v) => <ContractId as PayloadScalar>::from_scalar(v), None => Err("missing field".to_string()) }
    }
}

/// A decoded `Timestamp`, held to the storable range every `Timestamp` keeps, so a value a
/// mock ledger or a hand-built payload carries cannot later panic in arithmetic.
fn checked_timestamp(micros: i64) -> Result<Timestamp, String> {
    Timestamp::checked_from_micros(micros)
        .ok_or_else(|| format!("timestamp {micros} µs is outside the storable range"))
}

impl sealed::Scalar for Timestamp {}
impl PayloadScalar for Timestamp {
    fn to_scalar(&self) -> Scalar { Scalar::Timestamp(self.0) }
    fn from_scalar(s: &Scalar) -> Result<Self, String> {
        match s { Scalar::Timestamp(t) => checked_timestamp(*t), other => Err(format!("expected Timestamp, found {other:?}")) }
    }
    fn to_leaf_scalar(&self) -> ScalarLeaf { ScalarLeaf::Timestamp(self.0) }
    fn from_leaf_scalar(s: &ScalarLeaf) -> Result<Self, String> {
        match s { ScalarLeaf::Timestamp(t) => checked_timestamp(*t), other => Err(format!("expected Timestamp, found {other:?}")) }
    }
}
impl sealed::Inner for Timestamp {}
impl PayloadInner for Timestamp {
    fn to_scalar(&self) -> Scalar { <Timestamp as PayloadScalar>::to_scalar(self) }
    fn from_scalar(s: &Scalar) -> Result<Self, String> { <Timestamp as PayloadScalar>::from_scalar(s) }
}
impl sealed::Field for Timestamp {}
impl PayloadField for Timestamp {
    fn to_leaf(&self) -> Option<Scalar> { Some(<Timestamp as PayloadScalar>::to_scalar(self)) }
    fn from_leaf(s: Option<&Scalar>) -> Result<Self, String> {
        match s { Some(v) => <Timestamp as PayloadScalar>::from_scalar(v), None => Err("missing field".to_string()) }
    }
}

// A `Vec` of scalars is one `items` leaf. Its element must be a `PayloadScalar`,
// which is what makes `Vec<Vec<T>>` and `Vec<Option<T>>` compile errors.
impl<T: PayloadScalar> sealed::Inner for Vec<T> {}
impl<T: PayloadScalar> PayloadInner for Vec<T> {
    fn to_scalar(&self) -> Scalar { Scalar::Items(self.iter().map(|v| v.to_leaf_scalar()).collect()) }
    fn from_scalar(s: &Scalar) -> Result<Self, String> {
        match s {
            Scalar::Items(xs) => xs.iter().map(T::from_leaf_scalar).collect(),
            other => Err(format!("expected Items, found {other:?}")),
        }
    }
}
impl<T: PayloadScalar> sealed::Field for Vec<T> {}
impl<T: PayloadScalar> PayloadField for Vec<T> {
    fn to_leaf(&self) -> Option<Scalar> { Some(<Vec<T> as PayloadInner>::to_scalar(self)) }
    fn from_leaf(s: Option<&Scalar>) -> Result<Self, String> {
        match s { Some(v) => <Vec<T> as PayloadInner>::from_scalar(v), None => Err("missing field".to_string()) }
    }
}

// `Option` is a field type only, never an inner one. That is what makes
// `Option<Option<T>>` and `Vec<Option<T>>` compile errors.
impl<T: PayloadInner> sealed::Field for Option<T> {}
impl<T: PayloadInner> PayloadField for Option<T> {
    fn to_leaf(&self) -> Option<Scalar> { self.as_ref().map(|v| v.to_scalar()) }
    fn from_leaf(s: Option<&Scalar>) -> Result<Self, String> {
        match s { Some(v) => T::from_scalar(v).map(Some), None => Ok(None) }
    }
}

/// A struct the derive has processed.
pub trait ToPayload: Sized {
    fn leaves(&self) -> Vec<Leaf>;
    /// Rebuilds `Self` from `p.leaves`, by field name. **This does not check `p.module`,
    /// `p.name` or `p.choice` against `Self`.** Identity is checked at the host boundary
    /// instead, where the host resolves a code ref independently of the payload it received,
    /// so the two can genuinely disagree — that disagreement is what the check catches. A
    /// guest-side check here has no independent second source to compare against: it could
    /// only compare a payload against itself, which always agrees, while costing code in every
    /// WebAssembly binary. See
    /// `docs/superpowers/specs/2026-08-22-altcanton-payload-encoding-design.md` §7.
    fn from_leaves(p: &Payload) -> Result<Self, String>;
}

/// What a choice returns. `()` emits nothing; any payload field emits one leaf
/// named `result`.
pub trait ChoiceResult: Sized {
    fn to_leaves(&self) -> Vec<Leaf>;
    fn from_leaves(leaves: &[Leaf]) -> Result<Self, String>;
}

/// The single leaf name a bare (non-struct) choice result uses. Fixed here so two
/// implementations cannot disagree.
pub const RESULT_LEAF: &str = "result";

impl ChoiceResult for () {
    fn to_leaves(&self) -> Vec<Leaf> { Vec::new() }
    fn from_leaves(_: &[Leaf]) -> Result<Self, String> { Ok(()) }
}

// Explicit impls, not a blanket `impl<T: PayloadField> ChoiceResult for T`.
// A blanket would overlap the `()` impl, because coherence cannot prove that
// `()` is not a `PayloadField`. The spike hit this shape of problem once with
// PayloadField itself.
macro_rules! choice_result {
    ($($t:ty),*) => { $(
        impl ChoiceResult for $t {
            fn to_leaves(&self) -> Vec<Leaf> {
                match <$t as PayloadField>::to_leaf(self) {
                    Some(v) => vec![Leaf { path: RESULT_LEAF.to_string(), val: v }],
                    None => Vec::new(),
                }
            }
            fn from_leaves(leaves: &[Leaf]) -> Result<Self, String> {
                <$t as PayloadField>::from_leaf(
                    leaves.iter().find(|l| l.path == RESULT_LEAF).map(|l| &l.val))
            }
        }
    )* };
}

choice_result!(bool, crate::Int, String, PartyId, ContractId, Timestamp);
choice_result!(Option<bool>, Option<crate::Int>, Option<String>, Option<PartyId>, Option<ContractId>, Option<Timestamp>);
choice_result!(Vec<bool>, Vec<crate::Int>, Vec<String>, Vec<PartyId>, Vec<ContractId>, Vec<Timestamp>);
// `None` and `Some(vec![])` must stay distinguishable: an absent leaf and an empty list
// leaf are different things, so `Option<Vec<T>>` gets its own impls
// rather than falling out of the two families above.
choice_result!(
    Option<Vec<bool>>, Option<Vec<crate::Int>>, Option<Vec<String>>,
    Option<Vec<PartyId>>, Option<Vec<ContractId>>, Option<Vec<Timestamp>>
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_none_field_writes_no_leaf_and_reads_back_as_none() {
        let some: Option<crate::Int> = Some(crate::Int::new(7));
        let none: Option<crate::Int> = None;
        assert_eq!(some.to_leaf(), Some(Scalar::Num(7)));
        assert_eq!(none.to_leaf(), None);
        assert_eq!(<Option<crate::Int> as PayloadField>::from_leaf(None).unwrap(), None);
    }

    #[test]
    fn an_empty_vec_is_a_present_leaf_and_none_is_not() {
        let empty: Option<Vec<crate::Int>> = Some(vec![]);
        assert_eq!(empty.to_leaf(), Some(Scalar::Items(vec![])));
        let absent: Option<Vec<crate::Int>> = None;
        assert_eq!(absent.to_leaf(), None);
    }

    // `choice_result!` needs its own impl for `Option<Vec<T>>`, distinct from its
    // `Option<T>` and `Vec<T>` impls: a bare choice returning it must keep `None`
    // and `Some(vec![])` distinguishable through `to_leaves`/`from_leaves`, the same
    // property `an_empty_vec_is_a_present_leaf_and_none_is_not` pins at the field
    // level.
    #[test]
    fn a_bare_choice_result_keeps_none_and_an_empty_vec_apart() {
        let absent: Option<Vec<crate::Int>> = None;
        assert_eq!(ChoiceResult::to_leaves(&absent), Vec::new());
        assert_eq!(<Option<Vec<crate::Int>> as ChoiceResult>::from_leaves(&[]).unwrap(), None);

        let empty: Option<Vec<crate::Int>> = Some(vec![]);
        let leaves = ChoiceResult::to_leaves(&empty);
        assert_eq!(leaves, vec![Leaf { path: RESULT_LEAF.to_string(), val: Scalar::Items(vec![]) }]);
        assert_eq!(<Option<Vec<crate::Int>> as ChoiceResult>::from_leaves(&leaves).unwrap(), empty);
    }

    #[test]
    fn a_missing_leaf_for_a_required_field_is_an_error() {
        let got = <crate::Int as PayloadField>::from_leaf(None);
        assert_eq!(got.unwrap_err(), "missing field");
    }

    // Pins that `Timestamp` maps to `Scalar::Timestamp`, not `Scalar::Text` — the
    // one place a copy-paste from `PartyId`/`ContractId` goes wrong, and none of
    // the other tests here would catch it.
    #[test]
    fn a_timestamp_field_round_trips_through_scalar_timestamp_not_text() {
        let ts = Timestamp::from_micros(1_700_000_000_000_000);
        assert_eq!(ts.to_leaf(), Some(Scalar::Timestamp(1_700_000_000_000_000)));
        let back = <Timestamp as PayloadField>::from_leaf(Some(&Scalar::Timestamp(1_700_000_000_000_000))).unwrap();
        assert_eq!(back, ts);
        // A Text scalar must not satisfy a Timestamp field.
        let err = <Timestamp as PayloadField>::from_leaf(Some(&Scalar::Text("nope".to_string())));
        assert!(err.is_err());
    }
}
