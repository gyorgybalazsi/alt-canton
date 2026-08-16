//! Layer 3 (3b) demo: two participants build different views of one ordered
//! stream, each in its own Neo4j database.
//!
//! 1. Start the two databases: `just neo4j-layer3`
//! 2. Run this demo: `cargo run -p altcanton-participant --example demo_layer3`
//!    (or `just demo-layer3-up` for both steps at once)
//! 3. Browse alice's store at http://localhost:7474 and bob's at
//!    http://localhost:7475 (user `neo4j`, password `password`). In bob's browser
//!    set the connect URL to `neo4j://localhost:7688`, because the browser
//!    defaults to port 7687, which is alice's database.
//!
//! Override the connections with env vars: ALICE_STORE_URI, BOB_STORE_URI,
//! STORE_USER, STORE_PASSWORD.
//!
//! The sequencer and both participant loops run as tasks in this one process,
//! but they talk over real gRPC on localhost and run the real apply loop, so
//! only the process boundary is simulated.
//!
//! The five transactions below make the whole of 3b visible in the browser:
//! the two stores diverge, bob ends up holding an event node that points at no
//! contract, and alice rejects a double spend with no coordinator involved.

use altcanton_model::transaction::{Action, Create, Exercise, Transaction};
use altcanton_model::{CodeRef, ContractId, PartyId, Seed};
use altcanton_participant::client;
use altcanton_participant::run::subscribe_and_apply;
use altcanton_proto::{codec, SequencerServer, SubmitRequest};
use altcanton_sync::{SequencerHandle, SequencerService};
use altcanton_view::ParticipantStore;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tonic::transport::Server;

type BoxError = Box<dyn std::error::Error + Send + Sync>;

const LAST_SEQ: i64 = 4;

fn party(s: &str) -> PartyId {
    PartyId(s.into())
}

/// The scenario, in submission order. Each entry is (what it shows, the transaction).
fn scenario() -> Vec<(&'static str, Transaction)> {
    vec![
        (
            "create c0 — alice signs, bob observes, so both store it",
            Transaction {
                seed: Seed::ZERO,
                submitters: vec![party("alice")],
                roots: vec![Action::Create(Create {
                    contract_id: ContractId("c0".into()),
                    code_ref: CodeRef("demo#Shared".into()),
                    signatories: vec![party("alice")],
                    observers: vec![party("bob")],
                    arguments: serde_json::json!({"amount": 100, "memo": "shared"}),
                })],
            },
        ),
        (
            "create c1 — alice alone, so bob never sees it",
            Transaction {
                seed: Seed::ZERO,
                submitters: vec![party("alice")],
                roots: vec![Action::Create(Create {
                    contract_id: ContractId("c1".into()),
                    code_ref: CodeRef("demo#Private".into()),
                    signatories: vec![party("alice")],
                    observers: vec![],
                    arguments: serde_json::json!({"amount": 7}),
                })],
            },
        ),
        (
            "exercise Reveal on c1 — bob is a choice observer but holds no c1, \
             so his copy of the event points at nothing",
            Transaction {
                seed: Seed::ZERO,
                submitters: vec![party("alice")],
                roots: vec![Action::Exercise(Exercise {
                    target: ContractId("c1".into()),
                    choice: "Reveal".into(),
                    actors: vec![party("alice")],
                    choice_observers: vec![party("bob")],
                    argument: serde_json::json!({"note": "look at this"}),
                    consuming: false,
                    consequences: vec![],
                })],
            },
        ),
        (
            "archive c0 — an exercise informs the target's signatories, its actors \
             and its choice observers, and bob is none of those, so the two stores diverge",
            Transaction {
                seed: Seed::ZERO,
                submitters: vec![party("alice")],
                roots: vec![Action::Exercise(Exercise {
                    target: ContractId("c0".into()),
                    choice: "Archive".into(),
                    actors: vec![party("alice")],
                    choice_observers: vec![],
                    argument: serde_json::json!({}),
                    consuming: true,
                    consequences: vec![],
                })],
            },
        ),
        (
            "archive c0 again — alice already holds it archived and rejects it, \
             which is first-sequenced-wins with no coordinator involved",
            Transaction {
                seed: Seed::ZERO,
                submitters: vec![party("alice")],
                roots: vec![Action::Exercise(Exercise {
                    target: ContractId("c0".into()),
                    choice: "Archive".into(),
                    actors: vec![party("alice")],
                    choice_observers: vec![],
                    argument: serde_json::json!({}),
                    consuming: true,
                    consequences: vec![],
                })],
            },
        ),
    ]
}

async fn start_sequencer() -> Result<String, BoxError> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let handle = SequencerHandle::spawn(1024);
    let svc = SequencerService::new(handle);
    tokio::spawn(async move {
        Server::builder()
            .add_service(SequencerServer::new(svc))
            .serve_with_incoming(TcpListenerStream::new(listener))
            .await
            .unwrap();
    });
    Ok(format!("http://{addr}"))
}

