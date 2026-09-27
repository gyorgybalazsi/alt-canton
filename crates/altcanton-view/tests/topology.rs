//! Piece 3's store half (T10): a participant writes each accepted topology
//! transaction beside its watermark, and a restarted participant rebuilds the
//! same topology from its store.
//!
//! **Every fixture value differs from its default**: a key, a nonzero serial
//! on each, a remove, and a signature of no zero byte, so a column the write
//! drops fails the read-back.

use altcanton_model::topology::{Mapping, Op, Topology, TopologyTransaction};
use altcanton_model::{DomainId, PartyId};
use altcanton_validation::topology::SignedTopologyTransaction;
use altcanton_view::{apply_topology, rebuild_topology, stored_topology, ApplyOutcome,
    ParticipantStore};
use testcontainers_modules::{neo4j::Neo4j, testcontainers::runners::AsyncRunner};

async fn start() -> (impl Sized, String, ParticipantStore) {
    let container = Neo4j::default().with_password("password").start().await.unwrap();
    let uri = format!("neo4j://127.0.0.1:{}", container.get_host_port_ipv4(7687).await.unwrap());
    let store = ParticipantStore::connect("alice-node", &uri, "neo4j", "password").await.unwrap();
    store.bootstrap().await.unwrap();
    (container, uri, store)
}

fn d(s: &str) -> DomainId { DomainId::new(s).unwrap() }

fn signed(op: Op, serial: u32, mapping: Mapping, sig: u8) -> SignedTopologyTransaction {
    SignedTopologyTransaction { tx: TopologyTransaction { op, serial, mapping }, signature: [sig; 64] }
}

fn member(id: &str, key: u8) -> Mapping {
    Mapping::Member { id: id.into(), key: Some([key; 32]) }
}

fn hosting(party: &str, participant: &str) -> Mapping {
    Mapping::Hosting { party: PartyId(party.into()), participant: participant.into() }
}

/// Sequence 0 admits two members, 1 carries nothing topology accepted, 2 hosts
/// alice and bob, 3 removes bob.
fn history() -> Vec<(u64, Vec<SignedTopologyTransaction>)> {
    vec![
        (0, vec![signed(Op::Replace, 1, member("p1", 7), 11),
                 signed(Op::Replace, 1, member("p2", 8), 12)]),
        (1, vec![]),
        (2, vec![signed(Op::Replace, 1, hosting("alice", "p1"), 13),
                 signed(Op::Replace, 1, hosting("bob", "p2"), 14)]),
        (3, vec![signed(Op::Remove, 2, hosting("bob", "p2"), 15)]),
    ]
}

async fn write(store: &ParticipantStore, domain: &DomainId) -> Topology {
    let mut live = Topology::genesis(true);
    for (seq, txs) in history() {
        for t in &txs { live.fold(seq, t.tx.clone()).unwrap(); }
        let cursor = format!("sig-{seq}");
        assert_eq!(apply_topology(store, domain, seq, &txs, Some(&cursor)).await.unwrap(),
            ApplyOutcome::Applied);
    }
    live
}

#[tokio::test]
async fn a_restarted_participant_rebuilds_the_same_topology_from_its_store() {
    let (_c, uri, store) = start().await;
    let a = d("domain-a");
    let live = write(&store, &a).await;
    assert_eq!(store.applied_seq(&a).await.unwrap(), 3);

    // Every stored field reads back as written, in fold order.
    let stored = stored_topology(&store, &a).await.unwrap();
    let expected: Vec<(u64, SignedTopologyTransaction)> = history().into_iter()
        .flat_map(|(seq, txs)| txs.into_iter().map(move |t| (seq, t))).collect();
    assert_eq!(stored, expected);

    // A second connection is the restarted process.
    drop(store);
    let again = ParticipantStore::connect("alice-node", &uri, "neo4j", "password").await.unwrap();
    again.bootstrap().await.unwrap();
    let rebuilt = rebuild_topology(&again, &a, Topology::genesis(true)).await.unwrap();
    for seq in 0..6 {
        for party in ["alice", "bob", "carol"] {
            let p = PartyId(party.into());
            assert_eq!(rebuilt.hosts(&p, seq), live.hosts(&p, seq), "{party} at {seq}");
        }
        assert_eq!(rebuilt.members(seq), live.members(seq), "members at {seq}");
    }
    assert_eq!(rebuilt.hosts(&PartyId("bob".into()), 3), Some("p2"));
    assert_eq!(rebuilt.hosts(&PartyId("bob".into()), 4), None);
    assert_eq!(rebuilt.head(), Some(3));
}

/// Each domain rebuilds from its own nodes only, and a hosting links to its
/// party in the graph.
#[tokio::test]
async fn topology_is_per_domain_and_a_hosting_links_its_party() {
    let (_c, _uri, store) = start().await;
    write(&store, &d("domain-a")).await;
    let b = rebuild_topology(&store, &d("domain-b"), Topology::genesis(true)).await.unwrap();
    assert!(b.members(100).is_empty());
    assert_eq!(store.applied_seq(&d("domain-b")).await.unwrap(), -1);

    let mut rows = store.inner.graph.execute(neo4rs::query(
        "MATCH (t:TopologyTransaction)-[:HOSTS]->(p:Party) RETURN p.party_id AS p, t.op AS op \
         ORDER BY t.offset, t.position")).await.unwrap();
    let mut got = Vec::new();
    while let Some(r) = rows.next().await.unwrap() {
        got.push((r.get::<String>("p").unwrap(), r.get::<String>("op").unwrap()));
    }
    assert_eq!(got, vec![("alice".into(), "replace".into()), ("bob".into(), "replace".into()),
        ("bob".into(), "remove".into())]);
}

/// A sequence at or below the watermark writes nothing, so a redelivered
/// sequence cannot store its transactions twice.
#[tokio::test]
async fn a_sequence_below_the_watermark_stores_nothing() {
    let (_c, _uri, store) = start().await;
    let a = d("domain-a");
    write(&store, &a).await;
    let again = signed(Op::Replace, 1, hosting("carol", "p1"), 16);
    assert_eq!(apply_topology(&store, &a, 2, &[again], None).await.unwrap(), ApplyOutcome::Skipped);
    assert_eq!(stored_topology(&store, &a).await.unwrap().len(), 5);
}

/// A stored transaction that no longer folds is a store error, never a guess.
#[tokio::test]
async fn a_stored_history_that_does_not_fold_is_a_store_error() {
    let (_c, _uri, store) = start().await;
    let a = d("domain-a");
    // A hosting on a participant no stored transaction admitted.
    apply_topology(&store, &a, 0, &[signed(Op::Replace, 1, hosting("alice", "p9"), 17)], None)
        .await.unwrap();
    let err = rebuild_topology(&store, &a, Topology::genesis(false)).await.unwrap_err();
    assert!(format!("{err:?}").contains("sequence 0"), "{err:?}");
}
