//! Participant node. In 3a it was a pure gRPC transport client. From 3b it also
//! owns a per-participant store and applies each sequenced transaction to its
//! parties' view (`run`).

pub mod acknowledge;
pub mod admin;
pub mod packages;
pub mod apply;
pub mod auth;
pub mod auto_assign;
pub mod client;
pub mod commitment;
pub mod config;
pub mod dedup;
pub mod disclosure;
pub mod interface_views;
pub mod ledger_api;
pub mod ledger_client;
pub mod logging;
pub mod confirm;
pub mod pruning;
pub mod request;
pub mod router;
pub mod run;
pub mod submission;
pub mod topology;
pub mod users;
pub mod wallet;
