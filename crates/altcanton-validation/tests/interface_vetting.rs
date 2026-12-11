//! #264, stage I-3, design I8: the interface build an exercise or a fetch through an interface
//! records is a package the view runs, so every host of every informee must have vetted it, as
//! Canton's `packageIds` returns `interfaceId.packageId` beside the template's.

use altcanton_model::schema::Version;
use altcanton_model::topology::Topology;
use altcanton_model::transaction::{Action, Exercise, Fetch, InterfaceRef, Transaction};
use altcanton_model::{fm, CodeRef, ContractId, NonEmpty, PackageId, PartyId, Seed, SourceId};
use altcanton_validation::decompose::decompose;
use altcanton_validation::view::{ContractIndex, InputContract};
use altcanton_validation::{check_view_vetting, ReasonCode};

const IOU: PackageId = PackageId([1; 32]);
const ASSET: PackageId = PackageId([2; 32]);

fn p(n: &str) -> PartyId { PartyId(n.into()) }

/// `1#0`, an IOU alice signs and bob observes.
fn index() -> ContractIndex {
    let mut ix = ContractIndex::new();
    ix.insert(InputContract {
        contract_id: ContractId("1#0".into()), salt: altcanton_model::Salt([0; 32]), created_at: 0, package: IOU,
        code_ref: CodeRef::new("iou", "Iou"), signatories: vec![p("alice")], observers: vec![p("bob")],
        arguments: fm!{},
    });
    ix
}

fn through_asset() -> Option<InterfaceRef> {
    Some(InterfaceRef { code_ref: CodeRef::new("asset", "Asset"), package: ASSET })
}

/// Consuming, so bob, an observer, is an informee.
fn exercise() -> Action {
    Action::Exercise(Exercise {
        target: ContractId("1#0".into()), choice: "Give".into(), actors: NonEmpty::new(vec![p("alice")]).unwrap(),
        choice_observers: vec![], argument: fm!{}, consuming: true, consequences: vec![], interface: through_asset(),
    })
}

fn fetch() -> Action {
    Action::Fetch(Fetch { target: ContractId("1#0".into()), actors: NonEmpty::new(vec![p("alice")]).unwrap(),
        interface: through_asset() })
}

/// Alice on p1 and bob on p2, both vetting the IOU's build, and `asset`'s where named.
fn topology(asset_on: &[&str]) -> Topology {
    let v = Version::parse("1.0.0").unwrap();
    let mut t = Topology::from_pairs([(p("alice"), "p1".to_string()), (p("bob"), "p2".to_string())]);
    for host in ["p1", "p2"] {
        t = t.with_vetting(host, "iou", IOU, v.clone(), SourceId([7; 32]));
    }
    for host in asset_on {
        t = t.with_vetting(host, "asset", ASSET, v.clone(), SourceId([8; 32]));
    }
    t
}

fn verdict(root: Action, t: &Topology) -> Result<(), altcanton_validation::ViewRejection> {
    let tx = Transaction { seed: Seed::ZERO, submitters: vec![p("alice")], roots: vec![root] };
    let views = decompose(&tx, &index()).unwrap();
    assert_eq!(views.len(), 1, "one view, alice's and bob's");
    let sub = views[0].subtree().unwrap();
    check_view_vetting(&views[0], &sub, t, 0)
}

#[test]
fn an_exercise_through_an_interface_needs_its_interface_build_vetted() {
    verdict(exercise(), &topology(&["p1", "p2"])).expect("every informee's host vets both builds");
    let r = verdict(exercise(), &topology(&["p1"])).unwrap_err();
    assert_eq!(r.code, ReasonCode::UnvettedPackage);
    assert!(r.detail.contains("participant p2") && r.detail.contains(&ASSET.to_hex()) && r.detail.contains("module asset"),
        "{}", r.detail);
}

/// A fetch through an interface runs no interface code, and records the build all the same, as
/// Canton's does, so the check covers it too.
#[test]
fn a_fetch_through_an_interface_needs_its_interface_build_vetted() {
    verdict(fetch(), &topology(&["p1", "p2"])).expect("every informee's host vets both builds");
    let r = verdict(fetch(), &topology(&[])).unwrap_err();
    assert_eq!(r.code, ReasonCode::UnvettedPackage);
    assert!(r.detail.contains(&ASSET.to_hex()), "{}", r.detail);
}
