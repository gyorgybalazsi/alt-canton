//! #264, stage I-4: the interface views a participant serves (`altcanton_execution::views`).
//!
//! `asset` declares `Asset`; `token` 1.0.0 (`token.wasm`), `token` 1.1.0 (`token_1_1.wasm`, an
//! optional `memo` appended to `Token`) and `iou` each implement it; `market` implements nothing.

use altcanton_execution::interp::ExErr;
use altcanton_execution::testing::{fixture_package, fixture_path};
use altcanton_execution::views::{Implementers, InterfaceViews};
use altcanton_model::fieldmap::FieldMap;
use altcanton_model::{fm, CodeRef, ContractId, PackageId, Value};
use std::collections::BTreeSet;

fn views() -> InterfaceViews {
    InterfaceViews::new(vec![
        ("asset".into(), fixture_path("asset").into()),
        ("token".into(), fixture_path("token").into()),
        ("token".into(), fixture_path("token_1_1").into()),
        ("iou".into(), fixture_path("iou").into()),
        ("market".into(), fixture_path("market").into()),
    ]).unwrap()
}

fn asset() -> CodeRef { CodeRef::new("asset", "Asset") }
fn token() -> CodeRef { CodeRef::new("token", "Token") }
fn party(s: &str) -> Value { Value::Party(s.into()) }
fn v1_0() -> PackageId { fixture_package("token") }
fn v1_1() -> PackageId { fixture_package("token_1_1") }

/// A token in 1.0.0's shape: no `memo` field at all.
fn token_1_0() -> FieldMap { fm!{"issuer" => party("acme"), "owner" => party("alice"), "amount" => 7i64} }

fn the_view() -> Value { Value::Record(fm!{"owner" => party("alice"), "amount" => 7i64}.0) }

fn none(_: &PackageId) -> bool { false }
fn all(_: &PackageId) -> bool { true }

/// The filter's matches: every loaded template build that declares an instance, both builds of
/// `token` among them, and nothing that does not.
#[test]
fn an_interface_filter_matches_every_loaded_build_that_implements_it() {
    let found = views().implementers(&asset()).unwrap();
    let want: BTreeSet<(PackageId, CodeRef)> = [(v1_0(), token()), (v1_1(), token()),
        (fixture_package("iou"), CodeRef::new("iou", "Iou"))].into();
    assert_eq!(found, want);
}

/// Canton refuses a filter naming an interface no known package defines; so does this, both for
/// a name the interface module does not declare and for a module nothing loaded.
#[test]
fn an_interface_no_loaded_build_declares_is_refused() {
    let unknown = |i: CodeRef| match views().implementers(&i) {
        Err(Implementers::Unknown(m)) => m,
        other => panic!("{i:?}: expected Unknown, got {other:?}"),
    };
    let m = unknown(CodeRef::new("asset", "Nothing"));
    assert!(m.contains("declares interface Nothing"), "{m}");
    let m = unknown(CodeRef::new("nowhere", "Asset"));
    assert!(m.contains("module nowhere"), "{m}");
}

/// With nothing vetted, the creation build computes the view.
#[tokio::test]
async fn the_creation_build_computes_the_view_when_no_newer_build_is_vetted() {
    let v = views();
    let served = v.view(&ContractId("t0".into()), v1_0(), &token(), &token_1_0(), &asset(), &none).await;
    assert_eq!(served.package, Some(v1_0()));
    assert_eq!(served.view.unwrap(), the_view());
}

/// The design's Q8, after Canton: a newer vetted build that still implements the interface
/// computes the view, from the stored argument translated to its shape. 1.1.0's `Token` has a
/// `memo` that 1.0.0's argument lacks, so the view runs only if the translation did.
#[tokio::test]
async fn a_newer_vetted_build_computes_the_view_from_the_translated_argument() {
    let v = views();
    let served = v.view(&ContractId("t1".into()), v1_0(), &token(), &token_1_0(), &asset(), &all).await;
    assert_eq!(served.package, Some(v1_1()));
    assert_eq!(served.view.unwrap(), the_view());
}

/// An older build never computes the view, vetted or not: "newest" is above the creation build.
#[tokio::test]
async fn an_older_vetted_build_does_not_compute_the_view() {
    let v = views();
    let args = fm!{"issuer" => party("acme"), "owner" => party("alice"), "amount" => 7i64,
        "memo" => Value::Optional(Some(Box::new(Value::Text("paid".into()))))};
    let served = v.view(&ContractId("t2".into()), v1_1(), &token(), &args, &asset(), &all).await;
    assert_eq!(served.package, Some(v1_1()));
    assert_eq!(served.view.unwrap(), the_view());
}

/// A view that fails is the view's own answer: here an argument the guest refuses.
#[tokio::test]
async fn a_failing_view_reports_its_failure_and_the_build() {
    let v = views();
    let served = v.view(&ContractId("t3".into()), v1_0(), &token(), &fm!{"owner" => party("alice")}, &asset(), &none).await;
    assert_eq!(served.package, Some(v1_0()));
    assert!(matches!(served.view, Err(ExErr::Reject(_))), "{:?}", served.view);
}

/// A contract whose creation build this participant has not loaded has no build to compute it.
#[tokio::test]
async fn a_view_of_a_contract_whose_build_is_not_loaded_names_none() {
    let v = views();
    let served = v.view(&ContractId("t4".into()), PackageId([9; 32]), &token(), &token_1_0(), &asset(), &all).await;
    assert_eq!(served.package, None);
    assert!(matches!(served.view, Err(ExErr::MissingModule(_))), "{:?}", served.view);
}

/// A package uploaded at runtime (#315 R10) replaces the participant's registry whole; the views
/// read the registry in place at each call, so the next filter matches the new build.
#[test]
fn a_package_uploaded_at_runtime_reaches_the_filter() {
    use altcanton_execution::host::Packages;
    let packages = Packages::load(vec![
        ("asset".into(), fixture_path("asset").into()),
        ("token".into(), fixture_path("token").into()),
    ]).unwrap();
    let views = InterfaceViews::over(packages.clone());
    let before = views.implementers(&asset()).unwrap();
    assert_eq!(before, BTreeSet::from([(v1_0(), token())]));

    let bytes = std::fs::read(fixture_path("iou")).unwrap();
    let (next, iou, _) = packages.current().with_component(None, bytes).unwrap();
    packages.replace(next);
    let after = views.implementers(&asset()).unwrap();
    assert_eq!(after, BTreeSet::from([(v1_0(), token()), (iou, CodeRef::new("iou", "Iou"))]));
}
