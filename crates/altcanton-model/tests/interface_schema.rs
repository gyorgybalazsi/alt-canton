//! #264, stage I-2: the schema's interface and instance sections, written by `Assembly` and read
//! back by `decode`, and `check_instance`, which the registry runs at load (design I9).

use altcanton_contract::prelude::*;
use altcanton_contract::schema::Assembly;
use altcanton_model::schema::{check_instance, decode, Schema, SchemaError, Ty};

altcanton_contract::module!("pets", "1.0.0");

#[derive(Payload)]
pub struct PetView { pub keeper: Party, pub name: String }

#[interface(view = PetView)]
pub trait Pet {
    fn sound(&self) -> String;
    fn rehome(&self, l: &dyn Ledger, to: Party) -> Update<ContractId<dyn Pet>>;
}

#[derive(Payload)]
pub struct Feed { pub grams: Int }
#[choice(nonconsuming)]
impl InterfaceChoice for Feed {
    fn controllers(&self, this: &Iface<dyn Pet>) -> Update<Vec<Party>> { Ok(vec![this.view()?.keeper]) }
    fn exercise(self, _l: &dyn Ledger, this: Iface<dyn Pet>) -> Update<String> { this.sound() }
}

#[template(signatory(keeper))]
pub struct Dog { pub keeper: Party, pub name: String }

#[implements(Pet)]
impl PetInstance for Dog {
    fn view(&self) -> PetView { PetView { keeper: self.keeper.clone(), name: self.name.clone() } }
    fn sound(&self) -> String { "woof".into() }
    fn rehome(&self, l: &dyn Ledger, to: Party) -> Update<ContractId<dyn Pet>> {
        Ok(l.create(&Dog { keeper: to, name: self.name.clone() })?.to_interface())
    }
}

fn interface_build() -> Schema {
    let mut a = Assembly::new();
    a.interface::<dyn Pet>();
    a.interface_choice::<Feed>();
    decode(&a.encode("pets", "1.0.0")).unwrap()
}

fn template_build() -> Schema {
    let mut a = Assembly::new();
    a.template::<Dog>();
    a.instance::<Dog, dyn Pet>();
    // Another module than the interface's: a module that declares templates declares no
    // interface, and an instance of its own module's is refused (#264, I1).
    decode(&a.encode("dogs", "1.0.0")).unwrap()
}

#[test]
fn an_interface_reads_back_with_its_methods_and_choices() {
    let s = interface_build();
    assert!(s.templates.is_empty());
    let pet = &s.interfaces["Pet"];
    assert_eq!(pet.view, Ty::Named("pets:PetView".into()));
    assert!(!pet.methods["sound"].update);
    assert!(pet.methods["rehome"].update);
    assert_eq!(pet.methods["sound"].result, Ty::Text);
    assert_eq!(pet.methods["rehome"].result, Ty::ContractId(Box::new(Ty::Interface("pets:Pet".into()))));
    assert!(!pet.choices["Feed"].consuming);
    assert_eq!(pet.choices["Feed"].result, Ty::Text);
}

#[test]
fn an_instance_reads_back_and_matches_its_interface() {
    let s = template_build();
    let i = s.instance("Dog", "pets", "Pet").expect("the instance is listed");
    assert_eq!(i.view, Ty::Named("pets:PetView".into()));
    assert_eq!(i.methods.len(), 2);
    check_instance(&s, "Dog", "pets", "Pet", &interface_build()).unwrap();
}

/// A build compiled against another shape of the interface is refused: a flipped update flag
/// would let a party-set function run an update, and a changed view type would hand the
/// interface's code a view it cannot read.
#[test]
fn an_instance_compiled_against_another_interface_is_refused() {
    let iface = interface_build();
    let mut flipped = template_build();
    flipped.instances.values_mut().next().unwrap().methods.get_mut("rehome").unwrap().update = false;
    let e = check_instance(&flipped, "Dog", "pets", "Pet", &iface).unwrap_err();
    assert!(e.contains("method rehome"), "{e}");

    let mut fewer = template_build();
    fewer.instances.values_mut().next().unwrap().methods.remove("sound");
    assert!(check_instance(&fewer, "Dog", "pets", "Pet", &iface).unwrap_err().contains("method list"));

    // The view's name is the same, its definition is not: the deep comparison catches it.
    let mut deep = template_build();
    let view = deep.types.get_mut("pets:PetView").unwrap();
    view.def = altcanton_model::schema::TyDef::Record(vec![("keeper".into(), Ty::Party)]);
    let e = check_instance(&deep, "Dog", "pets", "Pet", &iface).unwrap_err();
    assert!(e.contains("type pets:PetView"), "{e}");

    assert!(check_instance(&template_build(), "Dog", "pets", "Toy", &iface).is_err());
    assert!(check_instance(&template_build(), "Cat", "pets", "Pet", &iface).is_err());
}

/// An instance of a template the build does not list, and a choice of an interface it does not
/// declare, are refused at decode.
#[test]
fn unlisted_templates_and_interfaces_are_refused() {
    let mut a = Assembly::new();
    a.instance::<Dog, dyn Pet>();
    assert_eq!(decode(&a.encode("dogs", "1.0.0")).unwrap_err(), SchemaError::UnlistedTemplate("Dog".into()));
    let mut a = Assembly::new();
    a.interface_choice::<Feed>();
    assert_eq!(decode(&a.encode("pets", "1.0.0")).unwrap_err(), SchemaError::UnlistedInterface("Pet".into()));
}
