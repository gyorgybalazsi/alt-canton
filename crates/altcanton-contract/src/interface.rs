//! Interfaces, as Daml has them (#264, the interfaces design, I2 and I3).
//!
//! An interface is declared in a module of its own with `#[interface(view = V)]` on a trait: its
//! view type, its methods, and, beside it, its choices (`impl InterfaceChoice`). A template
//! implements it with `#[implements(I)]` on an `impl IInstance for T`, which gives the view and
//! every method. A caller exercises or fetches a contract through the interface without knowing
//! its template: `l.exercise_interface(&cid, Give { .. })`, `l.fetch_interface(&cid)`.
//!
//! **An interface value is a host handle** ([`Iface`]), not a payload (design Q9). The interface's
//! own crate cannot decode a template it has never seen, so its code reaches the contract only
//! through the host: `this.view()` and every method call run in the contract's template build.

use crate::prelude::*;
use crate::schema::{PayloadType, SchemaBuilder, Ty};
use crate::{FromValue, PayloadRecord, ToValue, Value};

/// A method of an interface, as the schema describes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MethodDesc {
    pub name: &'static str,
    /// The arguments as one type: unit for none, else a record `_1`, `_2`, ….
    pub arg: Ty,
    pub result: Ty,
    /// Whether the method takes the ledger, Daml's `Update` method. The host refuses one in a
    /// party-set function, reading this flag from the interface's schema, never from the guest.
    pub update: bool,
}

/// An interface, implemented for `dyn I` by `#[interface]`. Never implement it by hand.
pub trait Interface {
    /// The interface's module, from the `module!` of the crate that declares it.
    const MODULE: &'static str;
    /// Its name in that module: the trait's identifier.
    const NAME: &'static str;
    /// The version of its module, which an instance records as the interface build it was
    /// compiled against (I9).
    const VERSION: &'static str;
    /// Each method's name and whether it is an update method.
    const METHODS: &'static [(&'static str, bool)];
    /// The interfaces this one requires, Daml's `requires` (I10), each as its module and name.
    /// Transitively closed: `#[interface]` refuses a list that misses one its entries require.
    const REQUIRES: &'static [(&'static str, &'static str)];
    /// Daml's `viewtype`, which must be a record.
    type View: PayloadRecord + PayloadType;
    /// The methods, described for the schema.
    fn describe_methods(b: &mut SchemaBuilder) -> Vec<MethodDesc>;
}

/// Interface `Self` requires interface `J` (Daml's `requires`, design I10): every template that
/// implements `Self` implements `J` too. `#[interface(.., requires(J))]` writes it; never
/// implement it by hand.
pub trait Requires<J: Interface + ?Sized>: Interface {}

/// A template that implements interface `I`. `#[implements(I)]` writes it from the instance
/// trait `#[interface]` generates; never implement it by hand.
pub trait Implements<I: Interface + ?Sized>: crate::Template {
    /// The view of this contract, as a value.
    fn view_value(&self) -> Value;
    /// Runs `method` with `arg`, the method's arguments as one value. `l` is the calling body's
    /// ledger, which an update method runs against with the caller's authority.
    fn call_method(&self, l: &dyn crate::Ledger, method: &str, arg: Value) -> Update<Value>;
}

/// A contract seen as interface `I`: a number naming an entry in the host's table for the
/// running transaction (design I3). Only the host makes one, for `this` in an interface choice
/// and for the answer to `fetch_interface`, so a guest cannot build one from a template value
/// (design Q10) and never holds the contract's payload.
pub struct Iface<I: ?Sized> {
    handle: u32,
    _p: core::marker::PhantomData<fn() -> *const I>,
}

impl<I: Interface + ?Sized> Iface<I> {
    /// The handle the host issued. Not for authors.
    #[doc(hidden)]
    pub fn from_handle(handle: u32) -> Self { Iface { handle, _p: core::marker::PhantomData } }
    #[doc(hidden)]
    pub fn handle(&self) -> u32 { self.handle }

    /// The contract's view, computed by its template build. Daml's `view this`. Allowed in
    /// controllers and choice observers, which run with no ledger.
    pub fn view(&self) -> Update<I::View> {
        <I::View as FromValue>::from_value(host::interface_view(self.handle)?)
    }

    /// A pure method, which needs no ledger. `#[interface]` generates the typed calls.
    #[doc(hidden)]
    pub fn __call_pure(&self, method: &str, arg: Value) -> Update<Value> {
        host::call_method(self.handle, method, &arg)
    }

