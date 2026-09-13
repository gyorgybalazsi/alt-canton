//! The `tonic` server adapter: translates the gRPC `Sequencer` service onto
//! the sequencer actor (`SequencerHandle`). Registration-before-response holds
//! because `subscribe` awaits the actor's ack before returning the stream.

use std::pin::Pin;

use altcanton_model::{PartyId, Topology};
use altcanton_proto::{
    Sequencer, SequencedMessage, SubmitRequest, SubmitResponse, SubscribeRequest,
};
use std::collections::BTreeSet;
use tokio_stream::{wrappers::ReceiverStream, Stream, StreamExt};
use tonic::{Request, Response, Status};

use crate::sequencer::{SequencerHandle, SYNCHRONIZER};

pub struct SequencerService {
    handle: SequencerHandle,
    /// §13's party map, the synchronizer's own. The subscribe check below is
    /// the only thing that reads it here.
    parties: Topology,
}

impl SequencerService {
    pub fn new(handle: SequencerHandle, parties: Topology) -> Self {
        Self { handle, parties }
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
        // §19 point 14. **The comparison is over sets.** `--parties` is a
        // comma-split string that neither sorts nor deduplicates, so a list
        // comparison would refuse a correctly configured node that wrote its
        // parties in another order.
        //
        // **Sequence 0, and issue #110 carries why.** A subscription is not a
        // sequenced event, so it has no sequence of its own, and `parties_of`
        // ignores the argument today.
        let declared: BTreeSet<PartyId> =
            req.parties.iter().cloned().map(PartyId).collect();
        let assigned = self.parties.parties_of(&req.subscriber, 0);
        // **A node that declares nothing is admitted.** `--parties` is
        // optional and defaults to empty, which keeps 3a's transport-only mode
        // available. Refusing an identifier the map does not know was designed
        // and dropped on 2026-09-06: §17 ships no authentication, so nothing
        // stops a stranger subscribing under a *known* identifier instead.
        if !declared.is_empty() && declared != assigned {
            // The event names the sets; the status does not. §7.1 lets anyone
            // subscribe, so a status naming the assigned parties answers a
            // topology question one identifier at a time. This stream is
            // local, which is the same split `check_tree` makes.
            tracing::warn!(
                node = SYNCHRONIZER,
                subscriber = %req.subscriber,
                declared = %declared.iter().map(|p| p.0.as_str()).collect::<Vec<_>>().join(","),
                assigned = %assigned.iter().map(|p| p.0.as_str()).collect::<Vec<_>>().join(","),
                "refusing a subscription whose declaration disagrees with the map"
            );
            return Err(Status::failed_precondition(format!(
                "subscriber {} declares {} parties and this synchronizer's map assigns it {}",
                req.subscriber,
                declared.len(),
                assigned.len()
            )));
        }
        // Awaits actor registration before returning -> the client's Subscribe
        // call resolves only once it is guaranteed to receive later submits.
        let rx = self.handle.subscribe(req.subscriber).await;
        let stream = ReceiverStream::new(rx).map(Ok::<_, Status>);
        Ok(Response::new(Box::pin(stream)))
    }
}
