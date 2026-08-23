//! The Layer 3 sequencer wire contract (gRPC / prost), generated from
//! `proto/sequencer.proto` at build time. See `altcanton-sync` (server) and
//! `altcanton-participant` (client).

pub mod sequencer {
    tonic::include_proto!("altcanton.sequencer");
}

pub mod transaction {
    tonic::include_proto!("altcanton.transaction");
}

pub mod participant {
    tonic::include_proto!("altcanton.participant");
}

pub mod codec;

pub use sequencer::{
    sequencer_client::SequencerClient,
    sequencer_server::{Sequencer, SequencerServer},
    SequencedMessage, SubmitRequest, SubmitResponse, SubscribeRequest,
};
