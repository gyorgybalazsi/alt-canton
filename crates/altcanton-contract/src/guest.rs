//! Generates a guest's WIT exports from its `Template` and `Choice` types.
//!
//! A guest must answer eight exported functions, each of which receives a code ref and has to
//! recover the Rust type it names. Writing that by hand means writing the same name up to eight
//! times, and an omission used to be silent in five of the seven. See
//! `docs/superpowers/specs/2026-08-20-altcanton-guest-dispatch-codegen-design.md` §2.
//!
//! All eight carry an error channel, so a derived table reports the key it does not know. A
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

/// The same, for an instance key: a template and an interface.
pub const fn count_quad(listed: &[(&str, &str, &str, &str)], a: &str, b: &str, c: &str, d: &str) -> usize {
    let mut count = 0;
    let mut i = 0;
    while i < listed.len() {
        let e = listed[i];
        if str_eq(e.0, a) && str_eq(e.1, b) && str_eq(e.2, c) && str_eq(e.3, d) {
            count += 1;
        }
        i += 1;
    }
    count
}

/// Whether every entry of `sub` is in `list`: `#[interface]`'s check that a `requires` list is
/// transitively closed (#264, I10).
pub const fn all_listed(sub: &[(&str, &str)], list: &[(&str, &str)]) -> bool {
    let mut i = 0;
    while i < sub.len() {
        if count_pair(list, sub[i].0, sub[i].1) == 0 {
            return false;
        }
        i += 1;
    }
    true
}

