//! The `tonic` server adapter: translates the gRPC `Sequencer` service onto
//! the sequencer actor (`SequencerHandle`). Registration-before-response holds
//! because `subscribe` awaits the actor's ack before returning the stream.
//!
//! **Issue #387: with member authentication, both calls check a token first**
//! (`crate::member_auth`). [`SequencerService::new`] builds one without, which trusts every
//! `sender` and `subscriber`, as `--member-auth off` does.

use std::pin::Pin;

use altcanton_proto::{
    Sequencer, SequencedMessage, SubmitRequest, SubmitResponse, SubscribeRequest,
};
use tokio_stream::{wrappers::ReceiverStream, Stream};
use tonic::{Request, Response, Status};

use altcanton_chain::{status_of_refusal, OrderItem, Release};
use altcanton_proto::order::nullifiers_from_wire;

use crate::member_auth::{Closable, MemberAuth};
use crate::sequencer::SequencerHandle;

pub struct SequencerService {
    handle: SequencerHandle,
    auth: Option<MemberAuth>,
}

impl SequencerService {
    /// No member authentication: every `sender` and `subscriber` is believed.
    pub fn new(handle: SequencerHandle) -> Self {
        Self { handle, auth: None }
    }

    /// Issue #387: every call is checked against `auth`, whose own mode may still be off.
    pub fn with_member_auth(handle: SequencerHandle, auth: MemberAuth) -> Self {
        Self { handle, auth: Some(auth) }
    }
}

#[tonic::async_trait]
impl Sequencer for SequencerService {
    type SubscribeStream = Pin<Box<dyn Stream<Item = Result<SequencedMessage, Status>> + Send>>;

    async fn submit(
        &self,
        request: Request<SubmitRequest>,
    ) -> Result<Response<SubmitResponse>, Status> {
        if let Some(auth) = &self.auth {
            auth.authorize_submit(request.metadata(), &request.get_ref().sender).await?;
        }
        let req = request.into_inner();
        let nullifiers = nullifiers_from_wire(&req.nullifiers)
            .map_err(|e| Status::invalid_argument(format!("nullifiers: {e}")))?;
        let item = OrderItem { sender: req.sender, envelopes: req.envelopes, nullifiers,
            release: req.release.map(|holder| Release { holder, nullifiers: Vec::new() }),
            max_record_time: req.max_record_time };
        // Piece 4: a refusal travels as the status `altcanton_chain` reads back into
        // the same `OrderError`, so a gRPC submitter sees what an in-process one does.
        let sequence = self
            .handle
            .order(item)
            .await
            .map_err(|e| status_of_refusal(&e).unwrap_or_else(|| Status::unavailable(e.to_string())))?;
        Ok(Response::new(SubmitResponse { sequence }))
    }

    async fn subscribe(
        &self,
        request: Request<SubscribeRequest>,
    ) -> Result<Response<Self::SubscribeStream>, Status> {
        // Checked before the actor registers anything, so a refused caller costs it nothing.
        let close = match &self.auth {
            Some(auth) => auth.authorize_subscribe(request.metadata(), &request.get_ref().subscriber)?,
            None => None,
        };
        let req = request.into_inner();
        // §19 point 14's declaration check is gone with piece 3 (T7): a node's
        // hosted parties come from the topology ledger, so there is nothing
        // for a declaration to disagree with.
        // Awaits actor registration before returning -> the client's Subscribe
        // call resolves only once it is guaranteed to receive later submits.
        let rx = self.handle.subscribe(req.subscriber).await;
        let stream = Closable::new(ReceiverStream::new(rx), close);
        Ok(Response::new(Box::pin(stream)))
    }
}
