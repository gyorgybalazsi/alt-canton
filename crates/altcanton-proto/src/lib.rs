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

pub mod confirmation_proto {
    tonic::include_proto!("altcanton.confirmation");
}

pub mod relay_proto {
    tonic::include_proto!("altcanton.relay");
}

pub mod topology_proto {
    tonic::include_proto!("altcanton.topology");
}

pub mod commitment_proto {
    tonic::include_proto!("altcanton.commitment");
}

/// Issue #317's `UserManagementService` (stage A2).
pub mod user_management {
    tonic::include_proto!("altcanton.users");
}

/// Issue #315: the participant's admin services (`proto/admin.proto`).
pub mod admin {
    tonic::include_proto!("altcanton.admin");
}

// A transaction is much larger than a reassignment, and prost writes the oneof as an enum by
// value. Boxing it would mean hand-editing generated code, so the lint is allowed here.
#[allow(clippy::large_enum_variant)]
pub mod ledger {
    tonic::include_proto!("altcanton.ledger");
}

/// #254's pruning service (`proto/pruning.proto`).
pub mod pruning {
    tonic::include_proto!("altcanton.pruning");
}

pub mod crypto_proto {
    tonic::include_proto!("altcanton.crypto");
}

pub mod codec;
pub mod commitment;
pub mod confirmation;
pub mod crypto;
pub mod order;
pub mod topology;

pub use sequencer::{
    sequencer_client::SequencerClient,
    sequencer_server::{Sequencer, SequencerServer},
    sequencer_authentication_client::SequencerAuthenticationClient,
    sequencer_authentication_server::{SequencerAuthentication, SequencerAuthenticationServer},
    AuthenticateRequest, AuthenticateResponse, ChallengeRequest, ChallengeResponse,
    Envelope, SequencedMessage, SubmitRequest, SubmitResponse, SubscribeRequest,
};

/// Issue #387: the metadata entry that carries a member's sequencer token on `Submit` and
/// `Subscribe`, as 64 lowercase hex digits. Canton's is `authToken`, beside `memberId`
/// (`Constant.scala`, canton 3694e3f); ours names no member, because the token does.
pub const MEMBER_TOKEN_METADATA: &str = "altcanton-member-token";

impl Envelope {
    /// An envelope every subscriber receives. §7.1's one documented special
    /// case: 3a's messages are broadcasts and their tests keep their meaning.
    pub fn broadcast(payload: Vec<u8>) -> Envelope {
        Envelope { recipients: Vec::new(), payload }
    }

    /// An envelope only the named subscribers receive.
    pub fn to(recipients: Vec<String>, payload: Vec<u8>) -> Envelope {
        Envelope { recipients, payload }
    }
}
