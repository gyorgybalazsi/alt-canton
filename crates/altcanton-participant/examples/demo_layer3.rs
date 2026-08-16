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
//! Each browser applies this demo's stylesheet and plays its own guide as soon
//! as it connects, so nodes carry readable captions instead of being grey
//! circles, and the queries arrive ready to click.
//!
//! Override the connections with env vars: ALICE_STORE_URI, BOB_STORE_URI,
//! STORE_USER, STORE_PASSWORD.
//!
//! The sequencer and both participant loops run as tasks in this one process,
//! but they talk over real gRPC on localhost and run the real apply loop, so
//! only the process boundary is simulated.
//!
//! The five transactions below make the whole of 3b visible in the browser:
//! the two stores hold different graphs, bob ends up holding an event node that
//! points at no contract, and both participants reject a double spend with no
//! coordinator between them.
//! Each participant groups its own slice under a Transaction node of its own,
//! so bob witnesses fewer transactions than alice and the graph says so.

use altcanton_model::transaction::{Action, Create, Exercise, Transaction};
use altcanton_model::{CodeRef, ContractId, PartyId, Seed};
use altcanton_participant::client;
use altcanton_participant::run;
use altcanton_proto::{codec, SequencerServer, SubmitRequest};
use altcanton_sync::{SequencerHandle, SequencerService};
use altcanton_view::ParticipantStore;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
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
            "exercise Reveal on c1 — it consumes c1 and creates c2 as a consequence. \
             Bob is a choice observer, so he witnesses the exercise and, by divulgence, \
             c2 as well — even though he holds no c1 for the event to point at",
            Transaction {
                seed: Seed::ZERO,
                submitters: vec![party("alice")],
                roots: vec![Action::Exercise(Exercise {
                    target: ContractId("c1".into()),
                    choice: "Reveal".into(),
                    actors: vec![party("alice")],
                    choice_observers: vec![party("bob")],
                    argument: serde_json::json!({"note": "look at this"}),
                    consuming: true,
                    consequences: vec![Action::Create(Create {
                        contract_id: ContractId("c2".into()),
                        code_ref: CodeRef("demo#Revealed".into()),
                        signatories: vec![party("alice")],
                        observers: vec![],
                        arguments: serde_json::json!({"amount": 7, "revealed": true}),
                    })],
                })],
            },
        ),
        (
            "archive c0 — a consuming exercise informs the target's stakeholders, \
             signatories and observers alike, so bob sees the archival of a contract \
             he observes and the two copies agree",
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
            "archive c0 again — both hold it archived, so both reject it. \
             That is first-sequenced-wins, agreed on by two participants \
             with no coordinator between them",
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

/// One slide of a Neo4j Browser guide. A `runnable` block is clickable in the
/// guide pane, which is how the queries reach the browser: favourites live in
/// the browser's own localStorage and no server can write them.
fn slide(title: &str, text: &str, cypher: &str) -> String {
    format!(
        "<slide class=\"row-fluid\"><div class=\"col-sm-12\">\
         <h3>{title}</h3><p>{text}</p>\
         <pre class=\"pre-scrollable code runnable\">{cypher}</pre>\
         </div></slide>"
    )
}

/// A Neo4j Browser stylesheet (GraSS), applied automatically alongside the
/// guide. Without it every node is an unlabelled grey circle and you have to
/// click one to learn what it is. GraSS selects on labels and properties only,
/// so an archived contract cannot be styled apart from an active one — archival
/// is an incoming CONSUMES edge here, not a property.
fn stylesheet() -> &'static str {
    r#"node {
  diameter: 50px;
  color: #A5ABB6;
  border-color: #9AA1AC;
  border-width: 2px;
  text-color-internal: #FFFFFF;
  font-size: 10px;
}
relationship {
  color: #A5ABB6;
  shaft-width: 1px;
  font-size: 8px;
  padding: 3px;
  text-color-external: #000000;
  text-color-internal: #FFFFFF;
  caption: "<type>";
}
node.Created {
  color: #68BDF6;
  border-color: #5CA8DB;
  diameter: 65px;
  caption: "{contract_id}";
}
node.Exercised {
  color: #FFC454;
  border-color: #D7A013;
  diameter: 55px;
  caption: "{choice_name}";
}
node.Fetched {
  color: #6DCE9E;
  border-color: #60B58B;
  diameter: 55px;
  caption: "fetch";
}
node.Party {
  color: #C990C0;
  border-color: #B261A5;
  diameter: 50px;
  caption: "{party_id}";
}
node.Transaction {
  color: #F79767;
  border-color: #F36924;
  diameter: 60px;
  caption: "tx @{offset}";
}
node.Counter {
  color: #D9D9D9;
  border-color: #BDBDBD;
  diameter: 30px;
  caption: "{name}";
}
"#
}

