//! Synchronizer node: the sequencer, and since 3d the mediator.
//!
//! The sequencer (3a) is the serialization actor and its gRPC service. It holds
//! no ledger logic — total-ordered broadcast only. The mediator (3d) settles a
//! verdict from the confirmations a transaction collects. It reads hashes and
//! informee data, and never view content.

pub mod config;
pub mod mediator;
pub mod relay;
pub mod sequencer;
pub mod service;

pub use config::SyncConfig;
pub use relay::RelayService;
pub use mediator::{check_tree, Aggregator, ConfirmationResponse, CountedResponse, Ignored,
    Verdict, VerdictNotOrdered, ViewResponse};
pub use sequencer::{SequencerHandle, SYNCHRONIZER};
pub use service::SequencerService;
