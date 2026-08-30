//! Synchronizer node (3a): the sequencer serialization actor and its gRPC
//! service. No ledger logic — total-ordered broadcast only.

pub mod config;
pub mod mediator;
pub mod sequencer;
pub mod service;

pub use config::SyncConfig;
pub use mediator::{check_tree, Aggregator, ConfirmationResponse, CountedResponse, Ignored,
    Verdict, ViewResponse};
pub use sequencer::{SequencerHandle, SYNCHRONIZER};
pub use service::SequencerService;
