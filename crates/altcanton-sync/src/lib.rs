//! Synchronizer node (3a): the sequencer serialization actor and its gRPC
//! service. No ledger logic — total-ordered broadcast only.

pub mod sequencer;

pub use sequencer::SequencerHandle;
