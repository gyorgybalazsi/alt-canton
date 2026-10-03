//! The whole of a participant's store as a graph, for the ledger explorer.
//!
//! **Read-only, and outside the apply path.** Nothing here writes, and nothing the pipeline runs
//! reads it. The explorer's bridge calls it from its own process against the same database, which
//! the one-process-one-store rule on [`ParticipantStore`] allows: that rule is about writers.
//!
//! **Two autocommit reads, not one snapshot.** The nodes are read first and the edges second, so
//! an apply landing between them can add an edge whose endpoint the first read never saw.
//! [`store_graph`] drops such an edge rather than report a node it cannot describe. The next read
//! carries both.

use crate::store::ParticipantStore;
use altcanton_validation::StoreError;
use neo4rs::{query, BoltType};
use std::collections::{HashMap, HashSet};

fn backend(e: impl std::fmt::Display) -> StoreError { StoreError::Backend(e.to_string()) }

/// The labels the explorer shows. `Counter` is the one label the stores write and this leaves
/// out: it is bookkeeping, joined to nothing.
pub const GRAPH_LABELS: &[&str] = &[
    "Transaction", "Created", "Exercised", "Fetched", "Reassignment", "TopologyTransaction", "Party",
];

/// One node as the store holds it. `id` is Neo4j's element id.
#[derive(Debug, Clone)]
pub struct StoreNode {
    pub id: String,
    pub labels: Vec<String>,
    pub props: HashMap<String, BoltType>,
}

/// One relationship. `index` is the child position `ACTION` and `CONSEQUENCE` carry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreEdge {
    pub from: String,
    pub to: String,
    pub kind: String,
    pub index: Option<i64>,
}

#[derive(Debug, Clone, Default)]
pub struct StoreGraph {
    pub nodes: Vec<StoreNode>,
    pub edges: Vec<StoreEdge>,
}

/// Every node carrying one of [`GRAPH_LABELS`], and every relationship between two of them.
pub async fn store_graph(store: &ParticipantStore) -> Result<StoreGraph, StoreError> {
    let graph = &store.inner.graph;
    let mut rows = graph.execute(query(
        "MATCH (n) WHERE any(l IN labels(n) WHERE l IN $labels) \
         RETURN elementId(n) AS id, labels(n) AS labels, properties(n) AS props"
    ).param("labels", GRAPH_LABELS.iter().map(|l| l.to_string()).collect::<Vec<_>>()))
        .await.map_err(backend)?;
    let mut nodes = Vec::new();
    while let Some(r) = rows.next().await.map_err(backend)? {
        nodes.push(StoreNode {
            id: r.get("id").map_err(backend)?,
            labels: r.get("labels").map_err(backend)?,
            props: r.get("props").map_err(backend)?,
        });
    }
    let known: HashSet<&str> = nodes.iter().map(|n| n.id.as_str()).collect();

    let mut rows = graph.execute(query(
        "MATCH (a)-[r]->(b) \
         RETURN elementId(a) AS from, elementId(b) AS to, type(r) AS kind, r.index AS idx"
    )).await.map_err(backend)?;
    let mut edges = Vec::new();
    while let Some(r) = rows.next().await.map_err(backend)? {
        let edge = StoreEdge {
            from: r.get("from").map_err(backend)?,
            to: r.get("to").map_err(backend)?,
            kind: r.get("kind").map_err(backend)?,
            index: r.get("idx").map_err(backend)?,
        };
        if known.contains(edge.from.as_str()) && known.contains(edge.to.as_str()) {
            edges.push(edge);
        }
    }
    Ok(StoreGraph { nodes, edges })
}
