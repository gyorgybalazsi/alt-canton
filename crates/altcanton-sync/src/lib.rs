//! Synchronizer node: the sequencer, and since 3d the mediator.
//!
//! The sequencer (3a) is the serialization actor and its gRPC service. It holds
//! no ledger logic — total-ordered broadcast only. The mediator (3d) settles a
//! verdict from the confirmations a transaction collects. It reads hashes and
//! informee data, and never view content.

use altcanton_proto::SequencedMessage;
use tokio::sync::mpsc;
use tokio_stream::{Stream, StreamExt};

pub mod config;
pub mod logging;
pub mod mediator;
pub mod on_chain;
pub mod order_locks;
pub mod relay;
pub mod sequencer;
pub mod service;
pub mod topology;
/// An in-process chain domain, for the multi-domain demo and the chain end-to-end test.
#[cfg(feature = "testing")]
pub mod testing;

pub use config::{MediatorLimits, SyncConfig};
pub use relay::RelayService;
pub use mediator::{check_tree, check_tree_size, Aggregator, ConfirmationResponse, CountedResponse, Ignored,
    Verdict, VerdictNotOrdered, ViewResponse};
pub use sequencer::{SequencerHandle, SYNCHRONIZER};
pub use service::SequencerService;
pub use topology::{SharedTopology, TopologyAdminService, TopologyKey, TopologySigners};

/// How many deliveries wait for the mediator before the chain reader waits for it. It matches the
/// depth `SequencerHandle::spawn` gives the mediator's subscription on the gRPC path.
pub const INBOX: usize = 1024;

/// Feed a mediator from a stream of chain deliveries.
///
/// **It waits rather than dropping.** §7 drops a slow gRPC subscriber, and this does not: a
/// full inbox holds the reader, whose own channel then holds its RPC paging. Losing a sequence
/// would leave the mediator's deadlines counting a tree it never saw.
///
/// **A function rather than a block inside `main`**, because nothing in this repository runs a
/// binary, and an invariant no test can reach is an invariant held up by reading alone.
pub async fn pump<S, E>(mut stream: S, tx: mpsc::Sender<SequencedMessage>, catch_up: Option<CatchUp>)
    -> Result<(), E>
where
    S: Stream<Item = Result<altcanton_chain::Delivery, E>> + Unpin,
{
    while let Some(item) = stream.next().await {
        let message = item?.message;
        // T9: history before the live head is folded for its topology, and never settled.
        if let Some(c) = &catch_up
            && message.sequence < c.below
        {
            c.topology.fold_message(&c.node, Some(&c.key), &message);
            continue;
        }
        // The mediator stopped; its own error is the one that matters, so this ends quietly.
        if tx.send(message).await.is_err() {
            return Ok(());
        }
    }
    Ok(())
}

/// **What a synchronizer reading the chain from 0 does with the history before it started**
/// (piece 3, T9). Every sequence below `below` is folded into `topology` and never reaches the
/// mediator: those requests were settled, or timed out, before this process ran, and a verdict
/// ordered for one now would reach nobody waiting on it.
pub struct CatchUp {
    pub below: u64,
    pub topology: SharedTopology,
    pub key: TopologyKey,
    pub node: String,
}