/// The guide Neo4j Browser plays when it connects to this participant's store.
fn guide_html(who: &str) -> String {
    let other = if who == "alice" { "bob" } else { "alice" };
    let slides = [
        slide(
            &format!("{who}'s ledger"),
            &format!(
                "This database holds only what {who}'s parties witness. {other} has a different \
                 database with a different graph. Neither holds the whole ledger — the ledger is \
                 the two of them added together. Click a query to run it, and star it to keep it \
                 in Favourites."
            ),
            "MATCH (n) WHERE NOT n:Counter\nOPTIONAL MATCH (n)-[r]->(m) WHERE NOT m:Counter\nRETURN n, r, m",
        ),
        slide(
            "Contracts held",
            "Every contract this participant stores, and whether it is still active. Compare the \
             answer with the other participant's. Both agree that c0 is archived: bob observes \
             it, and a consuming exercise informs the target's stakeholders. They differ on c1, \
             which bob never saw at all. Both hold c2, which the Reveal exercise created — bob \
             only through divulgence.",
            "MATCH (c:Created)\nRETURN c.contract_id AS contract, c.template_name AS template,\n       NOT EXISTS { (c)<-[:CONSUMES]-() } AS active,\n       c{.*} AS properties\nORDER BY c.offset",
        ),
        slide(
            "Divulged events",
            "An event that points at no contract is correct, not corruption. The participant \
             witnessed an action on a contract it is not a stakeholder of, so it keeps the event \
             and stores no contract it was never told about. Empty for alice, one row for bob: \
             the Reveal exercise, whose target c1 bob never saw.",
            "MATCH (n:Exercised|Fetched) WHERE NOT EXISTS { (n)-[:TARGET]->() }\nRETURN n.offset AS seq, labels(n)[0] AS kind, n{.*} AS properties",
        ),
        slide(
            "Transaction structure",
            "Each Transaction node groups one participant's slice of one transaction, and holds \
             nothing else. An ACTION edge points at a root of that slice, and its index says where \
             the action sat in the original transaction, so pruning never renumbers it. A \
             CONSEQUENCE edge joins two events the participant witnessed. Here it joins the Reveal \
             exercise to the contract it created. Bob has that edge too: he witnessed the \
             exercise, so divulgence gave him its consequence, a contract he is not a stakeholder \
             of.",
            "MATCH (t:Transaction)-[a:ACTION]->(root)\nOPTIONAL MATCH (root)-[c:CONSEQUENCE]->(child)\nRETURN t.offset AS seq, a.index AS action_index, labels(root)[0] AS root_kind,\n       coalesce(root.contract_id, root.choice_name) AS root_is,\n       child.contract_id AS consequence\nORDER BY seq, action_index",
        ),
        slide(
            "Who sees what",
            "The party roles this participant recorded. A participant only ever stores roles on \
             events it witnessed.",
            "MATCH (n)-[r:SIGNATORY|OBSERVER|ACTED|CHOICE_OBSERVER]->(p:Party)\nRETURN labels(n)[0] AS node, coalesce(n.contract_id, n.choice_name) AS what,\n       type(r) AS role, p.party_id AS party\nORDER BY what, role",
        ),
        slide(
            "Progress through the stream",
            "The counter holds the next expected sequence, so subtract one. Both participants \
             reach 4. Bob applied every message but witnessed nothing in three of them.",
            "MATCH (c:Counter {name:'applied_seq'}) RETURN c.value - 1 AS applied_through",
        ),
    ]
    .concat();
    format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>{who}'s ledger</title></head>\
         <body><article class=\"guide\"><carousel class=\"deck container-fluid\">{slides}</carousel>\
         </article></body></html>"
    )
}

