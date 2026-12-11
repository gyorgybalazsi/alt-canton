//! #264, stage I-3: `requires` in the schema (design I10), the decoder's interface-module rules
//! (I1), `check_instance`'s `requires` rule, and the upgrade rules for interfaces (I9):
//! `MissingImplementation` and `TriedToUpgradeIface`.

use altcanton_contract::prelude::*;
use altcanton_contract::schema::Assembly;
use altcanton_model::schema::{
    check_instance, check_lineage, check_upgrade, decode, Schema, SchemaError, UpgradeRule, Version,
};

altcanton_contract::module!("pets", "1.0.0");

#[derive(Payload)]
pub struct PetView { pub keeper: Party }

#[interface(view = PetView)]
pub trait Pet {
    fn sound(&self) -> String;
}

/// `Pet` required: every `Walker` is a `Pet` too.
#[interface(view = PetView, requires(Pet))]
pub trait Walker {
    fn walk(&self, l: &dyn Ledger) -> Update<Int>;
}

/// Requires `Walker`, and so, closed, `Pet` as well.
#[interface(view = PetView, requires(Walker, Pet))]
pub trait Runner {}

#[derive(Payload)]
pub struct Feed { pub grams: Int }
#[choice(nonconsuming)]
impl InterfaceChoice for Feed {
    fn controllers(&self, this: &Iface<dyn Pet>) -> Update<Vec<Party>> { Ok(vec![this.view()?.keeper]) }
    fn exercise(self, _l: &dyn Ledger, this: Iface<dyn Pet>) -> Update<String> { this.sound() }
}

#[template(signatory(keeper))]
pub struct Dog { pub keeper: Party }

#[implements(Pet)]
impl PetInstance for Dog {
    fn view(&self) -> PetView { PetView { keeper: self.keeper.clone() } }
    fn sound(&self) -> String { "woof".into() }
}

#[implements(Walker)]
impl WalkerInstance for Dog {
    fn view(&self) -> PetView { PetView { keeper: self.keeper.clone() } }
    fn walk(&self, _l: &dyn Ledger) -> Update<Int> { Ok(Int::new(1)) }
}

fn v(s: &str) -> Version { Version::parse(s).unwrap() }

/// The `pets` interface module: `Pet`, `Walker` and `Runner`, and `Pet`'s `Feed`.
fn interfaces() -> Assembly {
    let mut a = Assembly::new();
    a.interface::<dyn Pet>();
    a.interface::<dyn Walker>();
    a.interface::<dyn Runner>();
    a.interface_choice::<Feed>();
    a
}

fn interface_build() -> Schema { decode(&interfaces().encode("pets", "1.0.0")).unwrap() }

/// A `dogs` template build whose `Dog` implements `Pet` and, when `walker`, `Walker`.
fn template_build(walker: bool) -> Schema {
    let mut a = Assembly::new();
    a.template::<Dog>();
    a.instance::<Dog, dyn Pet>();
    if walker {
        a.instance::<Dog, dyn Walker>();
    }
    decode(&a.encode("dogs", "1.0.0")).unwrap()
}

/// `s` at another version, as a later build of its module would be.
fn at(mut s: Schema, version: &str) -> Schema {
    s.version = v(version);
    s
}

#[test]
fn requires_reads_back_as_code_refs() {
    let s = interface_build();
    assert!(s.interfaces["Pet"].requires.is_empty());
    assert_eq!(s.interfaces["Walker"].requires.iter().collect::<Vec<_>>(), ["pets:Pet"]);
    assert_eq!(s.interfaces["Runner"].requires.iter().collect::<Vec<_>>(), ["pets:Pet", "pets:Walker"]);
}

/// I1: an interface module declares no template, so the decoder refuses one that does both.
#[test]
fn a_module_with_templates_and_interfaces_is_refused() {
    let mut a = interfaces();
    a.template::<Dog>();
    assert_eq!(decode(&a.encode("pets", "1.0.0")).unwrap_err(), SchemaError::TemplatesAndInterfaces);
}