/// Whether `instances` lists template `module:name`'s instance of every interface in `requires`:
/// `guest!`'s check of Daml's `requires` (#264, I10).
pub const fn instance_requires_listed(instances: &[(&str, &str, &str, &str)], module: &str, name: &str,
    requires: &[(&str, &str)]) -> bool
{
    let mut i = 0;
    while i < requires.len() {
        if count_quad(instances, module, name, requires[i].0, requires[i].1) == 0 {
            return false;
        }
        i += 1;
    }
    true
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

/// Defines the guest's panic handler on `wasm32-unknown-unknown`. It formats the panic's message
/// and passes it to the host's `abort`, which traps with it, so a rejection says why: an overflow
/// reads `attempt to add with overflow`, and a `panic!` its own text. Only the message is sent,
/// not the location, so no file path reaches the host. `guest!` calls this; a guest that
/// hand-writes its exports calls it itself, and without it the guest does not link.
///
/// A panic inside the handler, such as an allocation failure while formatting, would re-enter
/// it. The flag sends that second entry straight to `unreachable`.
#[macro_export]
macro_rules! panic_handler {
    () => {
        #[cfg(all(target_arch = "wasm32", target_os = "unknown", not(test)))]
        #[panic_handler]
        fn __altcanton_panic(info: &::core::panic::PanicInfo<'_>) -> ! {
            static ENTERED: ::core::sync::atomic::AtomicBool = ::core::sync::atomic::AtomicBool::new(false);
            if !ENTERED.swap(true, ::core::sync::atomic::Ordering::Relaxed) {
                let msg = $crate::__private::ToString::to_string(&info.message());
                $crate::bindings::alt::contract::ledger::abort(&msg);
            }
            ::core::arch::wasm32::unreachable()
        }
    };
}

/// Maps the payload value types between `altcanton_contract` and the WIT bindings this crate
/// generates at `$crate::bindings`.
///
/// It is a macro, expanded in the guest crate, because the bindings existed only in each guest
/// until the SDK fold (S3 of the contract boilerplate design). Every arm is a one-to-one
/// variant map, and the two enums differ only in that the host's integer case is
/// called `Int` and this one is called `Num`.
///
/// **`guest!` invokes this itself**, so an ordinary guest never writes it. A guest that
/// hand-writes its dispatch table invokes it directly, at its crate root, once:
///
/// ```ignore
/// altcanton_contract::payload_bridge!();
/// ```
///
/// `adversarial-guests/probes` is the one guest that does, because its hand-written table is
/// the thing it exists to measure.
#[macro_export]
macro_rules! payload_bridge {
    () => {
        #[allow(dead_code)]
        mod __altcanton_bridge {
            use $crate::bindings::alt::contract::ledger as w;
            use $crate::arena::Node as N;
            use $crate::__private::{String, Vec};

            fn node_out(n: N) -> w::Node {
                match n {
                    N::Unit => w::Node::Unit,
                    N::Bool(b) => w::Node::Boolean(b),
                    N::Int64(x) => w::Node::Int64(x),
                    N::Numeric { mantissa, scale } => {
                        let (hi, lo) = $crate::arena::split_mantissa(mantissa);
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
            fn node_in(n: w::Node) -> N {
                match n {
                    w::Node::Unit => N::Unit,
                    w::Node::Boolean(b) => N::Bool(b),
                    w::Node::Int64(x) => N::Int64(x),
                    w::Node::Numeric(n) => N::Numeric {
                        mantissa: $crate::arena::join_mantissa(n.hi, n.lo), scale: n.scale,
                    },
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
            pub fn value_out(v: &$crate::Value) -> w::Value {
                w::Value { nodes: $crate::arena::to_arena(v).into_iter().map(node_out).collect() }
            }
            pub fn value_in(v: w::Value) -> ::core::result::Result<$crate::Value, String> {
                $crate::arena::from_arena(v.nodes.into_iter().map(node_in).collect())
            }
            pub fn payload_out(p: &$crate::Payload) -> w::Payload {
                w::Payload {
                    code: w::CodeRef { module: p.module.clone(), name: p.name.clone() },
                    choice: p.choice.clone(),
                    args: w::Value {
                        nodes: $crate::arena::fields_to_arena(&p.fields).into_iter().map(node_out).collect(),
                    },
                }
            }
            pub fn payload_in(p: w::Payload) -> ::core::result::Result<$crate::Payload, String> {
                let nodes: Vec<N> = p.args.nodes.into_iter().map(node_in).collect();
                ::core::result::Result::Ok($crate::Payload {
                    module: p.code.module,
                    name: p.code.name,
                    choice: p.choice,
                    fields: $crate::arena::fields_from_arena(nodes)?,
                })
            }
        }
    };
}

/// Generates a guest's `HostLedger`, its `impl Guest` dispatch, and its `export!` call.
///
/// The four per-choice exports iterate `choices`; the four per-template exports iterate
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
/// it exports them through the WIT bindings this crate generates, at `$crate::bindings`, so a guest
/// crate carries no bindings of its own.
///
/// ```ignore
/// altcanton_contract::guest! {
///     templates: [Counter],
///     choices:   [Increment, IncrementOther, Recur],
/// }
/// ```
// `crate::__ALTCANTON_MODULE` is deliberate: a `macro_rules!` expansion resolves `crate` against
// the crate it expands into, which is the guest crate whose `module!` declared the constant.
// `$crate` would resolve to `altcanton-contract`. Never apply clippy's suggestion here.
#[allow(clippy::crate_in_macro_def)]
#[macro_export]
macro_rules! guest {
    // B5 of the contract boilerplate design: a component names its module here, in place of a
    // separate `module!`. A crate that writes both declares the constant twice, and rustc says so.
    // The smart contract upgrading design's U1: a component names its version beside its module.
    (module: $m:literal, version: $v:literal, $($rest:tt)*) => {
        $crate::module!($m, $v);
        $crate::guest! { $($rest)* }
    };
    (module: $m:literal, $($rest:tt)*) => {
        $crate::module!($m);
        $crate::guest! { $($rest)* }
    };
    (templates: [] $(, choices: [$($ignored:ty),* $(,)?])? $(,)?) => {
        compile_error!("guest! needs at least one template; list every template this package defines");
    };
    (templates: [$first:ty $(, $tpl:ty)* $(,)?] $(,)?) => {
        compile_error!("guest! needs a choices: list; write choices: [] if this package declares no choice");
    };
    // #264, I2: an interface module's component. It declares interfaces and their choices, and
    // no template (design I1).
    (
        interfaces: [$($if:path),+ $(,)?],
        choices:    [$($ich:ty),* $(,)?]
        $(,)?
    ) => {
        const _: () = {
            const IF_KEYS: &[(&str, &str)] = &[
                $((<dyn $if as $crate::Interface>::MODULE, <dyn $if as $crate::Interface>::NAME),)+
            ];
            const CHOICE_KEYS: &[(&str, &str, &str)] = &[
                $((<<$ich as $crate::InterfaceChoice>::Iface as $crate::Interface>::MODULE,
                   <<$ich as $crate::InterfaceChoice>::Iface as $crate::Interface>::NAME,
                   <$ich as $crate::InterfaceChoice>::NAME),)*
            ];
            // Every listed interface belongs to this crate's module, once.
            $(assert!(
                $crate::str_eq(<dyn $if as $crate::Interface>::MODULE, crate::__ALTCANTON_MODULE),
                concat!("guest!: ", stringify!($if),
                        " belongs to a different module than this crate's module!() declares")
            );
            assert!(
                $crate::count_pair(IF_KEYS, <dyn $if as $crate::Interface>::MODULE,
                    <dyn $if as $crate::Interface>::NAME) == 1,
                concat!("guest!: ", stringify!($if), " is listed twice")
            );)+
            // Every listed choice's interface is listed, and no two choices share a key.
            $(assert!(
                $crate::count_pair(IF_KEYS,
                    <<$ich as $crate::InterfaceChoice>::Iface as $crate::Interface>::MODULE,
                    <<$ich as $crate::InterfaceChoice>::Iface as $crate::Interface>::NAME) >= 1,
                concat!("guest!: ", stringify!($ich), "'s interface is not listed in interfaces:")
            );
            assert!(
                $crate::count_triple(CHOICE_KEYS,
                    <<$ich as $crate::InterfaceChoice>::Iface as $crate::Interface>::MODULE,
                    <<$ich as $crate::InterfaceChoice>::Iface as $crate::Interface>::NAME,
                    <$ich as $crate::InterfaceChoice>::NAME) == 1,
                concat!("guest!: ", stringify!($ich),
                        " shares its interface and NAME with another listed choice")
            );)*
        };

        $crate::payload_bridge!();
        $crate::panic_handler!();
        $crate::guest!(@host_ledger);

        const __ALTCANTON_SELF_VERSION: &str = crate::__ALTCANTON_VERSION;
        const __NO_TEMPLATE: &str = "an interface module declares no template";

        struct Component;
        impl $crate::bindings::Guest for Component {
            fn exercise_choice(_: $crate::bindings::CodeRef, _: $crate::__private::String,
                _: $crate::bindings::Payload, _: $crate::__private::String, _: $crate::bindings::Payload)
                -> ::core::result::Result<$crate::bindings::Value, $crate::__private::String>
            { ::core::result::Result::Err(__NO_TEMPLATE.into()) }
            fn controllers(_: $crate::bindings::CodeRef, _: $crate::bindings::Payload,
                _: $crate::__private::String, _: $crate::bindings::Payload)
                -> ::core::result::Result<$crate::__private::Vec<$crate::__private::String>, $crate::__private::String>
            { ::core::result::Result::Err(__NO_TEMPLATE.into()) }
            fn choice_observers(_: $crate::bindings::CodeRef, _: $crate::bindings::Payload,
                _: $crate::__private::String, _: $crate::bindings::Payload)
                -> ::core::result::Result<$crate::__private::Vec<$crate::__private::String>, $crate::__private::String>
            { ::core::result::Result::Err(__NO_TEMPLATE.into()) }
            fn consuming(_: $crate::bindings::CodeRef, _: $crate::__private::String)
                -> ::core::result::Result<bool, $crate::__private::String>
            { ::core::result::Result::Err(__NO_TEMPLATE.into()) }
            fn signatories(_: $crate::bindings::CodeRef, _: $crate::bindings::Payload)
                -> ::core::result::Result<$crate::__private::Vec<$crate::__private::String>, $crate::__private::String>
            { ::core::result::Result::Err(__NO_TEMPLATE.into()) }
            fn observers(_: $crate::bindings::CodeRef, _: $crate::bindings::Payload)
                -> ::core::result::Result<$crate::__private::Vec<$crate::__private::String>, $crate::__private::String>
            { ::core::result::Result::Err(__NO_TEMPLATE.into()) }
            fn precond(_: $crate::bindings::CodeRef, _: $crate::bindings::Payload)
                -> ::core::result::Result<(), $crate::__private::String>
            { ::core::result::Result::Err(__NO_TEMPLATE.into()) }
            fn agreement(_: $crate::bindings::CodeRef, _: $crate::bindings::Payload)
                -> ::core::result::Result<::core::option::Option<$crate::__private::String>, $crate::__private::String>
            { ::core::result::Result::Err(__NO_TEMPLATE.into()) }
            fn module() -> $crate::__private::String { $crate::__private::String::from(crate::__ALTCANTON_MODULE) }
            fn version() -> $crate::__private::String { $crate::__private::String::from(__ALTCANTON_SELF_VERSION) }
            fn schema() -> $crate::__private::Vec<u8> {
                let mut a = $crate::schema::Assembly::new();
                $(a.interface::<dyn $if>();)+
                $(a.interface_choice::<$ich>();)*
                a.encode(crate::__ALTCANTON_MODULE, __ALTCANTON_SELF_VERSION)
            }
            fn instance_view(_: $crate::bindings::CodeRef, _: $crate::bindings::CodeRef, _: $crate::bindings::Payload)
                -> ::core::result::Result<$crate::bindings::Value, $crate::__private::String>
            { ::core::result::Result::Err(__NO_TEMPLATE.into()) }
            fn instance_method(_: $crate::bindings::CodeRef, _: $crate::bindings::CodeRef, _: $crate::__private::String,
                _: $crate::bindings::Payload, _: $crate::bindings::Value)
                -> ::core::result::Result<$crate::bindings::Value, $crate::__private::String>
            { ::core::result::Result::Err(__NO_TEMPLATE.into()) }
            fn interface_consuming(i: $crate::bindings::CodeRef, c: $crate::__private::String)
                -> ::core::result::Result<bool, $crate::__private::String>
            {
                match (i.module.as_str(), i.name.as_str(), c.as_str()) {
                    $((<<$ich as $crate::InterfaceChoice>::Iface as $crate::Interface>::MODULE,
                       <<$ich as $crate::InterfaceChoice>::Iface as $crate::Interface>::NAME,
                       <$ich as $crate::InterfaceChoice>::NAME)
                        => ::core::result::Result::Ok(<$ich as $crate::InterfaceChoice>::CONSUMING),)*
                    _ => ::core::result::Result::Err($crate::__private::format!("no interface choice {c}")),
                }
            }
            fn interface_controllers(i: $crate::bindings::CodeRef, h: u32, c: $crate::__private::String,
                a: $crate::bindings::Value)
                -> ::core::result::Result<$crate::__private::Vec<$crate::__private::String>, $crate::__private::String>
            {
                let a = __altcanton_bridge::value_in(a)?;
                let _ = (&a, h);
                match (i.module.as_str(), i.name.as_str(), c.as_str()) {
                    $((<<$ich as $crate::InterfaceChoice>::Iface as $crate::Interface>::MODULE,
                       <<$ich as $crate::InterfaceChoice>::Iface as $crate::Interface>::NAME,
                       <$ich as $crate::InterfaceChoice>::NAME)
                        => $crate::interface::interface_controllers::<$ich>(h, a).map($crate::party_strings),)*
                    _ => ::core::result::Result::Err($crate::__private::format!("no interface choice {c}")),
                }
            }
            fn interface_choice_observers(i: $crate::bindings::CodeRef, h: u32, c: $crate::__private::String,
                a: $crate::bindings::Value)
                -> ::core::result::Result<$crate::__private::Vec<$crate::__private::String>, $crate::__private::String>
            {
                let a = __altcanton_bridge::value_in(a)?;
                let _ = (&a, h);
                match (i.module.as_str(), i.name.as_str(), c.as_str()) {
                    $((<<$ich as $crate::InterfaceChoice>::Iface as $crate::Interface>::MODULE,
                       <<$ich as $crate::InterfaceChoice>::Iface as $crate::Interface>::NAME,
                       <$ich as $crate::InterfaceChoice>::NAME)
                        => $crate::interface::interface_choice_observers::<$ich>(h, a).map($crate::party_strings),)*
                    _ => ::core::result::Result::Err($crate::__private::format!("no interface choice {c}")),
                }
            }
            fn interface_exercise(i: $crate::bindings::CodeRef, cid: $crate::__private::String, h: u32,
                c: $crate::__private::String, a: $crate::bindings::Value)
                -> ::core::result::Result<$crate::bindings::Value, $crate::__private::String>
            {
                let a = __altcanton_bridge::value_in(a)?;
                let _ = (&a, &cid, h);
                match (i.module.as_str(), i.name.as_str(), c.as_str()) {
                    $((<<$ich as $crate::InterfaceChoice>::Iface as $crate::Interface>::MODULE,
                       <<$ich as $crate::InterfaceChoice>::Iface as $crate::Interface>::NAME,
                       <$ich as $crate::InterfaceChoice>::NAME)
                        => $crate::interface::run_interface_choice::<$ich>(&HostLedger, cid, h, a)
                               .map(|v| __altcanton_bridge::value_out(&v)),)*
                    _ => ::core::result::Result::Err($crate::__private::format!("no interface choice {c}")),
                }
            }
        }

        $crate::bindings::export!(Component with_types_in $crate::bindings);
    };
    // The guest's `HostLedger`: the `Ledger` a body runs against, through the host's imports.
    (@host_ledger) => {
        struct HostLedger;
        impl $crate::Ledger for HostLedger {
            fn create_payload(&self, args: &$crate::Payload) -> $crate::__private::String {
                $crate::bindings::alt::contract::ledger::create(
                    &__altcanton_bridge::payload_out(args),
                )
            }
            fn fetch_payload(&self, cid: &str) -> ::core::result::Result<$crate::Payload, $crate::__private::String> {
                $crate::bindings::alt::contract::ledger::fetch(cid)
                    .and_then(__altcanton_bridge::payload_in)
            }
            fn exercise_payload(&self, cid: &str, choice: &str, arg: &$crate::Payload)
                -> ::core::result::Result<$crate::Value, $crate::__private::String>
            {
                $crate::bindings::alt::contract::ledger::exercise(
                    cid, choice, &__altcanton_bridge::payload_out(arg),
                ).and_then(__altcanton_bridge::value_in)
            }
            fn log(&self, msg: &str) {
                $crate::bindings::alt::contract::ledger::log(msg)
            }
            fn time(&self) -> $crate::Timestamp {
                $crate::Timestamp::from_micros($crate::bindings::alt::contract::ledger::ledger_time())
            }
            fn time_before(&self, t: $crate::Timestamp) -> bool {
                $crate::bindings::alt::contract::ledger::ledger_time_before(t.micros())
            }
            fn fetch_interface_handle(&self, cid: &str, module: &str, name: &str)
                -> ::core::result::Result<u32, $crate::__private::String>
            {
                $crate::bindings::alt::contract::ledger::fetch_interface(cid, &$crate::bindings::CodeRef {
                    module: module.into(), name: name.into() })
            }
            fn exercise_interface_value(&self, cid: &str, module: &str, name: &str, choice: &str, arg: &$crate::Value)
                -> ::core::result::Result<$crate::Value, $crate::__private::String>
            {
                $crate::bindings::alt::contract::ledger::exercise_interface(cid,
                    &$crate::bindings::CodeRef { module: module.into(), name: name.into() },
                    choice, &__altcanton_bridge::value_out(arg),
                ).and_then(__altcanton_bridge::value_in)
            }
            fn call_method_value(&self, handle: u32, method: &str, arg: &$crate::Value)
                -> ::core::result::Result<$crate::Value, $crate::__private::String>
            {
                $crate::bindings::alt::contract::ledger::call_method(handle, method,
                    &__altcanton_bridge::value_out(arg)).and_then(__altcanton_bridge::value_in)
            }
        }
    };
    (
        templates: [$first:ty $(, $tpl:ty)* $(,)?],
        choices:   [$($ch:ty),* $(,)?]
        $(, instances: [$($itpl:ty : $iface:path),* $(,)?])?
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
            //     working. Issue #38 carries it. Do not add another guard here expecting to
            //     close it — measure first.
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

            // 5. no listed choice is named `Archive`. Every listed template already has one:
            //    the arms below generate it, consuming, with no argument, controlled by the
            //    template's signatories, as Daml's compiler gives every template one
            //    (`DA/Internal/Template.daml` in digital-asset/daml at 9d1d92a, read 2026-12-04).
            //    A listed `Archive` would match first in every export, so without this guard an
            //    author could override the generated choice's fixed meaning, with other
            //    controllers or a body, and the generated arm would be the unreachable one.
            $(assert!(
                !$crate::str_eq(<$ch as $crate::Choice>::NAME, $crate::ARCHIVE),
                concat!("guest!: ", stringify!($ch),
                        " is named Archive, which every listed template already has: guest! \
                         generates it, consuming and controlled by the template's signatories")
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

            // 6. #264: every instance's template is listed, by type, and no template implements
            //    one interface twice.
            const INSTANCE_KEYS: &[(&str, &str, &str, &str)] = &[
                $($((<$itpl as $crate::Template>::MODULE, <$itpl as $crate::Template>::NAME,
                     <dyn $iface as $crate::Interface>::MODULE, <dyn $iface as $crate::Interface>::NAME),)*)?
            ];
            $($(listed::<$itpl>();
            assert!(
                $crate::count_quad(INSTANCE_KEYS,
                    <$itpl as $crate::Template>::MODULE, <$itpl as $crate::Template>::NAME,
                    <dyn $iface as $crate::Interface>::MODULE, <dyn $iface as $crate::Interface>::NAME) == 1,
                concat!("guest!: ", stringify!($itpl), ": ", stringify!($iface), " is listed twice")
            );
            // 7. #264, I10: Daml's `requires`. A template that implements an interface lists its
            //    instance of every interface that one requires.
            assert!(
                $crate::instance_requires_listed(INSTANCE_KEYS,
                    <$itpl as $crate::Template>::MODULE, <$itpl as $crate::Template>::NAME,
                    <dyn $iface as $crate::Interface>::REQUIRES),
                concat!("guest!: ", stringify!($itpl), ": ", stringify!($iface),
                        " requires an interface whose instance for ", stringify!($itpl), " is not listed in instances:")
            );)*)?
            let _ = INSTANCE_KEYS;
        };

        $crate::payload_bridge!();
        $crate::panic_handler!();

        /// The version this crate's `module!` declares, named once so a missing declaration is
        /// reported once more, not once per export.
        const __ALTCANTON_SELF_VERSION: &str = crate::__ALTCANTON_VERSION;

        $crate::guest!(@host_ledger);

        struct Component;
        impl $crate::bindings::Guest for Component {
            fn exercise_choice(code: $crate::bindings::CodeRef, cid: $crate::__private::String,
                ca: $crate::bindings::Payload,
                c: $crate::__private::String, a: $crate::bindings::Payload)
                -> ::core::result::Result<$crate::bindings::Value, $crate::__private::String>
            {
                let ca = __altcanton_bridge::payload_in(ca)?;
                let a = __altcanton_bridge::payload_in(a)?;
                // A module whose templates declare no choice of their own never reads it.
                let _ = &cid;
                match (code.module.as_str(), code.name.as_str(), c.as_str()) {
                    $((<<$ch as $crate::Choice>::Tpl as $crate::Template>::MODULE,
                       <<$ch as $crate::Choice>::Tpl as $crate::Template>::NAME,
                       <$ch as $crate::Choice>::NAME)
                        => $crate::run_choice::<$ch>(&HostLedger, cid, ca, a)
                               .map(|v| __altcanton_bridge::value_out(&v)),)*
                    // The implicit Archive choice every listed template has (guard 5).
                    (<$first as $crate::Template>::MODULE, <$first as $crate::Template>::NAME, $crate::ARCHIVE)
                        => $crate::run_archive::<$first>(ca, a).map(|v| __altcanton_bridge::value_out(&v)),
                    $((<$tpl as $crate::Template>::MODULE, <$tpl as $crate::Template>::NAME, $crate::ARCHIVE)
                        => $crate::run_archive::<$tpl>(ca, a).map(|v| __altcanton_bridge::value_out(&v)),)*
                    _ => ::core::result::Result::Err($crate::__private::format!("no choice {c}")),
                }
            }
            fn controllers(code: $crate::bindings::CodeRef, ca: $crate::bindings::Payload,
                c: $crate::__private::String, a: $crate::bindings::Payload) -> ::core::result::Result<$crate::__private::Vec<$crate::__private::String>, $crate::__private::String>
            {
                let ca = __altcanton_bridge::payload_in(ca)?;
                let a = __altcanton_bridge::payload_in(a)?;
                match (code.module.as_str(), code.name.as_str(), c.as_str()) {
                    $((<<$ch as $crate::Choice>::Tpl as $crate::Template>::MODULE,
                       <<$ch as $crate::Choice>::Tpl as $crate::Template>::NAME,
                       <$ch as $crate::Choice>::NAME)
                        => $crate::choice_controllers::<$ch>(ca, a)
                               .map($crate::party_strings),)*
                    // The implicit Archive choice every listed template has (guard 5).
                    (<$first as $crate::Template>::MODULE, <$first as $crate::Template>::NAME, $crate::ARCHIVE)
                        => $crate::archive_controllers::<$first>(ca, a).map($crate::party_strings),
                    $((<$tpl as $crate::Template>::MODULE, <$tpl as $crate::Template>::NAME, $crate::ARCHIVE)
                        => $crate::archive_controllers::<$tpl>(ca, a).map($crate::party_strings),)*
                    _ => ::core::result::Result::Err($crate::__private::format!("no choice {c}")),
                }
            }
            fn choice_observers(code: $crate::bindings::CodeRef, ca: $crate::bindings::Payload,
                c: $crate::__private::String, a: $crate::bindings::Payload) -> ::core::result::Result<$crate::__private::Vec<$crate::__private::String>, $crate::__private::String>
            {
                let ca = __altcanton_bridge::payload_in(ca)?;
                let a = __altcanton_bridge::payload_in(a)?;
                match (code.module.as_str(), code.name.as_str(), c.as_str()) {
                    $((<<$ch as $crate::Choice>::Tpl as $crate::Template>::MODULE,
                       <<$ch as $crate::Choice>::Tpl as $crate::Template>::NAME,
                       <$ch as $crate::Choice>::NAME)
                        => $crate::choice_observers_of::<$ch>(ca, a)
                               .map($crate::party_strings),)*
                    // The implicit Archive choice every listed template has (guard 5).
                    (<$first as $crate::Template>::MODULE, <$first as $crate::Template>::NAME, $crate::ARCHIVE)
                        => $crate::archive_choice_observers::<$first>(ca, a).map($crate::party_strings),
                    $((<$tpl as $crate::Template>::MODULE, <$tpl as $crate::Template>::NAME, $crate::ARCHIVE)
                        => $crate::archive_choice_observers::<$tpl>(ca, a).map($crate::party_strings),)*
                    _ => ::core::result::Result::Err($crate::__private::format!("no choice {c}")),
                }
            }
            // Step 1's asserts hold every listed template to this crate's `module!`, so the
            // first one's module is the crate's. Naming `__ALTCANTON_MODULE` here instead would
            // report a missing declaration twice.
            fn module() -> $crate::__private::String {
                $crate::__private::String::from(<$first as $crate::Template>::MODULE)
            }
            // U1 and U2 of the smart contract upgrading design. The host reads both at load.
            fn version() -> $crate::__private::String {
                $crate::__private::String::from(__ALTCANTON_SELF_VERSION)
            }
            fn schema() -> $crate::__private::Vec<u8> {
                let mut a = $crate::schema::Assembly::new();
                a.template::<$first>();
                $(a.template::<$tpl>();)*
                $(a.choice::<$ch>();)*
                $($(a.instance::<$itpl, dyn $iface>();)*)?
                a.encode(<$first as $crate::Template>::MODULE, __ALTCANTON_SELF_VERSION)
            }
            fn instance_view(code: $crate::bindings::CodeRef, i: $crate::bindings::CodeRef,
                ca: $crate::bindings::Payload)
                -> ::core::result::Result<$crate::bindings::Value, $crate::__private::String>
            {
                let ca = __altcanton_bridge::payload_in(ca)?;
                let _ = &ca;
                match (code.module.as_str(), code.name.as_str(), i.module.as_str(), i.name.as_str()) {
                    $($((<$itpl as $crate::Template>::MODULE, <$itpl as $crate::Template>::NAME,
                         <dyn $iface as $crate::Interface>::MODULE, <dyn $iface as $crate::Interface>::NAME)
                        => $crate::interface::instance_view::<$itpl, dyn $iface>(ca)
                               .map(|v| __altcanton_bridge::value_out(&v)),)*)?
                    _ => ::core::result::Result::Err($crate::__private::format!(
                        "{}:{} has no instance of {}:{}", code.module, code.name, i.module, i.name)),
                }
            }
            fn instance_method(code: $crate::bindings::CodeRef, i: $crate::bindings::CodeRef,
                m: $crate::__private::String, ca: $crate::bindings::Payload, a: $crate::bindings::Value)
                -> ::core::result::Result<$crate::bindings::Value, $crate::__private::String>
            {
                let ca = __altcanton_bridge::payload_in(ca)?;
                let a = __altcanton_bridge::value_in(a)?;
                let _ = (&ca, &a, &m);
                match (code.module.as_str(), code.name.as_str(), i.module.as_str(), i.name.as_str()) {
                    $($((<$itpl as $crate::Template>::MODULE, <$itpl as $crate::Template>::NAME,
                         <dyn $iface as $crate::Interface>::MODULE, <dyn $iface as $crate::Interface>::NAME)
                        => $crate::interface::instance_method::<$itpl, dyn $iface>(&HostLedger, ca, &m, a)
                               .map(|v| __altcanton_bridge::value_out(&v)),)*)?
                    _ => ::core::result::Result::Err($crate::__private::format!(
                        "{}:{} has no instance of {}:{}", code.module, code.name, i.module, i.name)),
                }
            }
            fn interface_consuming(_: $crate::bindings::CodeRef, _: $crate::__private::String)
                -> ::core::result::Result<bool, $crate::__private::String>
            { ::core::result::Result::Err("a template's module declares no interface".into()) }
            fn interface_controllers(_: $crate::bindings::CodeRef, _: u32, _: $crate::__private::String,
                _: $crate::bindings::Value)
                -> ::core::result::Result<$crate::__private::Vec<$crate::__private::String>, $crate::__private::String>
            { ::core::result::Result::Err("a template's module declares no interface".into()) }
            fn interface_choice_observers(_: $crate::bindings::CodeRef, _: u32, _: $crate::__private::String,
                _: $crate::bindings::Value)
                -> ::core::result::Result<$crate::__private::Vec<$crate::__private::String>, $crate::__private::String>
            { ::core::result::Result::Err("a template's module declares no interface".into()) }
            fn interface_exercise(_: $crate::bindings::CodeRef, _: $crate::__private::String, _: u32,
                _: $crate::__private::String, _: $crate::bindings::Value)
                -> ::core::result::Result<$crate::bindings::Value, $crate::__private::String>
            { ::core::result::Result::Err("a template's module declares no interface".into()) }
            fn consuming(code: $crate::bindings::CodeRef, c: $crate::__private::String) -> ::core::result::Result<bool, $crate::__private::String> {
                match (code.module.as_str(), code.name.as_str(), c.as_str()) {
                    $((<<$ch as $crate::Choice>::Tpl as $crate::Template>::MODULE,
                       <<$ch as $crate::Choice>::Tpl as $crate::Template>::NAME,
                       <$ch as $crate::Choice>::NAME)
                        => ::core::result::Result::Ok($crate::choice_consuming::<$ch>()),)*
                    // The implicit Archive choice every listed template has (guard 5).
                    (<$first as $crate::Template>::MODULE, <$first as $crate::Template>::NAME, $crate::ARCHIVE)
                        => ::core::result::Result::Ok(true),
                    $((<$tpl as $crate::Template>::MODULE, <$tpl as $crate::Template>::NAME, $crate::ARCHIVE)
                        => ::core::result::Result::Ok(true),)*
                    _ => ::core::result::Result::Err($crate::__private::format!("no choice {c}")),
                }
            }
            fn signatories(code: $crate::bindings::CodeRef, ca: $crate::bindings::Payload)
                -> ::core::result::Result<$crate::__private::Vec<$crate::__private::String>, $crate::__private::String>
            {
                let ca = __altcanton_bridge::payload_in(ca)?;
                match (code.module.as_str(), code.name.as_str()) {
                    (<$first as $crate::Template>::MODULE, <$first as $crate::Template>::NAME)
                        => $crate::tpl_signatories::<$first>(ca).map($crate::party_strings),
                    $((<$tpl as $crate::Template>::MODULE, <$tpl as $crate::Template>::NAME)
                        => $crate::tpl_signatories::<$tpl>(ca).map($crate::party_strings),)*
                    _ => ::core::result::Result::Err($crate::__private::ToString::to_string("unknown template")),
                }
            }
            fn observers(code: $crate::bindings::CodeRef, ca: $crate::bindings::Payload)
                -> ::core::result::Result<$crate::__private::Vec<$crate::__private::String>, $crate::__private::String>
            {
                let ca = __altcanton_bridge::payload_in(ca)?;
                match (code.module.as_str(), code.name.as_str()) {
                    (<$first as $crate::Template>::MODULE, <$first as $crate::Template>::NAME)
                        => $crate::tpl_observers::<$first>(ca).map($crate::party_strings),
                    $((<$tpl as $crate::Template>::MODULE, <$tpl as $crate::Template>::NAME)
                        => $crate::tpl_observers::<$tpl>(ca).map($crate::party_strings),)*
                    _ => ::core::result::Result::Err($crate::__private::ToString::to_string("unknown template")),
                }
            }
            fn precond(code: $crate::bindings::CodeRef, ca: $crate::bindings::Payload)
                -> ::core::result::Result<(), $crate::__private::String>
            {
                let ca = __altcanton_bridge::payload_in(ca)?;
                match (code.module.as_str(), code.name.as_str()) {
                    (<$first as $crate::Template>::MODULE, <$first as $crate::Template>::NAME)
                        => $crate::tpl_precond::<$first>(ca),
                    $((<$tpl as $crate::Template>::MODULE, <$tpl as $crate::Template>::NAME)
                        => $crate::tpl_precond::<$tpl>(ca),)*
                    _ => ::core::result::Result::Err($crate::__private::ToString::to_string("unknown template")),
                }
            }
            fn agreement(code: $crate::bindings::CodeRef, ca: $crate::bindings::Payload)
                -> ::core::result::Result<::core::option::Option<$crate::__private::String>, $crate::__private::String>
            {
                let ca = __altcanton_bridge::payload_in(ca)?;
                match (code.module.as_str(), code.name.as_str()) {
                    (<$first as $crate::Template>::MODULE, <$first as $crate::Template>::NAME)
                        => $crate::tpl_agreement::<$first>(ca),
                    $((<$tpl as $crate::Template>::MODULE, <$tpl as $crate::Template>::NAME)
                        => $crate::tpl_agreement::<$tpl>(ca),)*
                    _ => ::core::result::Result::Err($crate::__private::ToString::to_string("unknown template")),
                }
            }
        }

        $crate::bindings::export!(Component with_types_in $crate::bindings);
    };
}

#[cfg(test)]
mod tests {

    use crate::bindings::Guest as _;
    use crate::{Choice, ContractId, Ledger, Party, PartyId, Payload, Template, Value};
    use crate::bindings::alt::contract::ledger::Node as W;
    use alloc::collections::BTreeMap;

    fn party(s: &str) -> PartyId { PartyId(s.to_string()) }

    #[derive(crate::Payload)]
    pub struct Counter { pub owner: PartyId, pub count: crate::Int }
    #[crate::template]
    impl Template for Counter {
        fn signatories(&self) -> Vec<Party> { vec![self.owner.clone()] }
        fn observers(&self) -> Vec<Party> { vec![party("watcher")] }
        fn precond(&self) -> Result<(), String> {
            if self.count < 0 { Err("count must be >= 0".into()) } else { Ok(()) }
        }
        fn agreement(&self) -> Option<String> {
            Some(format!("{} keeps count {}", self.owner.0, self.count))
        }
    }

    /// A template with no choices, so it reaches the table only through `templates`.
    #[derive(crate::Payload)]
    pub struct Note { pub owner: PartyId }
    #[crate::template]
    impl Template for Note {
        fn signatories(&self) -> Vec<Party> { vec![self.owner.clone()] }
    }

    #[derive(crate::Payload)]
    pub struct Bump;
    #[crate::choice]
    impl Choice for Bump {
        type Tpl = Counter;
        type Result = ();
        const CONSUMING: bool = true;
        fn controllers(&self, t: &Counter) -> Vec<Party> { vec![t.owner.clone()] }
        fn choice_observers(&self, _t: &Counter) -> Vec<Party> { vec![party("peer")] }
        fn exercise(self, _l: &dyn Ledger, _t: Counter) -> Result<(), String> { Ok(()) }
    }

    /// Carries a field, so a choice argument missing its field has somewhere to fail.
    /// `Bump` is a unit struct and has no field to miss, so it cannot cover that path.
    #[derive(crate::Payload)]
    pub struct Rename { pub to: PartyId }
    #[crate::choice]
    impl Choice for Rename {
        type Tpl = Counter;
        type Result = ContractId<Counter>;
        const CONSUMING: bool = false;
        fn controllers(&self, _t: &Counter) -> Vec<Party> { vec![self.to.clone()] }
        fn exercise(self, _l: &dyn Ledger, _t: Counter) -> Result<ContractId<Counter>, String> {
            Ok(ContractId::new("cid:0"))
        }
    }

    /// Reached through `Tick::Tpl` as well as through `templates:`. Guard 4 requires
    /// the second: a choice's template must be listed, by type.
    #[derive(crate::Payload)]
    pub struct Ping { pub owner: PartyId }
    #[crate::template]
    impl Template for Ping {
        fn signatories(&self) -> Vec<Party> { vec![self.owner.clone()] }
        fn observers(&self) -> Vec<Party> { vec![party("listener")] }
        fn precond(&self) -> Result<(), String> {
            if self.owner.0.is_empty() { Err("owner required".into()) } else { Ok(()) }
        }
    }

    #[derive(crate::Payload)]
    pub struct Tick;
    #[crate::choice]
    impl Choice for Tick {
        type Tpl = Ping;
        type Result = ();
        const CONSUMING: bool = false;
        fn controllers(&self, t: &Ping) -> Vec<Party> { vec![t.owner.clone()] }
        fn exercise(self, _l: &dyn Ledger, _t: Ping) -> Result<(), String> { Ok(()) }
    }

    crate::guest! {
        templates: [Counter, Note, Ping],
        choices:   [Bump, Rename, Tick],
    }

    /// A template payload as it reaches an export: through the same bridge a real
    /// guest uses, so these tests exercise the conversion rather than bypassing it.
    fn wit(p: &Payload) -> crate::bindings::Payload { __altcanton_bridge::payload_out(p) }

    fn counter_args() -> crate::bindings::Payload {
        wit(&crate::payload_of(&Counter { owner: party("alice"), count: crate::Int::new(1) }))
    }
    fn bump_arg() -> crate::bindings::Payload { wit(&crate::choice_payload(&Bump)) }

    fn demo(name: &str) -> crate::bindings::CodeRef {
        crate::bindings::CodeRef { module: "demo".into(), name: name.into() }
    }
    /// A matching template name under a module this guest does not define.
    fn foreign(name: &str) -> crate::bindings::CodeRef {
        crate::bindings::CodeRef { module: "other".into(), name: name.into() }
    }

    fn archive_arg(fields: BTreeMap<String, Value>) -> crate::bindings::Payload { archive_arg_of::<Counter>(fields) }
    fn archive_arg_of<T: Template>(fields: BTreeMap<String, Value>) -> crate::bindings::Payload {
        wit(&crate::archive_args::<T, _>(|module, name, choice, _| Payload {
            module: module.into(), name: name.into(), choice: Some(choice.into()), fields }))
    }
    /// Whether a result crossed as the unit value: one node, `unit`.
    fn is_unit(v: &crate::bindings::Value) -> bool { matches!(v.nodes.as_slice(), [W::Unit]) }

    /// Every listed template answers for `Archive` without declaring it: consuming, controlled
    /// by its signatories, with no choice observers and an empty result, as Daml's compiler
    /// gives every template the same choice.
    #[test]
    fn every_listed_template_has_the_implicit_archive_choice() {
        assert_eq!(Component::consuming(demo("Counter"), crate::ARCHIVE.into()), Ok(true));
        assert_eq!(Component::consuming(demo("Ping"), crate::ARCHIVE.into()), Ok(true));
        assert_eq!(Component::controllers(demo("Counter"), counter_args(), crate::ARCHIVE.into(),
            archive_arg(BTreeMap::new())), Ok(vec!["alice".to_string()]));
        assert_eq!(Component::choice_observers(demo("Counter"), counter_args(), crate::ARCHIVE.into(),
            archive_arg(BTreeMap::new())), Ok(vec![]));
        assert_eq!(Component::exercise_choice(demo("Counter"), "c0".into(), counter_args(), crate::ARCHIVE.into(),
            archive_arg(BTreeMap::new())).map(|v| is_unit(&v)), Ok(true));
    }

    /// The same through a template listed after the first, which the macro reaches through
    /// another repetition. `Ping` has an observer, so the controllers being `[carol]` alone
    /// says they are the signatories, not the stakeholders.
    #[test]
    fn a_template_listed_after_the_first_has_the_same_archive_choice() {
        let ping = || wit(&crate::payload_of(&Ping { owner: party("carol") }));
        let arg = || archive_arg_of::<Ping>(BTreeMap::new());
        assert_eq!(Component::controllers(demo("Ping"), ping(), crate::ARCHIVE.into(), arg()),
            Ok(vec!["carol".to_string()]));
        assert_eq!(Component::choice_observers(demo("Ping"), ping(), crate::ARCHIVE.into(), arg()),
            Ok(vec![]));
        assert_eq!(Component::exercise_choice(demo("Ping"), "c0".into(), ping(), crate::ARCHIVE.into(), arg())
            .map(|v| is_unit(&v)), Ok(true));
        // A `Counter`'s arguments do not decode as a `Ping`, so each export decodes its own.
        assert!(Component::controllers(demo("Ping"), counter_args(), crate::ARCHIVE.into(), arg()).is_err());
    }

    /// `Archive` takes no argument, so a field is refused as an unknown field would be.
    #[test]
    fn the_implicit_archive_choice_refuses_an_argument() {
        let leaf = BTreeMap::from([("extra".to_string(), Value::Int64(1))]);
        let r = Component::exercise_choice(demo("Counter"), "c0".into(), counter_args(), crate::ARCHIVE.into(),
            archive_arg(leaf.clone()));
        assert!(matches!(r, Err(ref m) if m.contains("extra")), "{r:?}");
        let r = Component::controllers(demo("Counter"), counter_args(), crate::ARCHIVE.into(),
            archive_arg(leaf.clone()));
        assert!(matches!(r, Err(ref m) if m.contains("extra")), "{r:?}");
        let r = Component::choice_observers(demo("Counter"), counter_args(), crate::ARCHIVE.into(),
            archive_arg(leaf));
        assert!(matches!(r, Err(ref m) if m.contains("extra")), "{r:?}");
    }

    /// Each export decodes the contract argument before it answers, as `run_choice` and its
    /// siblings do, so a contract argument of the wrong template is refused by every one.
    #[test]
    fn every_archive_export_decodes_the_contract_argument() {
        let ping = || wit(&crate::payload_of(&Ping { owner: party("carol") }));
        let r = Component::choice_observers(demo("Counter"), ping(), crate::ARCHIVE.into(), archive_arg(BTreeMap::new()));
        assert!(r.is_err(), "{r:?}");
        let r = Component::exercise_choice(demo("Counter"), "c0".into(), ping(), crate::ARCHIVE.into(), archive_arg(BTreeMap::new()));
        assert!(r.is_err(), "{r:?}");
    }

    /// A template this guest does not list has no `Archive` here either.
    #[test]
    fn a_foreign_template_has_no_archive_choice_here() {
        assert!(Component::consuming(foreign("Counter"), crate::ARCHIVE.into()).is_err());
    }

    #[test]
    fn every_per_choice_export_answers_for_a_listed_choice() {
        assert_eq!(Component::consuming(demo("Counter"), "Bump".into()), Ok(true));
        assert_eq!(
            Component::controllers(demo("Counter"), counter_args(), "Bump".into(), bump_arg()),
            Ok(vec!["alice".to_string()])
        );
        assert_eq!(
            Component::choice_observers(demo("Counter"), counter_args(), "Bump".into(), bump_arg()),
            Ok(vec!["peer".to_string()])
        );
        // `Bump::Result` is `()`, which crosses as the unit value. A choice that returns
        // something is covered by `a_choice_result_crosses_as_one_value` below.
        let out = Component::exercise_choice(demo("Counter"), "c0".into(), counter_args(), "Bump".into(), bump_arg());
        assert!(out.as_ref().is_ok_and(is_unit), "got: {out:?}");
    }

    /// The result path. A `ContractId` result is one value of the contract id kind, and it
    /// crosses the bridge as a one-node arena.
    #[test]
    fn a_choice_result_crosses_as_one_value() {
        let arg = wit(&crate::choice_payload(&Rename { to: party("bob") }));
        let out = Component::exercise_choice(demo("Counter"), "c0".into(), counter_args(), "Rename".into(), arg)
            .unwrap();
        assert!(matches!(out.nodes.as_slice(), [W::ContractId(c)] if c == "cid:0"), "got: {out:?}");
    }

    /// Every kind the bridge can carry, nested, out and back, unchanged. Nothing else compares
    /// the two node enums arm by arm, and a swapped arm is invisible in one direction alone.
    #[test]
    fn the_bridge_round_trips_every_value_kind() {
        let fields = BTreeMap::from([
            ("u".to_string(), Value::Unit),
            ("b".to_string(), Value::Bool(true)), ("f".to_string(), Value::Bool(false)),
            ("n".to_string(), Value::Int64(-7)),
            ("d".to_string(), Value::Numeric { mantissa: -(10i128.pow(37)) - 5, scale: 3 }),
            ("t".to_string(), Value::Text("x".into())),
            ("ts".to_string(), Value::Timestamp(1_700_000_000_000_000)),
            ("dt".to_string(), Value::Date(-4)),
            ("p".to_string(), Value::Party("alice".into())),
            ("c".to_string(), Value::ContractId("00ab".into())),
            ("xs".to_string(), Value::List(vec![Value::List(vec![Value::Int64(1)])])),
            ("o".to_string(), Value::Optional(Some(Box::new(Value::Optional(None))))),
            ("tm".to_string(), Value::TextMap(BTreeMap::from([("k".to_string(), Value::Unit)]))),
            ("gm".to_string(), Value::GenMap(vec![(Value::Int64(2), Value::Bool(false))])),
            ("r".to_string(), Value::Record(BTreeMap::from([("in".to_string(), Value::Enum("Red".into()))]))),
            ("v".to_string(), Value::Variant("Some".into(), Box::new(Value::Int64(3)))),
        ]);
        let p = Payload {
            module: "demo".into(), name: "Counter".into(),
            choice: Some("Bump".into()), fields,
        };
        let back = __altcanton_bridge::payload_in(__altcanton_bridge::payload_out(&p)).unwrap();
        assert_eq!(back, p);
        let v = Value::Record(p.fields.clone());
        assert_eq!(__altcanton_bridge::value_in(__altcanton_bridge::value_out(&v)).unwrap(), v);
    }

    #[test]
    fn every_per_template_export_answers_for_a_listed_template() {
        assert_eq!(Component::signatories(demo("Counter"), counter_args()), Ok(vec!["alice".to_string()]));
        assert_eq!(Component::observers(demo("Counter"), counter_args()), Ok(vec!["watcher".to_string()]));
        assert_eq!(Component::precond(demo("Counter"), counter_args()), Ok(()));
        assert_eq!(
            Component::agreement(demo("Counter"), counter_args()),
            Ok(Some("alice keeps count 1".to_string()))
        );
    }

    /// A template a choice reaches through `Choice::Tpl` is now also listed, and it
    /// answers on the per-template exports. Guard 4 is what forces the listing.
    #[test]
    fn a_choices_template_is_listed_and_answers() {
        let pa = || wit(&crate::payload_of(&Ping { owner: party("carol") }));
        assert_eq!(Component::signatories(demo("Ping"), pa()), Ok(vec!["carol".to_string()]));
        assert_eq!(Component::observers(demo("Ping"), pa()), Ok(vec!["listener".to_string()]));
        assert_eq!(Component::precond(demo("Ping"), pa()), Ok(()));
    }

    #[test]
    fn a_template_with_no_choices_still_gets_its_rows() {
        let ca = || wit(&crate::payload_of(&Note { owner: party("bob") }));
        assert_eq!(Component::signatories(demo("Note"), ca()), Ok(vec!["bob".to_string()]));
        assert_eq!(Component::observers(demo("Note"), ca()), Ok(Vec::<String>::new()));
        assert_eq!(Component::precond(demo("Note"), ca()), Ok(()));
        // `Note` declares no agreement, so the default answers `None` rather than an empty text.
        assert_eq!(Component::agreement(demo("Note"), ca()), Ok(None));
    }

    /// The text is computed from the argument the host passes, not fixed per template.
    #[test]
    fn agreement_reads_the_contract_argument() {
        let ca = wit(&crate::payload_of(&Counter { owner: party("bob"), count: crate::Int::new(7) }));
        assert_eq!(Component::agreement(demo("Counter"), ca), Ok(Some("bob keeps count 7".to_string())));
    }

    #[test]
    fn an_unknown_or_foreign_template_is_rejected_by_agreement() {
        assert_eq!(Component::agreement(demo("Nope"), counter_args()), Err("unknown template".into()));
        assert_eq!(Component::agreement(foreign("Counter"), counter_args()), Err("unknown template".into()));
    }

    /// A malformed argument is reported, not answered as "no agreement". `None` means the
    /// template declares none, and a decode failure must not be mistaken for that.
    #[test]
    fn agreement_reports_an_undecodable_argument() {
        let ca = wit(&crate::payload_of(&Note { owner: party("bob") }));
        assert!(Component::agreement(demo("Counter"), ca).is_err());
    }

    #[test]
    fn precond_still_reports_an_author_failure() {
        let ca = wit(&crate::payload_of(&Counter { owner: party("alice"), count: crate::Int::new(-1) }));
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
        let err = Component::exercise_choice(demo("Counter"), "c0".into(), counter_args(), "Ghost".into(), bump_arg())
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
        assert!(Component::exercise_choice(foreign("Counter"), "c0".into(), counter_args(), "Bump".into(), bump_arg()).is_err());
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
        assert_eq!(
            Component::controllers(demo("Nope"), counter_args(), "Bump".into(), bump_arg()),
            Err("no choice Bump".into())
        );
    }

    // These five exports had no error channel until the codegen spec's §14 item 1.
    // Each answered emptily for a key it did not know, and the host could not tell
    // that apart from an author who computed no parties. The test this replaces was
    // written to pin that silence, so this rename is the change made visible.
    #[test]
    fn the_five_exports_report_a_key_they_do_not_know() {
        assert_eq!(Component::signatories(demo("Nope"), counter_args()), Err("unknown template".into()));
        assert_eq!(Component::observers(demo("Nope"), counter_args()), Err("unknown template".into()));
        assert_eq!(
            Component::controllers(demo("Counter"), counter_args(), "Ghost".into(), bump_arg()),
            Err("no choice Ghost".into())
        );
        assert_eq!(
            Component::choice_observers(demo("Counter"), counter_args(), "Ghost".into(), bump_arg()),
            Err("no choice Ghost".into())
        );
        assert_eq!(Component::consuming(demo("Counter"), "Ghost".into()), Err("no choice Ghost".into()));
    }

    /// The decode failure the four list exports used to swallow. `Rename` is a listed
    /// choice, so this reaches its arm and fails inside the helper rather than falling
    /// through. Before the change it answered an empty list, which the host reported as
    /// an author who computed no parties.
    #[test]
    fn an_undecodable_choice_argument_is_reported_not_swallowed() {
        let empty = wit(&Payload {
            module: "demo".into(), name: "Counter".into(),
            choice: Some("Rename".into()), fields: BTreeMap::new(),
        });
        let err = Component::controllers(demo("Counter"), counter_args(), "Rename".into(), empty)
            .unwrap_err();
        assert!(err.contains("to"), "message should carry the decode fault, got: {err}");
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
