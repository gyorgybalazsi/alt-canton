//! The `tonic` server adapter: translates the gRPC `Sequencer` service onto
//! the sequencer actor (`SequencerHandle`). Registration-before-response holds
//! because `subscribe` awaits the actor's ack before returning the stream.

use std::pin::Pin;

use altcanton_proto::{
    Sequencer, SequencedMessage, SubmitRequest, SubmitResponse, SubscribeRequest,
};
use tokio_stream::{wrappers::ReceiverStream, Stream, StreamExt};
use tonic::{Request, Response, Status};

use crate::sequencer::SequencerHandle;

pub struct SequencerService {
    handle: SequencerHandle,
}

impl SequencerService {
    pub fn new(handle: SequencerHandle) -> Self {
        Self { handle }
    }
}

#[tonic::async_trait]
impl Sequencer for SequencerService {
    type SubscribeStream = Pin<Box<dyn Stream<Item = Result<SequencedMessage, Status>> + Send>>;

    async fn submit(
        &self,
        request: Request<SubmitRequest>,
    ) -> Result<Response<SubmitResponse>, Status> {
        let req = request.into_inner();
        let sequence = self
            .handle
            .submit(req.sender, req.envelopes)
            .await
            .map_err(|e| Status::unavailable(e.to_string()))?;
        Ok(Response::new(SubmitResponse { sequence }))
    }

    async fn subscribe(
        &self,
        request: Request<SubscribeRequest>,
    ) -> Result<Response<Self::SubscribeStream>, Status> {
        let req = request.into_inner();
        // §19 point 14's declaration check is gone with piece 3 (T7): a node's
        // hosted parties come from the topology ledger, so there is nothing
        // for a declaration to disagree with.
        // Awaits actor registration before returning -> the client's Subscribe
        // call resolves only once it is guaranteed to receive later submits.
        let rx = self.handle.subscribe(req.subscriber).await;
        let stream = ReceiverStream::new(rx).map(Ok::<_, Status>);
        Ok(Response::new(Box::pin(stream)))
    }
}
