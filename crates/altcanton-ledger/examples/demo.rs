//! Demo: commit a few transactions to a persistent Neo4j so you can browse the
//! event graph in the Neo4j Browser.
//!
//! 1. Start a Neo4j (matching the default credentials below):
//!      docker run --rm -p 7474:7474 -p 7687:7687 -e NEO4J_AUTH=neo4j/password neo4j:5
//! 2. Run this demo:
//!      cargo run -p altcanton-ledger --example demo
//! 3. Open http://localhost:7474 (user `neo4j`, password `password`) and run the
//!    Cypher queries printed at the end.
//!
//! Override the connection with env vars: NEO4J_URI, NEO4J_USER, NEO4J_PASSWORD.
//! The ledger is append-only, so re-running mints fresh contracts each time.

use altcanton_ledger::validate_and_commit;
use altcanton_model::transaction::{Action, ContractRef, Create, Exercise, Fetch, Transaction};
use altcanton_model::{CodeRef, ContractId, LocalId, PartyId};
use altcanton_store::Neo4jStore;
use serde_json::json;
use std::env;

fn party(s: &str) -> PartyId {
    PartyId(s.into())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let uri = env::var("NEO4J_URI").unwrap_or_else(|_| "neo4j://127.0.0.1:7687".into());
    let user = env::var("NEO4J_USER").unwrap_or_else(|_| "neo4j".into());
    let pass = env::var("NEO4J_PASSWORD").unwrap_or_else(|_| "password".into());

    println!("Connecting to {uri} (user {user}) ...");
    let store = Neo4jStore::connect(&uri, &user, &pass).await?;
    store.bootstrap().await?;

    // tx1 — Alice creates an Iou (signatory alice, observer bob).
    let tx1 = Transaction {
        seed: altcanton_model::Seed::ZERO,
        submitters: vec![party("alice")],
        roots: vec![Action::Create(Create {
            local_id: LocalId(0),
            code_ref: CodeRef("demo#Iou".into()),
            signatories: vec![party("alice")],
            observers: vec![party("bob")],
            arguments: json!({ "issuer": "alice", "owner": "bob", "amount": 100 }),
        })],
    };
    let c1 = validate_and_commit(&store, &tx1)
        .await
        .map_err(|e| format!("tx1 (create Iou): {e:?}"))?;
    let iou: ContractId = c1.contract_ids[0].1.clone();
    println!("tx1 @ offset {}: created Iou {}", c1.offset.0, iou.0);

    // tx2 — Alice exercises a non-consuming `AddInterest` on the Iou (choice observer
    // bob); its consequence creates a Receipt. Shows CONSEQUENCE + CHOICE_OBSERVER.
    let tx2 = Transaction {
        seed: altcanton_model::Seed::ZERO,
        submitters: vec![party("alice")],
        roots: vec![Action::Exercise(Exercise {
            target: ContractRef::Existing(iou.clone()),
            choice: "AddInterest".into(),
            actors: vec![party("alice")],
            choice_observers: vec![party("bob")],
            argument: json!({ "rate_bps": 500 }),
            consuming: false,
            consequences: vec![Action::Create(Create {
                local_id: LocalId(1),
                code_ref: CodeRef("demo#Receipt".into()),
                signatories: vec![party("alice")],
                observers: vec![],
                arguments: json!({ "note": "interest added" }),
            })],
        })],
    };
    let c2 = validate_and_commit(&store, &tx2)
        .await
        .map_err(|e| format!("tx2 (AddInterest): {e:?}"))?;
    println!(
        "tx2 @ offset {}: non-consuming exercise, created Receipt {}",
        c2.offset.0, c2.contract_ids[0].1.0
    );

    // tx3 — Alice fetches the Iou. Shows a Fetched node + TARGET + ACTED (divulgence).
    let tx3 = Transaction {
        seed: altcanton_model::Seed::ZERO,
        submitters: vec![party("alice")],
        roots: vec![Action::Fetch(Fetch {
            target: ContractRef::Existing(iou.clone()),
            actors: vec![party("alice")],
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
            target: ContractRef::Existing(iou.clone()),
            choice: "Archive".into(),
            actors: vec![party("alice")],
            choice_observers: vec![],
            argument: json!({}),
            consuming: true,
            consequences: vec![],
        })],
    };
    let c4 = validate_and_commit(&store, &tx4)
        .await
        .map_err(|e| format!("tx4 (archive Iou): {e:?}"))?;
    println!("tx4 @ offset {}: archived Iou {}", c4.offset.0, iou.0);

    println!();
    println!("Done. Open http://localhost:7474 and try:");
    println!("  MATCH p=()-[:ACTION|CONSEQUENCE|TARGET|CONSUMES|REQUESTED|SIGNATORY|OBSERVER|ACTED|CHOICE_OBSERVER]->() RETURN p   // the event graph");
    println!("  MATCH (c:Created) WHERE NOT (c)<-[:CONSUMES]-() RETURN c   // active contracts (the Receipt; the Iou is now archived)");

    Ok(())
}
