//! The upgrade check (the smart contract upgrading design, U3): one test per rule, each
//! breaking that rule alone on a copy of one base schema.

use std::collections::BTreeMap;

use altcanton_model::schema::{check_lineage, check_upgrade, ChoiceSig, NamedType, Schema, Ty, TyDef,
    UpgradeRule, Version};

fn v(s: &str) -> Version { Version::parse(s).unwrap() }
fn named(k: &str) -> Ty { Ty::Named(k.into()) }
fn opt(t: Ty) -> Ty { Ty::Optional(Box::new(t)) }
fn fields(fs: &[(&str, Ty)]) -> Vec<(String, Ty)> { fs.iter().map(|(n, t)| (n.to_string(), t.clone())).collect() }

/// `m` 1.0.0: template `T` (owner, amount, colour, shape, other) with choice `Go`, which takes `n`
/// and returns `Int64`, consuming. `Colour` is an enum, `Shape` a variant, and `lib:Coin` comes
/// from another module, at 2.0.0.
fn base() -> Schema {
    let mut types = BTreeMap::new();
    let mut ty = |k: &str, module: &str, version: &str, def| {
        types.insert(k.to_string(), NamedType { module: module.into(), version: v(version), def });
    };
    ty("m:T", "m", "1.0.0", TyDef::Record(fields(&[("owner", Ty::Party), ("amount", Ty::Int64),
        ("colour", named("m:Colour")), ("shape", named("m:Shape")), ("coin", named("lib:Coin"))])));
    ty("m:Colour", "m", "1.0.0", TyDef::Enum(vec!["Red".into(), "Green".into()]));
    ty("m:Shape", "m", "1.0.0", TyDef::Variant(fields(&[("Dot", Ty::Unit), ("Circle", Ty::Int64)])));
    ty("m:Go", "m", "1.0.0", TyDef::Record(fields(&[("n", Ty::Int64)])));
    ty("lib:Coin", "lib", "2.0.0", TyDef::Record(fields(&[("value", Ty::Numeric(2))])));
    Schema {
        module: "m".into(),
        version: v("1.0.0"),
        types,
        templates: BTreeMap::from([("T".to_string(), named("m:T"))]),
        choices: BTreeMap::from([(("T".to_string(), "Go".to_string()),
            ChoiceSig { arg: named("m:Go"), result: Ty::Int64, consuming: true })]),
        interfaces: BTreeMap::new(),
        instances: BTreeMap::new(),
    }
}

/// `base` as 1.1.0, with `edit` applied: the module's own types follow the version.
fn later(edit: impl FnOnce(&mut Schema)) -> Schema {
    let mut s = base();
    s.version = v("1.1.0");
    for t in s.types.values_mut().filter(|t| t.module == "m") {
        t.version = v("1.1.0");
    }
    edit(&mut s);
    s
}

fn def<'a>(s: &'a mut Schema, key: &str) -> &'a mut TyDef { &mut s.types.get_mut(key).unwrap().def }

fn record<'a>(s: &'a mut Schema, key: &str) -> &'a mut Vec<(String, Ty)> {
    match def(s, key) { TyDef::Record(fs) => fs, _ => unreachable!() }
}

fn rule(s: &Schema) -> UpgradeRule { check_upgrade(&base(), s).unwrap_err().rule }

#[test]
fn an_unchanged_schema_at_a_higher_version_upgrades() {
    check_upgrade(&base(), &later(|_| {})).unwrap();
}

#[test]
fn appending_an_optional_field_a_constructor_a_template_and_a_choice_upgrades() {
    let s = later(|s| {
        record(s, "m:T").push(("note".into(), opt(Ty::Text)));
        if let TyDef::Variant(cs) = def(s, "m:Shape") { cs.push(("Square".into(), Ty::Int64)); }
        if let TyDef::Enum(cs) = def(s, "m:Colour") { cs.push("Blue".into()); }
        s.choices.insert(("T".into(), "Stop".into()), ChoiceSig { arg: named("m:Go"), result: Ty::Unit, consuming: false });
        s.types.get_mut("lib:Coin").unwrap().version = v("2.1.0");
    });
    check_upgrade(&base(), &s).unwrap();
}

#[test]
fn another_module_is_refused() {
    assert_eq!(rule(&later(|s| s.module = "n".into())), UpgradeRule::ModuleChanged);
}

#[test]
fn a_version_not_above_the_earlier_is_refused() {
    assert_eq!(rule(&base()), UpgradeRule::UpgradeVersion);
}

#[test]
fn a_removed_template_is_refused() {
    let s = later(|s| { s.templates.clear(); s.choices.clear(); });
    assert_eq!(rule(&s), UpgradeRule::MissingTemplate);
}

#[test]
fn a_removed_choice_is_refused() {
    assert_eq!(rule(&later(|s| s.choices.clear())), UpgradeRule::MissingChoice);
}

