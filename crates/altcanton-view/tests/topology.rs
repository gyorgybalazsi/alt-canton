//! Piece 3's store half (T10): a participant writes each accepted topology
//! transaction beside its watermark, and a restarted participant rebuilds the
//! same topology from its store.
//!
//! **Every fixture value differs from its default**: a key, a nonzero serial
//! on each, a remove, a signature of no zero byte, and a co-signature on
//! every transaction, so a column the write drops fails the read-back.
//!
//! **The co-signatures are real** (piece 5): `rebuild_topology` checks each one
//! again, so a fixture with made-up bytes would not rebuild.

use altcanton_model::topology::{Mapping, Op, Permission, Topology, TopologyTransaction};
use altcanton_model::{DomainId, PackageId, PartyId, SourceId};
use altcanton_validation::topology::{co_sign, SignedTopologyTransaction, SigningKey};
use altcanton_view::{apply_topology, rebuild_topology, stored_topology, ApplyOutcome,
    ParticipantStore};
use altcanton_store::testing::{query, strings, TestServer};
use altcanton_store::StoreConfig;

async fn start() -> (impl Sized, StoreConfig, ParticipantStore) {
    let container = TestServer::start().await;
    let uri = container.database("store").await;
    let store = ParticipantStore::connect("alice-node", &uri).await.unwrap();
    store.bootstrap().await.unwrap();
    (container, uri, store)
}

fn d(s: &str) -> DomainId { DomainId::new(s).unwrap() }

/// The member's or the party's own key, by seed.
fn own(seed: u8) -> SigningKey { SigningKey::from_bytes(&[seed; 32]) }

/// `mapping` under the topology key's signature `sig`, which the rebuild does
/// not check again, and co-signed by `co`, which it does.
fn signed(op: Op, serial: u32, mapping: Mapping, sig: u8, co: &[u8]) -> SignedTopologyTransaction {
    let tx = TopologyTransaction { op, serial, mapping };
    let co_signatures = co.iter().map(|&seed| co_sign(&own(seed), &a(), &tx)).collect();
    let signature = altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([sig; 32]), [sig; 64]);
    SignedTopologyTransaction { tx, signature: Some(signature), co_signatures }
}

fn a() -> DomainId { d("domain-a") }

fn member(id: &str, key: u8) -> Mapping {
    Mapping::Member { id: id.into(), key: Some(altcanton_validation::signature::public_key(&own(key))) }
}

/// `name::fingerprint` (K12), under the key that creates it: alice and carol
/// are local to p1 (seed 7), bob is external under seed 9.
fn party(name: &str) -> PartyId {
    let creator = match name { "alice" | "carol" => 7, "bob" => 9, other => panic!("no creator for {other}") };
    PartyId::with_fingerprint(name, &altcanton_validation::signature::public_key(&own(creator)))
}

/// #306 A4b: `keys` at `threshold`.
fn party_keys(name: &str, threshold: u32, keys: &[u8]) -> Mapping {
    Mapping::PartyKey { party: party(name), keys: altcanton_model::topology::PartyKeys { threshold,
        keys: keys.iter().map(|k| altcanton_validation::signature::public_key(&own(*k))).collect() } }
}

fn hosting(name: &str, participant: &str) -> Mapping {
    Mapping::single_host(party(name), participant)
}

/// Carol on p1 and p2 to confirm and p3 to observe, two of them to agree.
fn carol() -> Mapping {
    Mapping::Hosting { party: party("carol"), threshold: 2, hosts: [
        ("p1".to_string(), Permission::Confirmation), ("p2".to_string(), Permission::Confirmation),
        ("p3".to_string(), Permission::Observation)].into() }
}

/// Code identity C5: `participant` vets the package `[b; 32]` as `module`.
fn vetting(participant: &str, module: &str, b: u8) -> Mapping {
    Mapping::VettedPackage { participant: participant.into(), module: module.into(), package: PackageId([b; 32]),
        version: altcanton_model::schema::Version::parse(&format!("1.{b}.10")).unwrap(),
        source: SourceId([b ^ 0x80; 32]) }
}

