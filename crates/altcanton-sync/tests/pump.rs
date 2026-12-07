//! The chain pump: what feeds the mediator under `--ordering solana`.
//!
//! **Neither test needs a chain.** The stream is `tokio_stream::iter`, so what these pin is the
//! pump's own rule and nothing else.

use altcanton_chain::reader::ReadError;
use altcanton_chain::Delivery;
use altcanton_proto::SequencedMessage;
use altcanton_sync::pump;
use std::time::Duration;
use tokio::sync::mpsc;

/// **A full inbox holds the pump; it never drops a sequence.** This is the Solana ordering
/// design's back-pressure rule, and row D2 is what proves the rule is load-bearing.
#[tokio::test]
async fn a_full_inbox_holds_the_pump_rather_than_losing_a_sequence() {
    let (tx, mut inbox) = mpsc::channel::<SequencedMessage>(2);
    let deliveries: Vec<Result<Delivery, ReadError>> =
        (0..5).map(|sequence| Ok(delivery(sequence))).collect();
    let mut pumping = tokio::spawn(pump(tokio_stream::iter(deliveries), tx, None));

    // The inbox holds two. The pump must still be running, because three have nowhere to go.
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!pumping.is_finished(), "the pump ran past a full inbox");

    // Drain, and every sequence arrives in order, none lost.
    let mut seen = Vec::new();
    while seen.len() < 5 {
        seen.push(inbox.recv().await.expect("the pump is still sending").sequence);
    }
    assert_eq!(seen, vec![0, 1, 2, 3, 4]);
    (&mut pumping).await.unwrap().unwrap();
}

/// A read error ends the pump and reaches its caller, which is what stops the synchronizer.
#[tokio::test]
async fn a_read_error_ends_the_pump_and_is_returned() {
    let (tx, _inbox) = mpsc::channel::<SequencedMessage>(8);
    let deliveries: Vec<Result<Delivery, ReadError>> =
        vec![Ok(delivery(0)), Err(ReadError::Unreadable { last: "no rpc".into() })];
    let e = pump(tokio_stream::iter(deliveries), tx, None).await.unwrap_err();
    assert!(matches!(e, ReadError::Unreadable { .. }), "{e}");
}

fn delivery(sequence: u64) -> Delivery {
    Delivery {
        message: SequencedMessage { sequence, sender: "alice".into(), envelopes: vec![],
            domain: "default".into(), nullifiers: vec![], release: None,
            record_time: 0 },
        cursor: Some(format!("sig{sequence}")), root: None,
    }
}

/// **T9: history below the live head is folded, never settled.** A synchronizer reading the chain
/// from 0 folds every topology transaction before its start into its state, and the mediator
/// receives only what was ordered from the live head on.
#[tokio::test]
async fn history_below_the_live_head_is_folded_and_never_reaches_the_mediator() {
    use altcanton_model::topology::{Mapping, Op, TopologyTransaction};
    use altcanton_model::{DomainId, Topology};
    use altcanton_proto::topology::encode_topology_transaction_bytes;
    use altcanton_proto::Envelope;
    use altcanton_sync::{CatchUp, SharedTopology, TopologyKey};
    use altcanton_validation::topology::{signing_hash, SignedTopologyTransaction};
    use solana_signer::Signer;

    let signer = solana_keypair::Keypair::new();
    // Piece 5: each member co-signs its own admission with the key it registers.
    let member = |seq: u64, id: &str| {
        let own = solana_keypair::Keypair::new();
        let tx = TopologyTransaction { op: Op::Replace, serial: 1,
            mapping: Mapping::Member { id: id.into(), key: Some(altcanton_model::PublicKey::ed25519(own.pubkey().to_bytes())) } };
        let hash = signing_hash(&DomainId::default_domain(), &tx);
        let signature = altcanton_validation::signature::sign(&altcanton_validation::topology::SigningKey::from_bytes(signer.secret_bytes()), &hash);
        let co_signatures = vec![altcanton_validation::signature::sign(&altcanton_validation::topology::SigningKey::from_bytes(own.secret_bytes()), &hash)];
        let mut d = delivery(seq);
        d.message.envelopes = vec![Envelope::broadcast(encode_topology_transaction_bytes(
            &SignedTopologyTransaction { tx, signature, co_signatures }))];
        Ok(d)
    };
    let topology = SharedTopology::new(Topology::genesis());
    let catch_up = CatchUp { below: 2, topology: topology.clone(), node: "synchronizer".into(),
        key: TopologyKey { domain: DomainId::default_domain(), key: altcanton_model::PublicKey::ed25519(signer.pubkey().to_bytes()) } };
    let deliveries: Vec<Result<Delivery, ReadError>> =
        vec![member(0, "p1"), member(1, "p2"), Ok(delivery(2)), Ok(delivery(3))];
    let (tx, mut inbox) = mpsc::channel::<SequencedMessage>(8);
    pump(tokio_stream::iter(deliveries), tx, Some(catch_up)).await.unwrap();

    let mut forwarded = Vec::new();
    while let Ok(m) = inbox.try_recv() { forwarded.push(m.sequence); }
    assert_eq!(forwarded, vec![2, 3], "only the live sequences reach the mediator");
    let state = topology.read();
    assert_eq!(state.seen, Some(1), "the pump read both sequences below the head");
    assert_eq!(state.topology.members(2).keys().cloned().collect::<Vec<_>>(), vec!["p1", "p2"]);
}