    /// The same contract, as interface `J`, which `I` requires: Daml's `toInterface` from an
    /// interface to a required one (design I10). The contract's template build always declares
    /// `J`'s instance, because the registry refuses one that implements `I` without it; the call
    /// fails only on a node that loaded no build of `J`'s module.
    pub fn to_required<J: Interface + ?Sized>(&self) -> Update<Iface<J>>
    where
        I: Requires<J>,
    {
        match host::cast_interface(self.handle, J::MODULE, J::NAME)? {
            Some(h) => Ok(Iface::from_handle(h)),
            None => Err(format!("the contract implements {}:{} and not {}:{}, which it requires",
                I::MODULE, I::NAME, J::MODULE, J::NAME)),
        }
    }

    /// The same contract, as interface `R`, which requires `I`, when its template implements
    /// `R`: Daml's `fromInterface` between interfaces (`SBFromRequiredInterface`). `None` for a
    /// contract whose template does not.
    pub fn from_requiring<R: Requires<I> + ?Sized>(&self) -> Update<Option<Iface<R>>> {
        Ok(host::cast_interface(self.handle, R::MODULE, R::NAME)?.map(Iface::from_handle))
    }

    /// An update method, run against `l` with the calling body's authority.
    #[doc(hidden)]
    pub fn __call_update(&self, l: &dyn crate::Ledger, method: &str, arg: Value) -> Update<Value> {
        l.call_method_value(self.handle, method, &arg)
    }
}

impl<T> crate::ContractId<T> {
    /// The same id, as interface `I`: Daml's `toInterfaceContractId`, checked at compile time
    /// against `T`'s instance.
    pub fn to_interface<I: Interface + ?Sized>(self) -> crate::ContractId<I>
    where
        T: Implements<I>,
    {
        crate::ContractId::new(self.0)
    }
}

/// A choice declared by an interface (design I2): written once, in the interface's module, for
/// every template that implements it. Its controllers, observers and body read the contract only
/// through `this`. Like Daml's, it is consuming or nonconsuming, never pre- or postconsuming.
pub trait InterfaceChoice: PayloadRecord {
    type Iface: Interface + ?Sized;
    type Result: ToValue + FromValue;
    const NAME: &'static str;
    const CONSUMING: bool;
    fn controllers(&self, this: &Iface<Self::Iface>) -> Update<Vec<Party>>;
    fn choice_observers(&self, _this: &Iface<Self::Iface>) -> Update<Vec<Party>> { Ok(Vec::new()) }
    /// Runs the body. `self_id` is the exercised contract's id, Daml's `self`.
    fn exercise(self, l: &dyn crate::Ledger, this: Iface<Self::Iface>, self_id: crate::ContractId<Self::Iface>)
        -> Update<Self::Result>;
}

/// Packs a method's arguments as one value: unit for none, else a record `_1`, `_2`, ….
#[doc(hidden)]
pub fn pack_args(args: Vec<Value>) -> Value {
    if args.is_empty() {
        return Value::Unit;
    }
    Value::Record(args.into_iter().enumerate().map(|(i, v)| (format!("_{}", i + 1), v)).collect())
}

/// Unpacks `n` arguments [`pack_args`] packed, refusing any other shape.
#[doc(hidden)]
pub fn unpack_args(v: Value, n: usize) -> Update<Vec<Value>> {
    match (n, v) {
        (0, Value::Unit) => Ok(Vec::new()),
        (n, Value::Record(mut m)) if n > 0 && m.len() == n => (1..=n)
            .map(|i| m.remove(&format!("_{i}")).ok_or_else(|| format!("method argument _{i} is missing")))
            .collect(),
        (n, v) => Err(format!("a method of {n} arguments got a {}", v.kind())),
    }
}

/// The schema type of a method's arguments, as [`pack_args`] packs them.
#[doc(hidden)]
pub fn args_ty(tys: Vec<Ty>) -> Ty {
    if tys.is_empty() {
        return Ty::Unit;
    }
    Ty::Record(tys.into_iter().enumerate().map(|(i, t)| (format!("_{}", i + 1), t)).collect())
}

/// The `guest!` interface exports' helpers. Not for authors.
#[doc(hidden)]
pub fn interface_controllers<C: InterfaceChoice>(handle: u32, a: Value) -> Update<Vec<Party>> {
    <C as FromValue>::from_value(a)?.controllers(&Iface::from_handle(handle))
}
#[doc(hidden)]
pub fn interface_choice_observers<C: InterfaceChoice>(handle: u32, a: Value) -> Update<Vec<Party>> {
    <C as FromValue>::from_value(a)?.choice_observers(&Iface::from_handle(handle))
}
#[doc(hidden)]
pub fn run_interface_choice<C: InterfaceChoice>(l: &dyn crate::Ledger, cid: String, handle: u32, a: Value)
    -> Update<Value>
{
    Ok(<C as FromValue>::from_value(a)?
        .exercise(l, Iface::from_handle(handle), crate::ContractId::new(cid))?
        .to_value())
}
#[doc(hidden)]
pub fn instance_view<T: Implements<I>, I: Interface + ?Sized>(ca: crate::Payload) -> Update<Value> {
    Ok(<T as PayloadRecord>::from_fields(ca.fields)?.view_value())
}
#[doc(hidden)]
pub fn instance_method<T: Implements<I>, I: Interface + ?Sized>(
    l: &dyn crate::Ledger, ca: crate::Payload, method: &str, arg: Value,
) -> Update<Value> {
    <T as PayloadRecord>::from_fields(ca.fields)?.call_method(l, method, arg)
}