/// Sequence 0 admits three members, 1 gives bob his own two keys at threshold 2
/// (a set and a threshold a dropped column would not read back as) and p2 vets a
/// package, 2 hosts alice and bob on one participant each and carol on all
/// three and sets the ledger time tolerance, 3 removes bob, with his own
/// consent alone, both of his keys.
///
/// **Carol's hosting carries every value piece 6 stores**: threshold 2, which
/// a dropped column would not read back as, and two permissions, so a list
/// read back in another order changes the map.
fn history() -> Vec<(u64, Vec<SignedTopologyTransaction>)> {
    vec![
        (0, vec![signed(Op::Replace, 1, member("p1", 7), 11, &[7]),
                 signed(Op::Replace, 1, member("p2", 8), 12, &[8]),
                 signed(Op::Replace, 1, member("p3", 10), 16, &[10])]),
        (1, vec![signed(Op::Replace, 1, party_keys("bob", 2, &[9, 23]), 18, &[9, 23]),
                 signed(Op::Replace, 1, vetting("p2", "token", 5), 19, &[8])]),
        (2, vec![signed(Op::Replace, 1, hosting("alice", "p1"), 13, &[7]),
                 signed(Op::Replace, 1, hosting("bob", "p2"), 14, &[8, 9, 23]),
                 signed(Op::Replace, 1, carol(), 17, &[7, 8, 10]),
                 signed(Op::Replace, 1, Mapping::DomainParameters { ledger_time_tolerance_micros: 45_000_000, reconciliation_interval_secs: 7,
                     // Two schemes, not the default Ed25519 alone, so a dropped column cannot pass.
                     signing_schemes: [altcanton_model::SigningScheme::Ed25519, altcanton_model::SigningScheme::MlDsa65].into() },
                     20, &[])]), // not the default 60, which a dropped column reads as
        // #306 A4a: a rotated topology key, co-signed by the new key.
        (3, vec![signed(Op::Remove, 2, hosting("bob", "p2"), 15, &[9, 23]),
                 signed(Op::Replace, 1, Mapping::DomainKey { key: altcanton_validation::signature::public_key(&own(21)) },
                     22, &[21])]),
    ]
}

