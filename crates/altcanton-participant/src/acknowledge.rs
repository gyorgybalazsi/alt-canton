//! A participant's acknowledgements to a chain domain's relay (issue #128's design, D4 and §5.2,
//! part R3).
//!
//! **Every `--ack-interval-ms` this node tells each chain domain's relay how far it has applied**:
//! `next = applied_seq + 1`, read back from the store, so the acknowledgement never runs ahead of
//! the write that made the watermark durable. It means "I will never need my own leaf of a
//! sequence below `next`". A gRPC domain has no relay and gets none.
//!
//! **An acknowledgement is signed with this node's key on that domain, over the domain's counter**,
//! so a relay of another domain, which this key may also serve, refuses it.
//!
//! **A failure is logged and tried again at the next interval.** Nothing on this node waits on an
//! acknowledgement: a relay that never receives one keeps the batches longer, which costs it disk
//! and nothing else, until its retention period passes.

use altcanton_chain::relay;
use altcanton_proto::relay_proto::relay_client::RelayClient;
use altcanton_proto::relay_proto::AcknowledgeRequest;
use solana_address::Address;
use solana_keypair::Keypair;
use solana_signer::Signer;
use std::future::Future;
use std::time::Duration;
use tonic::transport::Channel;
use tonic::Code;

/// `--ack-interval-ms`'s default: once a minute, as Canton's members acknowledge.
pub const DEFAULT_ACK_INTERVAL: Duration = Duration::from_millis(60_000);

/// `member`'s acknowledgement of `next` on the domain whose counter is `counter`, signed.
pub fn request(keypair: &Keypair, counter: &Address, member: &str, next: u64) -> AcknowledgeRequest {
    AcknowledgeRequest {
        member: member.to_string(),
        next,
        signature: keypair.sign_message(&relay::ack_message(counter, member, next)).as_ref().to_vec(),
    }
}

/// One domain's acknowledgements, for ever. `watermark` reads the domain's durable `applied_seq`,
/// -1 while nothing is applied, which sends nothing.
///
/// **It sends only a `next` above what the relay last said it holds**, so a node that applies
/// nothing between two ticks sends nothing. After a restart it sends once more, which the relay
/// answers with what it already holds.
pub async fn run<W, F>(
    id: String,
    domain: String,
    mut client: RelayClient<Channel>,
    keypair: Keypair,
    counter: Address,
    interval: Duration,
    mut watermark: W,
) where
    W: FnMut() -> F,
    F: Future<Output = Result<i64, String>>,
{
    let mut held = 0u64;
    // Consecutive `PermissionDenied` answers. One is ordinary; many mean this node's id is no
    // member the relay knows, and it then never acknowledges at all.
    let mut refused = 0u32;
    let mut tick = tokio::time::interval(interval);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        let applied = match watermark().await {
            Ok(applied) => applied,
            Err(e) => {
                tracing::warn!(node = %id, %domain, error = %e,
                    "could not read the watermark to acknowledge; trying again at the next interval");
                continue;
            }
        };
        let Ok(applied) = u64::try_from(applied) else { continue };
        let next = applied + 1;
        if next <= held { continue; }
        match client.acknowledge(request(&keypair, &counter, &id, next)).await {
            Ok(answer) => {
                refused = 0;
                held = answer.into_inner().next;
                tracing::debug!(node = %id, %domain, next, held, "relay accepted an acknowledgement");
            }
            // The relay checks the key at `next - 1`. A node whose watermark sits just before its
            // own admission took effect is no member there yet, and passes it as it applies on.
            // **Refused for long, it is misconfigured** (an id the topology does not admit), and it
            // would hold the relay's prune point back for the whole retention period, so it warns
            // at the fifth refusal in a row and every sixtieth after.
            Err(e) if e.code() == Code::PermissionDenied => {
                refused = refused.saturating_add(1);
                if refused == 5 || refused.is_multiple_of(60) {
                    tracing::warn!(node = %id, %domain, next, refused, error = %e,
                        "the relay keeps refusing this node's acknowledgements as from no member; \
                         check that --id is the member id the domain's topology admits");
                } else {
                    tracing::debug!(node = %id, %domain, next, error = %e,
                        "the relay took no acknowledgement from this node as a member yet");
                }
            }
            // The relay has not folded that far yet; it catches up by reading the chain.
            Err(e) if e.code() == Code::FailedPrecondition => {
                tracing::debug!(node = %id, %domain, next, error = %e,
                    "the relay has not folded far enough to take an acknowledgement yet");
            }
            Err(e) => tracing::warn!(node = %id, %domain, next, error = %e,
                "the relay refused an acknowledgement; trying again at the next interval"),
        }
    }
}