/// A template module cannot implement an interface of its own module, which declares none.
#[test]
fn an_instance_of_an_interface_of_the_own_module_is_refused() {
    let mut a = Assembly::new();
    a.template::<Dog>();
    a.instance::<Dog, dyn Pet>();
    assert_eq!(decode(&a.encode("pets", "1.0.0")).unwrap_err(), SchemaError::InstanceOfOwnModule("pets:Pet".into()));
}

/// An instance records the version of its interface's module it was compiled against, and the
/// build's types of that module record the version too: the two must agree.
#[test]
fn an_instance_whose_version_disagrees_with_its_module_types_is_refused() {
    let mut a = Assembly::new();
    a.template::<Dog>();
    a.instance::<Dog, dyn Pet>();
    a.parts.instances[0].version = "0.9.0";
    assert_eq!(decode(&a.encode("dogs", "1.0.0")).unwrap_err(), SchemaError::InstanceVersion {
        instance: "Dog: pets:Pet".into(), recorded: "0.9.0".into(), types: "1.0.0".into() });
    // The control: the same build at the right version reads.
    let mut a = Assembly::new();
    a.template::<Dog>();
    a.instance::<Dog, dyn Pet>();
    decode(&a.encode("dogs", "1.0.0")).unwrap();
}

/// I10 in the decoder: `requires` never names its own interface, and within one module it is
/// closed. `#[interface]` refuses both at compile time; a schema written by hand meets these.
#[test]
fn a_requires_list_that_names_itself_or_is_not_closed_is_refused() {
    let mut a = interfaces();
    a.parts.interfaces.iter_mut().find(|i| i.name == "Pet").unwrap().requires = &[("pets", "Pet")];
    assert!(matches!(decode(&a.encode("pets", "1.0.0")).unwrap_err(),
        SchemaError::RequiresNotClosed(m) if m.contains("requires itself")));

    let mut a = interfaces();
    a.parts.interfaces.iter_mut().find(|i| i.name == "Runner").unwrap().requires = &[("pets", "Walker")];
    assert!(matches!(decode(&a.encode("pets", "1.0.0")).unwrap_err(),
        SchemaError::RequiresNotClosed(m) if m.contains("which requires pets:Pet")));

    // A required interface of the own module must be one the module declares.
    let mut a = interfaces();
    a.parts.interfaces.iter_mut().find(|i| i.name == "Runner").unwrap().requires = &[("pets", "Ghost")];
    assert_eq!(decode(&a.encode("pets", "1.0.0")).unwrap_err(), SchemaError::UnlistedInterface("Ghost".into()));

    // One in another module cannot be checked here, and reads.
    let mut a = interfaces();
    a.parts.interfaces.iter_mut().find(|i| i.name == "Runner").unwrap().requires =
        &[("other", "Thing"), ("pets", "Pet"), ("pets", "Walker")];
    decode(&a.encode("pets", "1.0.0")).unwrap();
}

/// I10 at load: a template build that implements `Walker` and not `Pet`, which `Walker` requires,
/// is refused against the interface build; with both instances it passes.
#[test]
fn an_instance_without_the_instances_its_interface_requires_is_refused() {
    let iface = interface_build();
    let mut a = Assembly::new();
    a.template::<Dog>();
    a.instance::<Dog, dyn Walker>();
    let only_walker = decode(&a.encode("dogs", "1.0.0")).unwrap();
    let e = check_instance(&only_walker, "Dog", "pets", "Walker", &iface).unwrap_err();
    assert!(e.contains("requires pets:Pet") && e.contains("no instance of pets:Pet"), "{e}");
    check_instance(&template_build(true), "Dog", "pets", "Walker", &iface).unwrap();
    check_instance(&template_build(true), "Dog", "pets", "Pet", &iface).unwrap();
}

/// I9: a later template build keeps every instance of the earlier one, Canton's
/// `MissingImplementation`. Adding one is allowed.
#[test]
fn a_later_build_that_drops_an_instance_is_no_upgrade() {
    let e = check_upgrade(&template_build(true), &at(template_build(false), "1.1.0")).unwrap_err();
    assert_eq!(e.rule, UpgradeRule::MissingImplementation);
    assert_eq!(e.at, "Dog's instance of pets:Walker");
    check_upgrade(&template_build(false), &at(template_build(true), "1.1.0")).unwrap();
    check_upgrade(&template_build(true), &at(template_build(true), "1.1.0")).unwrap();
}

