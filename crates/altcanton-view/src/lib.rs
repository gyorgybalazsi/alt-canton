//! Per-participant projection views (Layer 3, 3b): each participant stores only
//! its parties' projection of the ledger as a graph-native sub-DAG, validated
//! under Layer-1 rules against its own store.

mod acs_facts;
pub mod commitment;
pub mod dedup;
pub mod pipeline;
pub mod packages;
pub mod prune;
pub mod reads;
pub mod reassign;
pub mod store;
pub mod topology;
pub mod users;

pub use pipeline::{apply_sequenced, apply_views, apply_views_with, ApplyMeta, Evidence, record_skipped, snapshot_for_subtrees,
    ApplyOutcome};
pub use reassign::{apply_reassignment, apply_reassignment_with, in_transit, reassignment_state, unassignment_of, TransitPage, Unassignment};
pub use store::ParticipantStore;
pub use topology::{apply_topology, greatest_stored_tolerance, rebuild_topology, stored_topology};