/// The calls an [`Iface`] makes without a ledger: through the host's imports in a component,
/// through the [`MockLedger`](crate::testing::MockLedger) in a native test.
pub(crate) mod host {
    use super::*;
    use crate::bindings::alt::contract::ledger as w;

    pub fn interface_view(h: u32) -> Update<Value> {
        #[cfg(all(feature = "testing", not(target_arch = "wasm32")))]
        if let Some(r) = crate::testing::handle_view(h) {
            return r;
        }
        value_in(w::interface_view(h)?)
    }

    pub fn cast_interface(h: u32, module: &str, name: &str) -> Update<Option<u32>> {
        #[cfg(all(feature = "testing", not(target_arch = "wasm32")))]
        if let Some(r) = crate::testing::handle_cast(h, module, name) {
            return r;
        }
        w::cast_interface(h, &crate::bindings::CodeRef { module: module.into(), name: name.into() })
    }

    pub fn call_method(h: u32, method: &str, arg: &Value) -> Update<Value> {
        #[cfg(all(feature = "testing", not(target_arch = "wasm32")))]
        if let Some(r) = crate::testing::handle_call(None, h, method, arg.clone()) {
            return r;
        }
        value_in(w::call_method(h, method, &value_out(arg))?)
    }

    fn node_out(n: crate::arena::Node) -> w::Node {
        use crate::arena::Node as N;
        match n {
            N::Unit => w::Node::Unit,
            N::Bool(b) => w::Node::Boolean(b),
            N::Int64(x) => w::Node::Int64(x),
            N::Numeric { mantissa, scale } => {
                let (hi, lo) = crate::arena::split_mantissa(mantissa);
                w::Node::Numeric(w::Numeric { hi, lo, scale })
            }
            N::Text(t) => w::Node::Text(t),
            N::Timestamp(t) => w::Node::Timestamp(t),
            N::Date(d) => w::Node::Date(d),
            N::Party(p) => w::Node::Party(p),
            N::ContractId(c) => w::Node::ContractId(c),
            N::List(cs) => w::Node::List(cs),
            N::Optional(c) => w::Node::Optional(c),
            N::TextMap(es) => w::Node::TextMap(es),
            N::GenMap(es) => w::Node::GenMap(es),
            N::Record(es) => w::Node::Record(es),
            N::Variant(c, x) => w::Node::Variant((c, x)),
            N::Enum(c) => w::Node::Enum(c),
        }
    }
    fn node_in(n: w::Node) -> crate::arena::Node {
        use crate::arena::Node as N;
        match n {
            w::Node::Unit => N::Unit,
            w::Node::Boolean(b) => N::Bool(b),
            w::Node::Int64(x) => N::Int64(x),
            w::Node::Numeric(n) => N::Numeric { mantissa: crate::arena::join_mantissa(n.hi, n.lo), scale: n.scale },
            w::Node::Text(t) => N::Text(t),
            w::Node::Timestamp(t) => N::Timestamp(t),
            w::Node::Date(d) => N::Date(d),
            w::Node::Party(p) => N::Party(p),
            w::Node::ContractId(c) => N::ContractId(c),
            w::Node::List(cs) => N::List(cs),
            w::Node::Optional(c) => N::Optional(c),
            w::Node::TextMap(es) => N::TextMap(es),
            w::Node::GenMap(es) => N::GenMap(es),
            w::Node::Record(es) => N::Record(es),
            w::Node::Variant((c, x)) => N::Variant(c, x),
            w::Node::Enum(c) => N::Enum(c),
        }
    }
    pub fn value_out(v: &Value) -> w::Value {
        w::Value { nodes: crate::arena::to_arena(v).into_iter().map(node_out).collect() }
    }
    pub fn value_in(v: w::Value) -> Update<Value> {
        crate::arena::from_arena(v.nodes.into_iter().map(node_in).collect())
    }
}

#[doc(hidden)]
pub use host::{value_in as __value_in, value_out as __value_out};
