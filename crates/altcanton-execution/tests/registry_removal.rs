//! Issue #443: a registry without one package (`ComponentRegistry::without_package`).

use altcanton_execution::host::ComponentRegistry;
use altcanton_execution::testing::{fixture_package, fixture_path};

fn registry(modules: &[(&str, &str)]) -> ComponentRegistry {
    ComponentRegistry::new(modules.iter().map(|(m, f)| (m.to_string(), fixture_path(f).into())).collect()).unwrap()
}

/// The package goes, with its module; every other package and module stays; and the registry it
/// was taken from is unchanged, so a request that started on it finishes on it.
#[test]
fn removing_a_package_forgets_it_and_its_module_only() {
    let before = registry(&[("counter", "counter"), ("token", "token")]);
    let (counter, token) = (fixture_package("counter"), fixture_package("token"));
    let after = before.without_package(&counter).unwrap().expect("counter is loaded");
    assert!(after.component(&counter).is_none() && after.module_of(&counter).is_none());
    assert!(after.package_of("counter").is_none() && after.packages_of("counter").is_empty());
    assert!(after.component(&token).is_some() && after.package_of("token") == Some(token));
    assert!(before.component(&counter).is_some() && before.package_of("counter") == Some(counter), "unchanged");
}

/// One build of a module goes and the other stays: the module's remaining build is its one
/// configured build again.
#[test]
fn removing_one_build_of_a_module_keeps_the_other() {
    let before = registry(&[("token", "token"), ("token", "token_1_1")]);
    let (v1, v11) = (fixture_package("token"), fixture_package("token_1_1"));
    assert_eq!(before.packages_of("token").len(), 2);
    let after = before.without_package(&v1).unwrap().unwrap();
    assert_eq!(after.packages_of("token"), &[v11]);
    assert_eq!(after.package_of("token"), Some(v11));
}

/// A package that is not loaded is `None`, not an error: the caller says what that means.
#[test]
fn removing_a_package_that_is_not_loaded_answers_none() {
    let before = registry(&[("counter", "counter")]);
    assert!(before.without_package(&fixture_package("token")).unwrap().is_none());
}
