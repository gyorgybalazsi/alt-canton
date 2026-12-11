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
pub mod member_auth;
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
pub use member_auth::{MemberAuth, MemberAuthMode, MemberAuthService};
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
pub async fn pump<S, E>(mut stream: S, tx: mpsc::Sender<SequencedMessage>) -> Result<(), E>
where
    S: Stream<Item = Result<altcanton_chain::Delivery, E>> + Unpin,
{
    while let Some(item) = stream.next().await {
        // The history before the live head goes to the mediator too: `mediator::run_from`
        // folds its topology and reads back its own verdicts, and settles none of it.
        // The mediator stopped; its own error is the one that matters, so this ends quietly.
        if tx.send(item?.message).await.is_err() {
            return Ok(());
        }
    }
    Ok(())
}
