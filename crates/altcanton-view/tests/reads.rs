//! #260's reads over a store written by hand, for shapes no fixture guest produces.
//! Needs the `surreal` program.

use altcanton_model::transaction::{Action, Create, Exercise};
use altcanton_model::{fm, CodeRef, ContractId, NonEmpty, PartyId};
use altcanton_store::testing::TestServer;
use altcanton_validation::Hash;
use altcanton_view::reads::{self, Event, EventFormat, Shape, TransactionFormat, Update, UpdateFormat};
use altcanton_view::{apply_views_with, ApplyMeta, ApplyOutcome, ParticipantStore};

fn p(s: &str) -> PartyId { PartyId(s.into()) }

fn create(cid: &str) -> Action {
    Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0,
        package: altcanton_model::PackageId([7; 32]), contract_id: ContractId(cid.into()),
        code_ref: CodeRef::new("m", "T"), signatories: NonEmpty::one(p("alice")), observers: vec![],
        arguments: fm! {"v" => 1i64} })
}

fn archive(cid: &str) -> Action {
    Action::Exercise(Exercise { target: ContractId(cid.into()), choice: "Archive".into(),
        actors: NonEmpty::one(p("alice")), choice_observers: vec![], argument: fm! {}, consuming: true,
        consequences: vec![], interface: None })
}

fn format(shape: Shape) -> UpdateFormat {
    UpdateFormat { transactions: Some(TransactionFormat { event_format: EventFormat::wildcard_for([p("alice")]),
        shape }), reassignments: None }
}

/// Canton drops a transient contract, created and archived in one transaction, from
/// `ACS_DELTA`: it never reaches the ACS, so neither its create nor its archive is a
/// change to it. `LEDGER_EFFECTS` keeps both. A contract kept beside it shows the
/// transaction itself survives the filter.
#[tokio::test]
async fn a_transient_contract_is_left_out_of_acs_delta_and_kept_in_ledger_effects() {
    let server = TestServer::start().await;
    let store = ParticipantStore::connect("alice-node", &server.database("store").await).await.unwrap();
    store.bootstrap().await.unwrap();
    let tops = vec![create("t1"), archive("t1"), create("k1")];
    let mut meta = ApplyMeta { ledger_time: Some(0), hosted: Some([p("alice")].into()), ..Default::default() };
    meta.push_top(&tops[0], vec![None], vec![]);
    meta.push_top(&tops[1], vec![Some(altcanton_model::Value::Unit)], vec![]);
    meta.push_top(&tops[2], vec![None], vec![]);
    let (outcome, offset) = apply_views_with(&store, &altcanton_model::DomainId::default_domain(), 0, Hash([3; 32]),
        altcanton_view::Evidence::request(altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([7; 32]), [7; 64])),
        &[p("alice")], tops, 0, None, Some(5), meta).await.unwrap();
    assert!(matches!(outcome, ApplyOutcome::Applied), "{outcome:?}");
    assert_eq!(offset, Some(1));

    let events = |u: &[Update]| -> Vec<String> {
        let [Update::Transaction(t)] = u else { panic!("one transaction: {u:?}") };
        t.events.iter().map(|e| match e {
            Event::Created(c) => format!("created {}", c.contract_id.0),
            Event::Archived(a) => format!("archived {}", a.contract_id.0),
            Event::Exercised(x) => format!("exercised {}", x.contract_id.0),
        }).collect()
    };
    let (delta, _) = reads::updates(&store, 0, 1, 100, &format(Shape::AcsDelta)).await.unwrap();
    assert_eq!(events(&delta), ["created k1"]);
    let (effects, _) = reads::updates(&store, 0, 1, 100, &format(Shape::LedgerEffects)).await.unwrap();
    assert_eq!(events(&effects), ["created t1", "exercised t1", "created k1"]);
    let (acs, _) = reads::active_contracts(&store, 1, &EventFormat::wildcard_for([p("alice")]), None, 100).await.unwrap();
    assert_eq!(acs.iter().map(|c| c.created_event.contract_id.0.as_str()).collect::<Vec<_>>(), ["k1"]);
}