async fn write(store: &ParticipantStore, domain: &DomainId) -> Topology {
    let mut live = Topology::genesis();
    for (seq, txs) in history() {
        for t in &txs { live.fold(seq, t.tx.clone()).unwrap(); }
        let cursor = format!("sig-{seq}");
        assert_eq!(apply_topology(store, domain, seq, &txs, Some(&cursor), None).await.unwrap(),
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
    let again = ParticipantStore::connect("alice-node", &uri).await.unwrap();
    again.bootstrap().await.unwrap();
    let rebuilt = rebuild_topology(&again, &a, Topology::genesis()).await.unwrap();
    for seq in 0..6 {
        for name in ["alice", "bob", "carol"] {
            let p = party(name);
            assert_eq!(rebuilt.hosts(&p, seq), live.hosts(&p, seq), "{name} at {seq}");
            assert_eq!(rebuilt.hosts_of(&p, seq), live.hosts_of(&p, seq), "{name}'s hosts at {seq}");
            assert_eq!(rebuilt.threshold_of(&p, seq), live.threshold_of(&p, seq), "{name}'s threshold at {seq}");
            assert_eq!(rebuilt.party_keys(&p, seq), live.party_keys(&p, seq), "{name}'s key at {seq}");
        }
        assert_eq!(rebuilt.members(seq), live.members(seq), "members at {seq}");
        for name in ["alice", "bob", "carol"] {
            assert_eq!(rebuilt.owner_member(&party(name)), live.owner_member(&party(name)), "{name}'s owner");
        }
        assert_eq!(rebuilt.ledger_time_tolerance(seq), live.ledger_time_tolerance(seq), "tolerance at {seq}");
        let genesis = altcanton_validation::signature::public_key(&own(1));
        assert_eq!(rebuilt.topology_key(&genesis, seq), live.topology_key(&genesis, seq), "topology key at {seq}");
        for node in ["p1", "p2"] {
            assert_eq!(rebuilt.vetted_modules(node, seq), live.vetted_modules(node, seq), "{node}'s vettings at {seq}");
        }
    }
    assert_eq!(rebuilt.vetted_modules("p2", 2).get("token"), Some(&PackageId([5; 32])));
    assert_eq!(rebuilt.hosts(&party("bob"), 3), Some("p2"));
    assert_eq!(rebuilt.hosts(&party("bob"), 4), None);
    assert_eq!(rebuilt.threshold_of(&party("carol"), 3), Some(2));
    assert_eq!(rebuilt.party_keys(&party("bob"), 2).map(|k| (k.threshold, k.keys.len())), Some((2, 2)));
    assert_eq!(rebuilt.owner_member(&party("carol")), Some("p1"), "A4b: the creator is recorded on rebuild too");
    assert_eq!(rebuilt.ledger_time_tolerance(3), 45_000_000);
    assert_eq!(rebuilt.topology_key(&altcanton_validation::signature::public_key(&own(1)), 4),
        altcanton_validation::signature::public_key(&own(21)));
    assert_eq!(rebuilt.head(), Some(3));
}

/// Each domain rebuilds from its own nodes only, and a hosting links to its
/// party in the graph.
#[tokio::test]
async fn topology_is_per_domain_and_a_hosting_links_its_party() {
    let (_c, _uri, store) = start().await;
    write(&store, &d("domain-a")).await;
    let b = rebuild_topology(&store, &d("domain-b"), Topology::genesis()).await.unwrap();
    assert!(b.members(100).is_empty());
    assert_eq!(store.applied_seq(&d("domain-b")).await.unwrap(), -1);

    let got = strings(&store.inner,
        "SELECT VALUE s FROM (SELECT out.party_id + ' ' + in.op AS s, in.offset AS o, \
         in.position AS pos FROM hosts ORDER BY o, pos)").await;
    assert_eq!(got, vec![format!("{} replace", party("alice").0),
        format!("{} replace", party("bob").0), format!("{} replace", party("carol").0),
        format!("{} remove", party("bob").0)]);
    let keyed = strings(&store.inner, "SELECT VALUE out.party_id FROM keys").await;
    assert_eq!(keyed, vec![party("bob").0]);
}

/// A sequence at or below the watermark writes nothing, so a redelivered
/// sequence cannot store its transactions twice.
#[tokio::test]
async fn a_sequence_below_the_watermark_stores_nothing() {
    let (_c, _uri, store) = start().await;
    let a = d("domain-a");
    write(&store, &a).await;
    let again = signed(Op::Replace, 1, hosting("carol", "p1"), 16, &[7]);
    assert_eq!(apply_topology(&store, &a, 2, &[again], None, None).await.unwrap(), ApplyOutcome::Skipped);
    let written: usize = history().iter().map(|(_, txs)| txs.len()).sum();
    assert_eq!(stored_topology(&store, &a).await.unwrap().len(), written);
}

/// A stored transaction that no longer folds is a store error, never a guess.
#[tokio::test]
async fn a_stored_history_that_does_not_fold_is_a_store_error() {
    let (_c, _uri, store) = start().await;
    let a = d("domain-a");
    // A hosting on a participant no stored transaction admitted.
    apply_topology(&store, &a, 0, &[signed(Op::Replace, 1, hosting("alice", "p9"), 17, &[7])], None, None)
        .await.unwrap();
    let err = rebuild_topology(&store, &a, Topology::genesis()).await.unwrap_err();
    assert!(format!("{err:?}").contains("sequence 0"), "{err:?}");
}

/// Piece 5's section 10: the rebuild checks every stored co-signature again,
/// so a store whose consent was altered does not rebuild.
#[tokio::test]
async fn a_stored_co_signature_that_does_not_verify_is_a_store_error() {
    let (_c, _uri, store) = start().await;
    let a = a();
    let mut forged = signed(Op::Replace, 1, member("p1", 7), 11, &[7]);
    let co = &forged.co_signatures[0];
    let mut bytes = co.bytes().to_vec();
    bytes[0] ^= 1;
    forged.co_signatures[0] = altcanton_model::Signature::new(co.scheme(), co.signed_by(), bytes).unwrap();
    apply_topology(&store, &a, 0, &[forged], None, None).await.unwrap();
    let err = rebuild_topology(&store, &a, Topology::genesis()).await.unwrap_err();
    assert!(format!("{err:?}").contains("does not verify"), "{err:?}");
}

/// A node written before piece 5 has no `co_signatures`, and the rebuild
/// refuses it rather than reading it as a transaction nobody had to consent to.
#[tokio::test]
async fn a_node_written_before_piece_5_is_refused() {
    let (_c, _uri, store) = start().await;
    let a = a();
    apply_topology(&store, &a, 0, &[signed(Op::Replace, 1, member("p1", 7), 11, &[7])], None, None)
        .await.unwrap();
    query(&store.inner, "UPDATE topology_transaction UNSET co_signatures").await;
    let err = rebuild_topology(&store, &a, Topology::genesis()).await.unwrap_err();
    assert!(format!("{err:?}").contains("has no co_signatures"), "{err:?}");
}
