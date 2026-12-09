//! Demo: commit a few transactions to a SurrealDB server so you can browse the
//! event graph in SurrealDB Explorer.
//!
//! 1. Start the server and its databases: `just surreal`
//! 2. Run this demo:
//!    cargo run -p altcanton-ledger --example demo
//! 3. Open SurrealDB Explorer with `just explorer ledger`, which connects to
//!    ws://localhost:8000 (namespace `altcanton`, database `ledger`, user `ledger`,
//!    password `password`), and run the SurrealQL queries printed at the end.
//!
//! Override the connection with env vars: SURREAL_URL, SURREAL_NAMESPACE,
//! SURREAL_DATABASE, SURREAL_USERNAME, SURREAL_PASSWORD.
//! The ledger is append-only, so re-running mints fresh contracts each time.

use altcanton_ledger::validate_and_commit;
use altcanton_model::transaction::{Action, Create, Exercise, Fetch, Transaction};
use altcanton_model::{CodeRef, ContractId, NonEmpty, PartyId};
use altcanton_store::SurrealStore;
use altcanton_model::fm;
use std::env;

fn party(s: &str) -> PartyId {
    PartyId(s.into())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cfg = altcanton_store::StoreConfig {
        url: env::var("SURREAL_URL").unwrap_or_else(|_| "ws://127.0.0.1:8000".into()),
        namespace: env::var("SURREAL_NAMESPACE").unwrap_or_else(|_| "altcanton".into()),
        database: env::var("SURREAL_DATABASE").unwrap_or_else(|_| "ledger".into()),
        username: env::var("SURREAL_USERNAME").unwrap_or_else(|_| "ledger".into()),
        password: env::var("SURREAL_PASSWORD").unwrap_or_else(|_| "password".into()),
    };

    println!("Connecting to {} ({}/{}, user {}) ...", cfg.url, cfg.namespace, cfg.database, cfg.username);
    let store = SurrealStore::connect(&cfg).await?;
    store.bootstrap().await?;

    // tx1 — Alice creates an Iou (signatory alice, observer bob).
    let tx1 = Transaction {
        seed: altcanton_model::Seed::ZERO,
        submitters: vec![party("alice")],
        roots: vec![Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
            contract_id: ContractId("c0".into()),
            code_ref: CodeRef::new("demo", "Iou"),
            signatories: NonEmpty::one(party("alice")),
            observers: vec![party("bob")],
            arguments: fm!{"issuer" => "alice", "owner" => "bob", "amount" => 100i64},
        })],
    };
    let c1 = validate_and_commit(&store, &tx1)
        .await
        .map_err(|e| format!("tx1 (create Iou): {e:?}"))?;
    let iou: ContractId = c1.contract_ids[0].clone();
    println!("tx1 @ offset {}: created Iou {}", c1.offset.0, iou.0);

    // tx2 — Alice exercises a non-consuming `AddInterest` on the Iou (choice observer
    // bob); its consequence creates a Receipt. Shows CONSEQUENCE + CHOICE_OBSERVER.
    let tx2 = Transaction {
        seed: altcanton_model::Seed::ZERO,
        submitters: vec![party("alice")],
        roots: vec![Action::Exercise(Exercise {
            target: iou.clone(),
            choice: "AddInterest".into(),
            actors: NonEmpty::one(party("alice")),
            choice_observers: vec![party("bob")],
            argument: fm!{"rate_bps" => 500i64},
            consuming: false,
            consequences: vec![Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
                contract_id: ContractId("c1".into()),
                code_ref: CodeRef::new("demo", "Receipt"),
                signatories: NonEmpty::one(party("alice")),
                observers: vec![],
                arguments: fm!{"note" => "interest added"},
            })],
            interface: None,
        })],
    };
    let c2 = validate_and_commit(&store, &tx2)
        .await
        .map_err(|e| format!("tx2 (AddInterest): {e:?}"))?;
    println!(
        "tx2 @ offset {}: non-consuming exercise, created Receipt {}",
        c2.offset.0, c2.contract_ids[0].0
    );

    // tx3 — Alice fetches the Iou. Shows a Fetched node + TARGET + ACTED (divulgence).
    let tx3 = Transaction {
        seed: altcanton_model::Seed::ZERO,
        submitters: vec![party("alice")],
        roots: vec![Action::Fetch(Fetch {
            target: iou.clone(),
            actors: NonEmpty::one(party("alice")),
            interface: None,
        })],
    };
    let c3 = validate_and_commit(&store, &tx3)
        .await
        .map_err(|e| format!("tx3 (fetch Iou): {e:?}"))?;
    println!("tx3 @ offset {}: fetched Iou", c3.offset.0);

    // tx4 — Alice archives the Iou (consuming exercise). Shows CONSUMES.
    let tx4 = Transaction {
        seed: altcanton_model::Seed::ZERO,
        submitters: vec![party("alice")],
        roots: vec![Action::Exercise(Exercise {
            target: iou.clone(),
            choice: "Archive".into(),
            actors: NonEmpty::one(party("alice")),
            choice_observers: vec![],
            argument: fm!{},
            consuming: true,
            consequences: vec![],
            interface: None,
        })],
    };
    let c4 = validate_and_commit(&store, &tx4)
        .await
        .map_err(|e| format!("tx4 (archive Iou): {e:?}"))?;
    println!("tx4 @ offset {}: archived Iou {}", c4.offset.0, iou.0);

    println!();
    println!("Done. In SurrealDB Explorer (`just explorer ledger`), try:");
    println!("  SELECT id, ->action->? AS actions FROM transaction   -- each transaction's root actions");
    println!("  SELECT * FROM created WHERE array::len(<-consumes) = 0   -- active contracts (the Receipt; the Iou is now archived)");

    Ok(())
}