#[test]
fn a_changed_return_type_is_refused() {
    let s = later(|s| s.choices.values_mut().for_each(|c| c.result = Ty::Text));
    assert_eq!(rule(&s), UpgradeRule::ChoiceChangedReturnType);
}

#[test]
fn a_changed_consuming_flag_is_refused() {
    let s = later(|s| s.choices.values_mut().for_each(|c| c.consuming = false));
    assert_eq!(rule(&s), UpgradeRule::ChoiceChangedConsuming);
}

#[test]
fn a_template_argument_of_another_type_is_refused() {
    let s = later(|s| {
        let t = s.types.remove("m:T").unwrap();
        s.types.insert("m:U".into(), t);
        s.templates.insert("T".into(), named("m:U"));
    });
    assert_eq!(rule(&s), UpgradeRule::TemplateChangedArgType);
}

#[test]
fn a_choice_argument_of_another_type_is_refused() {
    let s = later(|s| {
        let t = s.types.remove("m:Go").unwrap();
        s.types.insert("m:Go2".into(), t);
        s.choices.values_mut().for_each(|c| c.arg = named("m:Go2"));
    });
    assert_eq!(rule(&s), UpgradeRule::ChoiceChangedArgType);
}

#[test]
fn a_removed_field_is_refused() {
    assert_eq!(rule(&later(|s| { record(s, "m:T").pop(); })), UpgradeRule::RecordFieldsMissing);
}

#[test]
fn a_field_of_another_type_is_refused() {
    assert_eq!(rule(&later(|s| record(s, "m:T")[1].1 = Ty::Text)), UpgradeRule::RecordFieldsExistingChanged);
}

#[test]
fn a_field_whose_numeric_scale_changed_is_refused() {
    let s = later(|s| record(s, "lib:Coin")[0].1 = Ty::Numeric(3));
    assert_eq!(rule(&s), UpgradeRule::RecordFieldsExistingChanged);
}

#[test]
fn a_new_field_that_is_not_optional_is_refused() {
    let s = later(|s| record(s, "m:T").push(("note".into(), Ty::Text)));
    assert_eq!(rule(&s), UpgradeRule::RecordFieldsNewNonOptional);
}

#[test]
fn reordered_fields_are_refused() {
    assert_eq!(rule(&later(|s| record(s, "m:T").swap(0, 1))), UpgradeRule::RecordFieldsOrderChanged);
}

#[test]
fn a_removed_variant_constructor_is_refused() {
    let s = later(|s| if let TyDef::Variant(cs) = def(s, "m:Shape") { cs.pop(); });
    assert_eq!(rule(&s), UpgradeRule::VariantRemovedVariant);
}

#[test]
fn a_variant_constructor_of_another_payload_is_refused() {
    let s = later(|s| if let TyDef::Variant(cs) = def(s, "m:Shape") { cs[1].1 = Ty::Text; });
    assert_eq!(rule(&s), UpgradeRule::VariantChangedVariantType);
}

#[test]
fn reordered_variant_constructors_are_refused() {
    let s = later(|s| if let TyDef::Variant(cs) = def(s, "m:Shape") { cs.swap(0, 1); });
    assert_eq!(rule(&s), UpgradeRule::VariantVariantsOrderChanged);
}

#[test]
fn a_removed_enum_constructor_is_refused() {
    let s = later(|s| if let TyDef::Enum(cs) = def(s, "m:Colour") { cs.pop(); });
    assert_eq!(rule(&s), UpgradeRule::EnumRemovedVariant);
}

#[test]
fn reordered_enum_constructors_are_refused() {
    let s = later(|s| if let TyDef::Enum(cs) = def(s, "m:Colour") { cs.swap(0, 1); });
    assert_eq!(rule(&s), UpgradeRule::EnumVariantsOrderChanged);
}

#[test]
fn an_enum_that_became_a_variant_is_refused() {
    let s = later(|s| *def(s, "m:Colour") = TyDef::Variant(fields(&[("Red", Ty::Unit), ("Green", Ty::Unit)])));
    assert_eq!(rule(&s), UpgradeRule::MismatchDataConsVariety);
}

#[test]
fn a_dependency_at_a_lower_version_is_refused() {
    let s = later(|s| s.types.get_mut("lib:Coin").unwrap().version = v("1.9.0"));
    assert_eq!(rule(&s), UpgradeRule::DependencyDowngraded);
}

/// A rule reaches a type nested inside another: a choice's argument record, through a list.
#[test]
fn a_rule_reaches_a_type_nested_in_a_list() {
    let s = later(|s| {
        record(s, "m:Go")[0].1 = Ty::List(Box::new(named("m:Colour")));
    });
    assert_eq!(rule(&s), UpgradeRule::RecordFieldsExistingChanged);
    let mut deep = base();
    record(&mut deep, "m:Go")[0].1 = Ty::List(Box::new(named("m:Colour")));
    let mut next = later(|s| record(s, "m:Go")[0].1 = Ty::List(Box::new(named("m:Colour"))));
    if let TyDef::Enum(cs) = def(&mut next, "m:Colour") { cs.swap(0, 1); }
    assert_eq!(check_upgrade(&deep, &next).unwrap_err().rule, UpgradeRule::EnumVariantsOrderChanged);
}