/// Wait until the participant has worked through the stream. A demo can poll;
/// a real node cannot, which is why the loop reports rather than waits.
async fn wait_for(store: &ParticipantStore, name: &str, target: i64) -> Result<(), BoxError> {
    for _ in 0..100 {
        if store.applied_seq().await? >= target {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Err(format!(
        "{name} stopped at seq {} instead of {target}; see the log above for why",
        store.applied_seq().await?
    )
    .into())
}

async fn count(store: &ParticipantStore, cypher: &str) -> Result<i64, BoxError> {
    let mut rows = store.inner.graph.execute(neo4rs::query(cypher)).await?;
    Ok(rows.next().await?.ok_or("query returned no row")?.get::<i64>("c")?)
}

async fn describe(store: &ParticipantStore, name: &str) -> Result<(), BoxError> {
    println!("\n{name}'s store");
    for cid in ["c0", "c1"] {
        match store.inner.resolve_contract(&ContractId(cid.into())).await? {
            Some(row) => println!(
                "  {cid}  {}  {}  signatories={:?} observers={:?}  {}",
                row.code_ref,
                if row.active { "active  " } else { "archived" },
                row.signatories,
                row.observers,
                row.arguments,
            ),
            None => println!("  {cid}  not held — {name} never witnessed its creation"),
        }
    }
    let events = count(store, "MATCH (n:Exercised) RETURN count(n) AS c").await?;
    let dangling = count(
        store,
        "MATCH (n:Exercised) WHERE NOT EXISTS { (n)-[:TARGET]->() } RETURN count(n) AS c",
    )
    .await?;
    println!("  exercise events: {events}, of which {dangling} point at no contract");
    println!("  applied through seq {}", store.applied_seq().await?);
    Ok(())
}

#[tokio::main]
async fn main() -> Result<(), BoxError> {
    let alice_uri = std::env::var("ALICE_STORE_URI").unwrap_or_else(|_| "neo4j://127.0.0.1:7687".into());
    let bob_uri = std::env::var("BOB_STORE_URI").unwrap_or_else(|_| "neo4j://127.0.0.1:7688".into());
    let user = std::env::var("STORE_USER").unwrap_or_else(|_| "neo4j".into());
    let pass = std::env::var("STORE_PASSWORD").unwrap_or_else(|_| "password".into());

    println!("alice's store: {alice_uri}");
    println!("bob's store:   {bob_uri}");
    let alice_store = ParticipantStore::connect(&alice_uri, &user, &pass).await?;
    let bob_store = ParticipantStore::connect(&bob_uri, &user, &pass).await?;
    alice_store.bootstrap().await?;
    bob_store.bootstrap().await?;

    let addr = start_sequencer().await?;
    println!("sequencer: {addr}\n");

    // Each participant runs the same loop the binary runs. It subscribes inside
    // the task, and delivery is live-only, so the submissions below must wait for
    // both subscriptions to register. `wait_for` catches it if they did not.
    let alice_loop = tokio::spawn(subscribe_and_apply(
        client::connect(addr.clone()).await?,
        ParticipantStore::connect(&alice_uri, &user, &pass).await?,
        "alice-node".to_string(),
        vec![party("alice")],
    ));
    let bob_loop = tokio::spawn(subscribe_and_apply(
        client::connect(addr.clone()).await?,
        ParticipantStore::connect(&bob_uri, &user, &pass).await?,
        "bob-node".to_string(),
        vec![party("bob")],
    ));
    tokio::time::sleep(Duration::from_millis(750)).await;

    let mut submitter = client::connect(addr).await?;
    for (seq, (what, tx)) in scenario().into_iter().enumerate() {
        println!("seq {seq}: {what}");
        submitter
            // `LoweringError` does not implement `std::error::Error`, so `?` cannot
            // convert it on its own.
            .submit(SubmitRequest {
                sender: "demo".into(),
                payload: codec::encode_bytes(&tx).map_err(|e| format!("encode: {e:?}"))?,
            })
            .await?;
    }

    wait_for(&alice_store, "alice", LAST_SEQ).await?;
    wait_for(&bob_store, "bob", LAST_SEQ).await?;
    alice_loop.abort();
    bob_loop.abort();

    describe(&alice_store, "alice").await?;
    describe(&bob_store, "bob").await?;

    println!();
    println!("The two stores disagree about c0, and neither holds the whole ledger.");
    println!("Browse alice at http://localhost:7474 and bob at http://localhost:7475");
    println!("(neo4j/password; in bob's browser connect to neo4j://localhost:7688).");
    println!("Queries to paste: docs/demo-cypher.md, section \"Layer 3: participant stores\".");
    Ok(())
}
