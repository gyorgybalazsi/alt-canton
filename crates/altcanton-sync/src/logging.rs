//! The event stream's subscriber: newline-delimited JSON on stderr, written by a
//! background thread, so no node's critical path waits on the reader (issue #62).
//!
//! **Why not write stderr directly.** A synchronous write blocks the task that
//! emits the event while the reader is not draining. The sequencer's ordering
//! actor emits `sequenced` at INFO, the default, so a consumer that stopped
//! reading a pipe stalled global ordering for every participant.
//!
//! **The trade.** Every event is copied into a bounded queue of
//! [`BUFFERED_LINES`] lines, and a thread named `altcanton-log` writes the queue
//! to stderr. When the queue is full the event is **dropped**, never waited on:
//! the stream is lossy under a stalled reader, and the ledger is not. A dropped
//! event is counted, and [`Logging::report_drops`] writes a WARN carrying the
//! running total once the queue has room again, so a gap in the stream is never
//! silent.
//!
//! **Hold the [`Logging`] for the life of `main`.** Dropping it flushes what the
//! queue holds and stops the thread. Its own wait is bounded at about 1.1 s:
//! under a stalled reader it gives up, abandons the queued lines, and
//! tracing-appender prints `Failed to send shutdown signal to logging worker`
//! on **stdout**, where a demo's narration is. An event emitted after the drop
//! is lost, and a process that ends by `std::process::exit` or an abort loses
//! what the queue still holds.
//!
//! **What bypasses the queue can still block.** The worker blocked in a write
//! holds std's stderr lock, so under a stalled reader the `Error: <Debug>` line
//! that `Termination` writes when `main` returns `Err`, and a panic message,
//! wait on the pipe as they did before issue #62. Only the exit waits; no node
//! is running by then.
//!
//! **A write error is not counted.** The worker discards an error from stderr,
//! such as `EPIPE` after the reader closed, so those lines are lost without a
//! report, as they were before.
//!
//! `altcanton-participant` holds an identical copy of this module in its own
//! `logging.rs`, because neither crate may depend on the other.

use std::io::Write;
use std::time::Duration;
use tracing_appender::non_blocking::{ErrorCounter, NonBlockingBuilder, WorkerGuard};
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::EnvFilter;

/// How many lines the queue holds before it drops. The bound is on lines, not
/// bytes: a typical event is a few hundred bytes, so a full queue holds a few
/// MB, and a line carrying a long error string costs that much more.
pub const BUFFERED_LINES: usize = 16_384;

/// How often [`Logging::report_drops`] checks the drop counter.
pub const DROP_REPORT_EVERY: Duration = Duration::from_secs(1);

/// The background writer's guard and its drop counter. Keep it alive until
/// `main` returns.
pub struct Logging {
    _guard: WorkerGuard,
    dropped: ErrorCounter,
}

impl Logging {
    /// Events dropped so far because the queue was full.
    pub fn dropped(&self) -> usize {
        self.dropped.dropped_lines()
    }

    /// Spawns a task that writes `events dropped` at WARN, for `node`, whenever
    /// the drop count has grown since the last report. A report dropped itself
    /// raises the count again, so the next check reports anew: the total reaches
    /// the stream as soon as the queue has room.
    pub fn report_drops(&self, node: impl Into<String>) -> tokio::task::JoinHandle<()> {
        let counter = self.dropped.clone();
        let node = node.into();
        tokio::spawn(async move {
            let mut reported = 0;
            let mut tick = tokio::time::interval(DROP_REPORT_EVERY);
            loop {
                tick.tick().await;
                let total = counter.dropped_lines();
                if total > reported {
                    tracing::warn!(node = %node, dropped_total = total, dropped_since_last = total - reported,
                        "events dropped: the stderr reader fell behind");
                    reported = total;
                }
            }
        })
    }
}

/// The filter every node starts with: `RUST_LOG`, defaulting to INFO, and the
/// SurrealDB client cut to WARN unless `RUST_LOG` names directives.
///
/// The default is INFO, so an unconfigured run reports what each node did as
/// well as what went wrong. A node that says nothing is then a node that did
/// nothing. An unparseable `RUST_LOG` makes `from_env_lossy` print `ignoring
/// ...` and then run at the default, so a typo'd level shows neither events nor
/// a machine-readable reason.
pub fn default_filter() -> EnvFilter {
    let filter = EnvFilter::builder()
        .with_default_directive(LevelFilter::INFO.into())
        .from_env_lossy();
    // The SurrealDB client's own events are about its connection, not the ledger.
    // This cuts its target to WARN, which keeps every warning it raises and drops
    // the rest. Neo4j's client needed the same cut for its pool chatter; `=error`
    // would lose the client's warnings too, so it stays at WARN.
    //
    // Applied only when RUST_LOG carries directives, so the variable stays
    // authoritative. Tested for a non-empty value rather than for presence:
    // `RUST_LOG=` is set but supplies nothing, and `from_env_lossy` then yields the
    // same filter as an unset one. Matching on presence alone would drop this cut
    // for a shell wrapper or a compose file that exports the name empty.
    match std::env::var("RUST_LOG") {
        Ok(directives) if !directives.trim().is_empty() => filter,
        _ => filter.add_directive("surrealdb=warn".parse().expect("a literal directive")),
    }
}

/// The JSON subscriber over `writer`, through the lossy background queue. Tests
/// pass their own writer; [`init`] passes stderr.
pub fn subscriber<W: Write + Send + 'static>(writer: W, filter: EnvFilter)
    -> (impl tracing::Subscriber + Send + Sync + 'static, Logging) {
    let (writer, guard) = NonBlockingBuilder::default()
        .lossy(true)
        .buffered_lines_limit(BUFFERED_LINES)
        .thread_name("altcanton-log")
        .finish(writer);
    let dropped = writer.error_counter();
    let subscriber = tracing_subscriber::fmt()
        .json()
        .with_current_span(true)
        .with_span_list(true)
        .with_writer(writer)
        .with_env_filter(filter)
        .finish();
    (subscriber, Logging { _guard: guard, dropped })
}

/// Installs the process's subscriber on stderr, with [`default_filter`].
///
/// Two lines can still reach stderr without being JSON, and both bypass the
/// queue. A config error, or a synchronizer whose mediator stopped, leaves
/// `main` with an `Err`, and Rust's `Termination` writes `Error: <Debug>`
/// itself, after the returned guard has flushed (see the module header for a
/// stalled reader). And `from_env_lossy`'s `ignoring ...` for an unparseable
/// `RUST_LOG`.
pub fn init() -> Logging {
    // `SubscriberInitExt::init`, as `fmt().init()` was: it also routes the `log`
    // crate's records into this subscriber.
    let (subscriber, logging) = subscriber(std::io::stderr(), default_filter());
    subscriber.init();
    logging
}