/// A lineage is checked pair by pair, in version order, however the builds are given.
#[test]
fn a_lineage_is_checked_in_version_order() {
    let a = base();
    let b = later(|s| record(s, "m:T").push(("note".into(), opt(Ty::Text))));
    let mut c = later(|s| record(s, "m:T").push(("note".into(), opt(Ty::Text))));
    c.version = v("1.2.0");
    c.types.values_mut().filter(|t| t.module == "m").for_each(|t| t.version = v("1.2.0"));
    check_lineage([&c, &a, &b]).unwrap();
    // 1.2.0 drops the field 1.1.0 added: fine against 1.0.0, refused against its neighbour.
    record(&mut c, "m:T").pop();
    check_upgrade(&a, &c).unwrap();
    let e = check_lineage([&c, &a, &b]).unwrap_err();
    assert_eq!((e.rule, e.earlier, e.later), (UpgradeRule::RecordFieldsMissing, v("1.1.0"), v("1.2.0")));
}

/// Two builds of one version pass when they describe the same types, as `counter` and
/// `counter_unchecked` do, and are refused otherwise.
#[test]
fn two_builds_of_one_version_must_agree() {
    check_lineage([&base(), &base()]).unwrap();
    let mut other = base();
    record(&mut other, "m:T").push(("note".into(), opt(Ty::Text)));
    assert_eq!(check_lineage([&base(), &other]).unwrap_err().rule, UpgradeRule::UpgradeVersion);
}

/// A recursive type ends its own comparison.
#[test]
fn a_recursive_type_is_compared_once() {
    let tree = |s: &mut Schema| {
        s.types.insert("m:Tree".into(), NamedType { module: "m".into(), version: s.version.clone(),
            def: TyDef::Record(fields(&[("kids", Ty::List(Box::new(named("m:Tree"))))])) });
        record(s, "m:Go").push(("tree".into(), named("m:Tree")));
    };
    let mut a = base();
    tree(&mut a);
    check_upgrade(&a, &later(tree)).unwrap();
}

#[test]
fn a_version_below_the_earlier_is_refused() {
    let mut s = later(|_| {});
    s.version = v("0.9.0");
    s.types.values_mut().filter(|t| t.module == "m").for_each(|t| t.version = v("0.9.0"));
    assert_eq!(rule(&s), UpgradeRule::UpgradeVersion);
}

/// A new field anywhere but the end moves the fields after it.
#[test]
fn a_new_field_in_the_middle_is_refused() {
    let s = later(|s| record(s, "m:T").insert(1, ("note".into(), opt(Ty::Text))));
    assert_eq!(rule(&s), UpgradeRule::RecordFieldsOrderChanged);
}

/// A dependency's type is compared by its definition, not only by its version.
#[test]
fn a_dependency_type_that_changed_at_a_higher_version_is_refused() {
    let s = later(|s| {
        s.types.get_mut("lib:Coin").unwrap().version = v("2.1.0");
        record(s, "lib:Coin").clear();
    });
    assert_eq!(rule(&s), UpgradeRule::RecordFieldsMissing);
}

/// A type a schema names and does not define, which only a hand-built schema can hold.
#[test]
fn a_type_the_later_schema_does_not_define_is_refused() {
    assert_eq!(rule(&later(|s| { s.types.remove("lib:Coin"); })), UpgradeRule::MissingDataCon);
}

#[test]
fn a_lineage_of_two_modules_is_refused() {
    let other = later(|s| s.module = "n".into());
    assert_eq!(check_lineage([&base(), &other]).unwrap_err().rule, UpgradeRule::ModuleChanged);
}

/// A chain of 10,000 types, each holding the next, is compared without running out of stack.
#[test]
fn a_long_chain_of_types_is_compared_without_recursion() {
    let chain = |s: &mut Schema| {
        for i in 0..10_000 {
            let next = if i + 1 < 10_000 { named(&format!("m:C{}", i + 1)) } else { Ty::Unit };
            s.types.insert(format!("m:C{i}"), NamedType { module: "m".into(), version: s.version.clone(),
                def: TyDef::Record(fields(&[("next", next)])) });
        }
        record(s, "m:Go").push(("chain".into(), named("m:C0")));
    };
    let mut a = base();
    chain(&mut a);
    let b = later(chain);
    std::thread::Builder::new().stack_size(256 * 1024).spawn(move || check_upgrade(&a, &b)).unwrap().join().unwrap().unwrap();
}