/// I1 and Q3: every build of an interface module declares the same interfaces, Canton's
/// `TriedToUpgradeIface`. A later build with equal interfaces, which may run other bodies, passes.
#[test]
fn a_later_interface_build_that_changes_an_interface_is_no_upgrade() {
    let earlier = interface_build();
    check_upgrade(&earlier, &at(interface_build(), "1.0.1")).unwrap();
    check_lineage([&earlier, &at(interface_build(), "1.0.1"), &at(interface_build(), "2.0.0")]).unwrap();

    let refused = |later: Schema, what: &str| {
        let e = check_upgrade(&earlier, &at(later, "1.1.0")).unwrap_err();
        assert_eq!(e.rule, UpgradeRule::TriedToUpgradeIface, "{what}: {e}");
        assert!(e.at.contains(what), "{what}: {e}");
    };
    let mut s = interface_build();
    s.interfaces.get_mut("Pet").unwrap().methods.get_mut("sound").unwrap().update = true;
    refused(s, "method sound");
    let mut s = interface_build();
    s.interfaces.get_mut("Walker").unwrap().requires.clear();
    refused(s, "requires");
    let mut s = interface_build();
    s.interfaces.get_mut("Pet").unwrap().choices.get_mut("Feed").unwrap().consuming = true;
    refused(s, "choice Feed");
    let mut s = interface_build();
    s.interfaces.get_mut("Pet").unwrap().choices.clear();
    refused(s, "the choice list");
    let mut s = interface_build();
    s.interfaces.get_mut("Pet").unwrap().methods.clear();
    refused(s, "the method list");
    let mut s = interface_build();
    s.interfaces.remove("Runner");
    refused(s, "interface Runner");
    // The view's name is kept and its definition changes: the deep comparison catches it.
    let mut s = interface_build();
    s.types.get_mut("pets:PetView").unwrap().def =
        altcanton_model::schema::TyDef::Record(vec![("keeper".into(), altcanton_model::schema::Ty::Text)]);
    refused(s, "type pets:PetView");
    // Each type in a signature is compared on its face, not only its flags.
    use altcanton_model::schema::Ty;
    let mut s = interface_build();
    s.interfaces.get_mut("Pet").unwrap().methods.get_mut("sound").unwrap().result = Ty::Int64;
    refused(s, "method sound");
    let mut s = interface_build();
    s.interfaces.get_mut("Pet").unwrap().methods.get_mut("sound").unwrap().arg = Ty::Int64;
    refused(s, "method sound");
    let mut s = interface_build();
    s.interfaces.get_mut("Pet").unwrap().choices.get_mut("Feed").unwrap().arg = Ty::Int64;
    refused(s, "choice Feed");
    let mut s = interface_build();
    s.interfaces.get_mut("Pet").unwrap().choices.get_mut("Feed").unwrap().result = Ty::Int64;
    refused(s, "choice Feed");
    // The view names another record with an equal definition: a different type all the same.
    let mut s = interface_build();
    let view = s.types["pets:PetView"].clone();
    s.types.insert("pets:OtherView".into(), view);
    s.interfaces.get_mut("Pet").unwrap().view = Ty::Named("pets:OtherView".into());
    refused(s, "the view type");
    // The view's name and definition are kept and the module that declares it changes.
    let mut s = interface_build();
    s.types.get_mut("pets:PetView").unwrap().module = "elsewhere".into();
    let e = check_upgrade(&earlier, &at(s, "1.1.0")).unwrap_err();
    assert!(e.to_string().contains("pets:PetView"), "{e}");
    // An interface added in a later build is a change of the module's interfaces too.
    let mut fewer = interface_build();
    fewer.interfaces.remove("Runner");
    let e = check_upgrade(&fewer, &at(interface_build(), "1.1.0")).unwrap_err();
    assert_eq!((e.rule, e.at.as_str()), (UpgradeRule::TriedToUpgradeIface,
        "interface Runner, the interface is declared in one build only"));
}