/// Serve the guides to the browser. The page lives on a different origin from
/// Neo4j Browser, so every response carries CORS headers, for OPTIONS as well
/// as GET.
async fn serve_guides(port: u16) -> Result<(), BoxError> {
    let listener = TcpListener::bind(("127.0.0.1", port)).await?;
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let Ok(n) = sock.read(&mut buf).await else { return };
                let req = String::from_utf8_lossy(&buf[..n]);
                let mut parts = req.split_whitespace();
                let method = parts.next().unwrap_or("GET");
                let path = parts.next().unwrap_or("/");
                let (body, content_type) = match path {
                    "/alice.html" => (guide_html("alice"), "text/html; charset=utf-8"),
                    "/bob.html" => (guide_html("bob"), "text/html; charset=utf-8"),
                    "/demo.grass" => (stylesheet().to_string(), "text/plain; charset=utf-8"),
                    _ => (
                        "<p>Try /alice.html, /bob.html or /demo.grass</p>".to_string(),
                        "text/html; charset=utf-8",
                    ),
                };
                let body = if method == "OPTIONS" { String::new() } else { body };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\n\
                     Content-Length: {}\r\nAccess-Control-Allow-Origin: *\r\n\
                     Access-Control-Allow-Methods: GET, OPTIONS\r\n\
                     Access-Control-Allow-Headers: *\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            });
        }
    });
    Ok(())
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
    for cid in ["c0", "c1", "c2"] {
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
    let tree = count(store, "MATCH ()-[r:CONSEQUENCE]->() RETURN count(r) AS c").await?;
    println!("  exercise events: {events}, of which {dangling} point at no contract");
    println!("  consequence edges: {tree}");
    let txs = count(store, "MATCH (t:Transaction) RETURN count(t) AS c").await?;
    println!("  transactions witnessed: {txs} of 5");
    println!("  applied through seq {}", store.applied_seq().await?);
    Ok(())
}

#[tokio::main]
async fn main() -> Result<(), BoxError> {
    let alice_uri = std::env::var("ALICE_STORE_URI").unwrap_or_else(|_| "neo4j://127.0.0.1:7687".into());
    let bob_uri = std::env::var("BOB_STORE_URI").unwrap_or_else(|_| "neo4j://127.0.0.1:7688".into());
    let user = std::env::var("STORE_USER").unwrap_or_else(|_| "neo4j".into());
    let pass = std::env::var("STORE_PASSWORD").unwrap_or_else(|_| "password".into());

    let guide_port: u16 = std::env::var("GUIDE_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(8474);
    serve_guides(guide_port).await?;

    println!("guides:        http://localhost:{guide_port}/alice.html and /bob.html");
    println!("stylesheet:    http://localhost:{guide_port}/demo.grass");
    println!("alice's store: {alice_uri}");
    println!("bob's store:   {bob_uri}");
    let alice_store = ParticipantStore::connect(&alice_uri, &user, &pass).await?;
    let bob_store = ParticipantStore::connect(&bob_uri, &user, &pass).await?;
    alice_store.bootstrap().await?;
    bob_store.bootstrap().await?;

    let addr = start_sequencer().await?;
    println!("sequencer: {addr}\n");

    // Each participant runs the same loop the binary runs. Subscribe here rather
    // than inside the spawned task: the sequencer registers before it answers,
    // so once these return every submission below is delivered. Delivery is
    // live-only, so a message missed while a subscription was still registering
    // would be gone, and sleeping and hoping is a race.
    let mut alice_client = client::connect(addr.clone()).await?;
    let mut bob_client = client::connect(addr.clone()).await?;
    let alice_stream = run::subscribe(&mut alice_client, "alice-node").await?;
    let bob_stream = run::subscribe(&mut bob_client, "bob-node").await?;
    let alice_loop = tokio::spawn(run::apply_stream(
        alice_stream,
        ParticipantStore::connect(&alice_uri, &user, &pass).await?,
        "alice-node".to_string(),
        vec![party("alice")],
    ));
    let bob_loop = tokio::spawn(run::apply_stream(
        bob_stream,
        ParticipantStore::connect(&bob_uri, &user, &pass).await?,
        "bob-node".to_string(),
        vec![party("bob")],
    ));

    let mut submitter = client::connect(addr).await?;
    for (seq, (what, tx)) in scenario().into_iter().enumerate() {
        println!("seq {seq}: {what}");
        submitter
            .submit(SubmitRequest { sender: "demo".into(), payload: codec::encode_bytes(&tx)? })
            .await?;
    }

    wait_for(&alice_store, "alice", LAST_SEQ).await?;
    wait_for(&bob_store, "bob", LAST_SEQ).await?;
    alice_loop.abort();
    bob_loop.abort();

    describe(&alice_store, "alice").await?;
    describe(&bob_store, "bob").await?;

    println!();
    println!("The two stores hold different graphs, and neither holds the whole ledger.");
    println!("Browse alice at http://localhost:7474 and bob at http://localhost:7475");
    println!("(neo4j/password; in bob's browser connect to neo4j://localhost:7688).");
    println!("Each browser plays its own guide on connect, with the queries ready to click.");
    println!("The guides are served from http://localhost:{guide_port}, so leave this running.");
    println!("Press Ctrl-C to stop. The databases outlive it; `just neo4j-layer3-stop` clears them.");
    loop {
        tokio::time::sleep(Duration::from_secs(3600)).await;
    }
}
