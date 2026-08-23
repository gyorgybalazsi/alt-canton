//! The 3c submission service: one tonic server on `--listen`, serving `Submission`.
//!
//! *The service* is that server. *A request* is one in-flight `SubmitCommands`
//! exchange inside it — tonic's own noun. A request is not a process and not a
//! thread: tonic serves it inside a tokio task, and the runtime may move that task
//! between worker threads at any await. The interpreter's lifetime turns on that.

use altcanton_view::ApplyOutcome;
use tokio::sync::broadcast::Receiver;
use tonic::Status;

/// Wait for the apply loop's verdict on one sequence.
///
/// A free function rather than code inside the service, so both failure paths have
/// tests: code inlined into a request method cannot be driven past a channel's
/// capacity from a test.
pub async fn wait_for_outcome(
    rx: &mut Receiver<(u64, ApplyOutcome)>,
    sequence: u64,
) -> Result<ApplyOutcome, Status> {
    use tokio::sync::broadcast::error::RecvError;
    loop {
        match rx.recv().await {
            Ok((seq, outcome)) if seq == sequence => return Ok(outcome),
            Ok(_) => continue,
            // The apply loop stopped, so nothing will ever report this sequence.
            Err(RecvError::Closed) => {
                return Err(Status::aborted(
                    "the apply loop stopped before it reported this submission",
                ))
            }
            // Outcomes were dropped and this sequence may be among them. Reading on
            // would answer with a later message's verdict.
            Err(RecvError::Lagged(n)) => {
                return Err(Status::internal(format!(
                    "the outcome stream lagged past {n} messages; this submission's verdict may be among them"
                )))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::broadcast;

    #[tokio::test]
    async fn returns_the_outcome_for_its_own_sequence_and_ignores_the_rest() {
        let (tx, mut rx) = broadcast::channel(16);
        tx.send((1, ApplyOutcome::Skipped)).unwrap();
        tx.send((2, ApplyOutcome::Rejected("nope".into()))).unwrap();
        tx.send((3, ApplyOutcome::Applied)).unwrap();
        assert_eq!(wait_for_outcome(&mut rx, 3).await.unwrap(), ApplyOutcome::Applied);
    }

    /// The apply loop stops when a store write fails. Nothing will ever report this
    /// sequence, so waiting forever is the one answer that must not happen.
    #[tokio::test]
    async fn a_closed_channel_aborts_rather_than_hanging() {
        let (tx, mut rx) = broadcast::channel::<(u64, ApplyOutcome)>(16);
        drop(tx);
        let err = wait_for_outcome(&mut rx, 1).await.unwrap_err();
        assert_eq!(err.code(), tonic::Code::Aborted);
    }

    /// The sequence being waited for is still in the buffer here. Reading past the
    /// lag would answer with a later message's outcome, which is worse than failing.
    #[tokio::test]
    async fn lagging_past_capacity_fails_rather_than_answering_wrongly() {
        let (tx, mut rx) = broadcast::channel(2);
        for seq in 0..5u64 {
            tx.send((seq, ApplyOutcome::Applied)).unwrap();
        }
        let err = wait_for_outcome(&mut rx, 4).await.unwrap_err();
        assert_eq!(err.code(), tonic::Code::Internal);
    }
}
