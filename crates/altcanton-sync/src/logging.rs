//! The event stream's subscriber: newline-delimited JSON to a log file, in full,
//! and to stderr from WARN up, each written by a background thread of its own, so
//! no node's critical path waits on a reader or a disk (issues #62 and #363).
//!
//! **The layout is Canton's** (`community/app/src/main/resources/logback.xml`,
//! read 2026-12-08): the whole stream, filtered by `RUST_LOG`, goes to a file
//! (`log/<node>.log` by default, Canton's `log/canton.log`), and stderr carries
//! WARN and above (`--log-level-stderr`, or the `LOG_LEVEL_STDERR` variable,
//! Canton's `LOG_LEVEL_STDOUT`). A line reaches stderr only when `RUST_LOG`
//! passes it too, as Canton's threshold sits on top of its root level.
//!
//! **The file rolls daily by default, gzips each rolled file, and keeps 12**, the
//! values of Canton's rolling mode (`LOG_FILE_ROLLING_PATTERN` `yyyy-MM-dd`, `.gz`,
//! `LOG_FILE_HISTORY` 12). Canton leaves rolling off by default; here it is on, so
//! a long-running node cannot fill its disk with one file. The active file keeps
//! its name, so `tail -f log/<node>.log` follows it, and a rolled file is
//! `<node>.log.<period>.gz`. See [`RollingFile`].
//!
//! **Two more departures from logback.** A period is a UTC day or hour, where
//! logback's `%d{yyyy-MM-dd}` follows the JVM's local zone. And `keep` counts the
//! newest rolled periods present, where `maxHistory` counts periods back in time
//! from now, so after a node was down for a week this keeps 12 files and logback
//! keeps those of the last 12 days.
//!
//! **Why not write synchronously.** A synchronous write blocks the task that
//! emits the event while the reader is not draining. The sequencer's ordering
//! actor emits `sequenced` at INFO, the default, so a consumer that stopped
//! reading a pipe stalled global ordering for every participant (issue #62). A
//! disk is not a pipe, but a full, slow or hung one (a network mount) blocks a
//! write the same way.
//!
//! **The trade.** Every event is copied into two bounded queues of
//! [`BUFFERED_LINES`] lines, one per sink, and two threads named
//! `altcanton-log` and `altcanton-log-file` write them out. When a queue is full
//! the event is **dropped** from that sink, never waited on: both sinks are lossy
//! under a stalled writer, and the ledger is not. Canton never drops a line (its
//! async appender blocks when full); this departs from it, for #62's reason. A
//! dropped event is counted per sink, and [`Logging::report_drops`] writes a WARN
//! carrying the running total once the queue has room again, so a gap in either
//! stream is never silent. A file's drop report reaches stderr too.
//!
//! **Hold the [`Logging`] for the life of `main`.** Dropping it flushes what the
//! queues hold and stops the threads. Each wait is bounded at about 1.1 s: under
//! a stalled writer it gives up, abandons the queued lines, and tracing-appender
//! prints `Failed to send shutdown signal to logging worker` on **stdout**, where a
//! demo's narration is. An event emitted after the drop is lost, and a process
//! that ends by `std::process::exit` or an abort loses what the queues still hold.
//!
//! **What bypasses the queues can still block, and never reaches the file.** The
//! stderr worker blocked in a write holds std's stderr lock, so under a stalled
//! reader the `Error: <Debug>` line that `Termination` writes when `main` returns
//! `Err`, and a panic message, wait on the pipe as they did before issue #62. Only
//! the exit waits; no node is running by then. Neither line is an event, so
//! neither is in the file.
//!
//! **A file write error is counted; a stderr one is not.** A failed write to the
//! file, such as `ENOSPC` on a full disk, loses its line and is reported as
//! [`FILE_ERRORS`], on stderr too. The stderr worker discards its own errors,
//! such as `EPIPE` after the reader closed, so those lines are lost without a
//! report.
//!
//! `altcanton-participant` holds an identical copy of this module in its own
//! `logging.rs`, because neither crate may depend on the other.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tracing_appender::non_blocking::{ErrorCounter, NonBlockingBuilder, WorkerGuard};
use tracing_subscriber::filter::{FilterExt, LevelFilter};
use tracing_subscriber::layer::{Layer, SubscriberExt};
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::EnvFilter;

/// How many lines each queue holds before it drops. The bound is on lines, not
/// bytes: a typical event is a few hundred bytes, so a full queue holds a few
/// MB, and a line carrying a long error string costs that much more.
pub const BUFFERED_LINES: usize = 16_384;

/// How often [`Logging::report_drops`] checks the drop counters.
pub const DROP_REPORT_EVERY: Duration = Duration::from_secs(1);

/// stderr's level when neither `--log-level-stderr` nor `LOG_LEVEL_STDERR` names one.
pub const DEFAULT_STDERR_LEVEL: LevelFilter = LevelFilter::WARN;

/// Rolled files kept by default, Canton's `LOG_FILE_HISTORY`.
pub const DEFAULT_KEEP: usize = 12;

/// The message of the WARN reporting events stderr dropped.
pub const STDERR_DROPS: &str = "events dropped: the stderr reader fell behind";

/// The message of the WARN reporting events the log file dropped.
pub const FILE_DROPS: &str = "events dropped: the log file writer fell behind";

/// The message of the WARN reporting lines the log file failed to write, such
/// as on a full disk.
pub const FILE_ERRORS: &str = "events lost: writing the log file failed";

/// When the log file rolls over to a new one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rolling {
    /// At midnight UTC. The rolled file is named by its day, `YYYY-MM-DD`.
    Daily,
    /// At the top of each UTC hour, named `YYYY-MM-DD-HH`.
    Hourly,
    /// Never: one file grows for as long as the node runs, and across restarts.
    Never,
}

impl Rolling {
    /// The period `at` falls in, as it appears in a rolled file's name. `None`
    /// for [`Rolling::Never`].
    pub fn period(self, at: SystemTime) -> Option<String> {
        let secs = at.duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let (y, m, d) = civil_from_days((secs / 86_400) as i64);
        match self {
            Rolling::Daily => Some(format!("{y:04}-{m:02}-{d:02}")),
            Rolling::Hourly => Some(format!("{y:04}-{m:02}-{d:02}-{:02}", (secs % 86_400) / 3_600)),
            Rolling::Never => None,
        }
    }
}

/// Days since 1970-01-01 to a proleptic Gregorian `(year, month, day)`: Howard
/// Hinnant's `civil_from_days`, so the module needs no calendar crate.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// Where the stream goes and how its file rolls. [`LogOptions::split`] reads it
/// off a node's command line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogOptions {
    /// The active log file (`--log-file`). `None` takes the node's default,
    /// which [`init`] is given.
    pub file: Option<PathBuf>,
    /// `--log-rolling daily|hourly|never`, default daily.
    pub rolling: Rolling,
    /// `--log-keep <n>`: rolled files kept, default 12. 0 keeps every one, as
    /// logback's `maxHistory` 0 does.
    pub keep: usize,
    /// `--log-compress on|off`: gzip each rolled file, default on.
    pub compress: bool,
    /// `--log-level-stderr <level>`, else `LOG_LEVEL_STDERR`, else WARN.
    pub stderr_level: LevelFilter,
}

impl Default for LogOptions {
    fn default() -> Self {
        Self::new()
    }
}

impl LogOptions {
    /// The defaults, writing to the node's default file. Reads no environment:
    /// [`LogOptions::from_env`] is what a process starts from.
    pub fn new() -> Self {
        LogOptions { file: None, rolling: Rolling::Daily, keep: DEFAULT_KEEP, compress: true,
            stderr_level: DEFAULT_STDERR_LEVEL }
    }

    /// The defaults, with stderr's level from `LOG_LEVEL_STDERR` when it is set
    /// and not blank. A demo, which takes no logging flags, starts here.
    pub fn from_env() -> Result<Self, String> {
        Self::with_stderr_env(std::env::var("LOG_LEVEL_STDERR").ok().as_deref())
    }

    /// [`LogOptions::from_env`] with the variable's value given, for tests.
    pub fn with_stderr_env(value: Option<&str>) -> Result<Self, String> {
        let mut opts = LogOptions::new();
        if let Some(v) = value.filter(|v| !v.trim().is_empty()) {
            opts.stderr_level = parse_level("LOG_LEVEL_STDERR", v)?;
        }
        Ok(opts)
    }

    /// Takes the logging flags out of `args` and returns them with every other
    /// argument, in order, for the node's own parser. `LOG_LEVEL_STDERR` sets stderr's level
    /// when the flag does not, and an unparseable value is refused, so a typo
    /// cannot silently hide or flood stderr.
    pub fn split<I: IntoIterator<Item = String>>(args: I) -> Result<(LogOptions, Vec<String>), String> {
        let mut opts = LogOptions::from_env()?;
        let mut stderr_level = None;
        let mut rest = Vec::new();
        let mut it = args.into_iter();
        while let Some(a) = it.next() {
            let mut value = |name: &str| it.next().ok_or_else(|| format!("{name} needs a value"));
            match a.as_str() {
                "--log-file" => {
                    let v = value("--log-file")?;
                    if v.is_empty() { return Err("--log-file must not be empty".into()); }
                    opts.file = Some(PathBuf::from(v));
                }
                "--log-rolling" => opts.rolling = match value("--log-rolling")?.as_str() {
                    "daily" => Rolling::Daily,
                    "hourly" => Rolling::Hourly,
                    "never" => Rolling::Never,
                    other => return Err(format!("--log-rolling takes daily, hourly or never, not {other}")),
                },
                "--log-keep" => {
                    let v = value("--log-keep")?;
                    opts.keep = v.parse().map_err(|_| format!("--log-keep: not a number: {v}"))?;
                }
                "--log-compress" => opts.compress = match value("--log-compress")?.as_str() {
                    "on" => true,
                    "off" => false,
                    other => return Err(format!("--log-compress takes on or off, not {other}")),
                },
                "--log-level-stderr" => stderr_level = Some(parse_level("--log-level-stderr", &value("--log-level-stderr")?)?),
                _ => rest.push(a),
            }
        }
        if let Some(level) = stderr_level {
            opts.stderr_level = level;
        }
        Ok((opts, rest))
    }
}

fn parse_level(name: &str, raw: &str) -> Result<LevelFilter, String> {
    raw.trim().parse()
        .map_err(|_| format!("{name} takes off, error, warn, info, debug or trace, not {raw}"))
}

/// The background writers' guards and their drop counters. Keep it alive until
/// `main` returns.
pub struct Logging {
    _guards: [WorkerGuard; 2],
    stderr_dropped: ErrorCounter,
    file_dropped: ErrorCounter,
    file_errors: Arc<AtomicUsize>,
}

impl Logging {
    /// Events stderr dropped so far because its queue was full.
    pub fn dropped(&self) -> usize {
        self.stderr_dropped.dropped_lines()
    }

    /// Events the log file dropped so far because its queue was full.
    pub fn file_dropped(&self) -> usize {
        self.file_dropped.dropped_lines()
    }

    /// Writes to the log file that failed so far, such as on a full disk. Each
    /// is one event lost.
    pub fn file_errors(&self) -> usize {
        self.file_errors.load(AtomicOrdering::Relaxed)
    }

    /// Spawns a task that writes a report at WARN, for `node`, whenever a
    /// count has grown since its last report: [`STDERR_DROPS`], [`FILE_DROPS`]
    /// or [`FILE_ERRORS`]. A report dropped itself raises the count again, so
    /// the next check reports anew: the total reaches the stream as soon as the
    /// queue has room. While the file stays stalled, its report reaches stderr
    /// once a second, each one counting the lost reports before it.
    pub fn report_drops(&self, node: impl Into<String>) -> tokio::task::JoinHandle<()> {
        let stderr = self.stderr_dropped.clone();
        let file = self.file_dropped.clone();
        let errors = self.file_errors.clone();
        let node = node.into();
        tokio::spawn(async move {
            let (mut stderr_reported, mut file_reported, mut errors_reported) = (0, 0, 0);
            let mut tick = tokio::time::interval(DROP_REPORT_EVERY);
            loop {
                tick.tick().await;
                let total = stderr.dropped_lines();
                if total > stderr_reported {
                    tracing::warn!(node = %node, dropped_total = total, dropped_since_last = total - stderr_reported,
                        "{}", STDERR_DROPS);
                    stderr_reported = total;
                }
                let total = file.dropped_lines();
                if total > file_reported {
                    tracing::warn!(node = %node, dropped_total = total, dropped_since_last = total - file_reported,
                        "{}", FILE_DROPS);
                    file_reported = total;
                }
                let total = errors.load(AtomicOrdering::Relaxed);
                if total > errors_reported {
                    tracing::warn!(node = %node, lost_total = total, lost_since_last = total - errors_reported,
                        "{}", FILE_ERRORS);
                    errors_reported = total;
                }
            }
        })
    }
}

/// The filter every node starts with: `RUST_LOG`, defaulting to INFO, and the
/// SurrealDB client cut to WARN unless `RUST_LOG` names directives. It governs
/// the file; stderr applies it and then its own level.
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

fn queue<W: Write + Send + 'static>(writer: W, thread: &str)
    -> (tracing_appender::non_blocking::NonBlocking, WorkerGuard) {
    NonBlockingBuilder::default()
        .lossy(true)
        .buffered_lines_limit(BUFFERED_LINES)
        .thread_name(thread)
        .finish(writer)
}

/// The JSON subscriber: every event `filter()` passes goes to `file`, and those
/// at `stderr_level` or above to `stderr`, each through its own lossy background
/// queue. `filter` is called once per sink, because a filter belongs to one.
/// Tests pass their own writers; [`init`] passes stderr and a [`RollingFile`].
pub fn subscriber<E, F>(stderr: E, stderr_level: LevelFilter, file: F, filter: impl Fn() -> EnvFilter)
    -> (impl tracing::Subscriber + Send + Sync + 'static, Logging)
where
    E: Write + Send + 'static,
    F: Write + Send + 'static,
{
    let file_errors = Arc::new(AtomicUsize::new(0));
    let (stderr, stderr_guard) = queue(stderr, "altcanton-log");
    let (file, file_guard) = queue(CountErrors { inner: file, errors: file_errors.clone() }, "altcanton-log-file");
    let logging = Logging { stderr_dropped: stderr.error_counter(), file_dropped: file.error_counter(),
        file_errors, _guards: [stderr_guard, file_guard] };
    // Written out twice rather than shared: each layer is typed by the stack below it.
    let subscriber = tracing_subscriber::registry()
        .with(tracing_subscriber::fmt::layer().json().with_current_span(true).with_span_list(true)
            .with_writer(file).with_filter(filter()))
        .with(tracing_subscriber::fmt::layer().json().with_current_span(true).with_span_list(true)
            .with_writer(stderr).with_filter(filter().and(stderr_level)));
    (subscriber, logging)
}

/// The file sink's writer: counts each failed write, which the queue's worker
/// would otherwise discard without a trace. A write is one event's line.
struct CountErrors<W> {
    inner: W,
    errors: Arc<AtomicUsize>,
}

impl<W: Write> Write for CountErrors<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.inner.write(bytes).inspect_err(|_| {
            self.errors.fetch_add(1, AtomicOrdering::Relaxed);
        })
    }
    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// Installs the process's subscriber, with [`default_filter`]: the stream to
/// `opts.file`, or to `default_file` when it names none (a node passes
/// `log/<node>.log`), rolled as `opts` says, and stderr from `opts.stderr_level` up.
/// Creates the file's folder. Fails when the file cannot be opened, so a node
/// that would log nowhere does not start.
///
/// Two lines can still reach stderr without being JSON, and both bypass the
/// queues and the file. A config error, or a synchronizer whose mediator stopped,
/// leaves `main` with an `Err`, and Rust's `Termination` writes `Error: <Debug>`
/// itself, after the returned guard has flushed (see the module header for a
/// stalled reader). And `from_env_lossy`'s `ignoring ...` for an unparseable
/// `RUST_LOG`.
pub fn init(opts: &LogOptions, default_file: impl AsRef<Path>) -> io::Result<Logging> {
    let path = opts.file.as_deref().unwrap_or(default_file.as_ref());
    let file = RollingFile::open(path, opts.rolling, opts.keep, opts.compress)
        .map_err(|e| io::Error::new(e.kind(), format!("log file {}: {e}", path.display())))?;
    // `SubscriberInitExt::init`, as `fmt().init()` was: it also routes the `log`
    // crate's records into this subscriber.
    let (subscriber, logging) = subscriber(io::stderr(), opts.stderr_level, file, default_filter);
    subscriber.init();
    Ok(logging)
}

type Clock = Box<dyn Fn() -> SystemTime + Send>;

/// The log file, rolled by period. Every write first checks the clock: when the
/// period has changed, the active file is renamed `<file>.<old period>`, a fresh
/// one opens under the active name, and a housekeeping thread gzips the rolled
/// file to `<file>.<period>.gz` and deletes the oldest rolled files past `keep`.
///
/// **Only this file's own rolled names are touched:** `<file name>.` followed by
/// a daily or hourly period, and optionally `.gz`. Housekeeping also runs at
/// open, so a rolled file a killed process left uncompressed is finished at the
/// next start; the half-written `.gz.tmp` beside it is overwritten then. A file
/// left from an earlier run is rolled at open when its last write fell in an
/// earlier period.
///
/// **Compression is off the writer's thread**, because gzipping a day's log
/// takes seconds, and the writer stalling would fill the queue and drop events.
/// A `.gz` is written as `.gz.tmp` and renamed, so a crash never leaves a
/// truncated `.gz` under a final name.
///
/// **A failed rename keeps writing to the active file**, and tries again at the
/// next period, so a rolling fault costs rotation, never events.
pub struct RollingFile {
    _lock: File,
    path: PathBuf,
    rolling: Rolling,
    keep: usize,
    compress: bool,
    clock: Clock,
    file: File,
    reopen: fn(&Path) -> io::Result<File>,
    period: Option<String>,
    housekeeping: Arc<Mutex<()>>,
    workers: Vec<std::thread::JoinHandle<()>>,
}

impl RollingFile {
    /// Opens `path` for appending, creating its folder, and rolls a file left in
    /// an earlier period.
    pub fn open(path: impl AsRef<Path>, rolling: Rolling, keep: usize, compress: bool) -> io::Result<Self> {
        Self::open_with_clock(path, rolling, keep, compress, Box::new(SystemTime::now))
    }

    /// [`RollingFile::open`] with a clock of the caller's, for tests.
    pub fn open_with_clock(path: impl AsRef<Path>, rolling: Rolling, keep: usize, compress: bool, clock: Clock)
        -> io::Result<Self> {
        let path = path.as_ref().to_path_buf();
        if path.file_name().is_none() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("log file {} names no file", path.display())));
        }
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            fs::create_dir_all(dir)?;
        }
        // One writer per file. A second process on it would rename the file under
        // the first one's handle at a roll, and housekeeping would then delete
        // what that handle still writes to. The lock is on `<file>.lock`, which
        // stays put across rolls, and the OS releases it when the process ends.
        let lock = OpenOptions::new().create(true).truncate(false).write(true).open(with_suffix(&path, "lock"))?;
        if let Err(e) = lock.try_lock() {
            return Err(match e {
                fs::TryLockError::WouldBlock => io::Error::new(io::ErrorKind::WouldBlock,
                    format!("another process writes the log file {}; give this one its own --log-file", path.display())),
                fs::TryLockError::Error(e) => e,
            });
        }
        let file = append(&path)?;
        // A file holding an earlier run's lines belongs to the period of its last write.
        let meta = file.metadata()?;
        let written = if meta.len() > 0 { meta.modified().unwrap_or_else(|_| clock()) } else { clock() };
        let period = rolling.period(written);
        let mut this = RollingFile { _lock: lock, path, rolling, keep, compress, clock, file, reopen: append, period,
            housekeeping: Arc::new(Mutex::new(())), workers: Vec::new() };
        if !this.roll_if_due() {
            this.housekeep();
        }
        Ok(this)
    }

    /// Replaces how the active file is reopened after a roll. Tests pass one that
    /// fails, to reach the path that renames the file back; a node never calls it.
    pub fn set_reopen(&mut self, reopen: fn(&Path) -> io::Result<File>) {
        self.reopen = reopen;
    }

    /// Waits for every housekeeping run started so far. Tests call it; a node
    /// never needs to, since a run cut short by an exit is finished at the next
    /// open.
    pub fn settle(&mut self) {
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }

    /// Rolls when the clock has left the active file's period. True when it did.
    fn roll_if_due(&mut self) -> bool {
        let now = self.rolling.period((self.clock)());
        if now == self.period {
            return false;
        }
        let Some(old) = self.period.replace(now.clone().expect("only a rolling mode has periods")) else {
            return false;
        };
        let rolled = with_suffix(&self.path, &old);
        // A rolled name already taken means a clock that went back: append to the
        // active file rather than overwrite it. (A second process cannot be the
        // cause: the lock refuses it at open.)
        if rolled.exists() || with_suffix(&rolled, "gz").exists() {
            return false;
        }
        if self.file.flush().is_err() || fs::rename(&self.path, &rolled).is_err() {
            return false;
        }
        match (self.reopen)(&self.path) {
            Ok(file) => self.file = file,
            // Put the file back, so the old handle writes under the active name
            // again and no housekeeping gzips a file still being written.
            Err(_) => {
                let _ = fs::rename(&rolled, &self.path);
                return false;
            }
        }
        self.housekeep();
        true
    }

    fn housekeep(&mut self) {
        let (path, keep, compress, lock) = (self.path.clone(), self.keep, self.compress, self.housekeeping.clone());
        self.workers.retain(|w| !w.is_finished());
        let spawned = std::thread::Builder::new().name("altcanton-log-roll".into()).spawn(move || {
            let _one_at_a_time = lock.lock().unwrap_or_else(|p| p.into_inner());
            let _ = housekeep(&path, keep, compress);
        });
        if let Ok(worker) = spawned {
            self.workers.push(worker);
        }
    }
}

impl Write for RollingFile {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.roll_if_due();
        self.file.write(bytes)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

fn append(path: &Path) -> io::Result<File> {
    OpenOptions::new().create(true).append(true).open(path)
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name: OsString = path.file_name().expect("checked at open").to_os_string();
    name.push(".");
    name.push(suffix);
    path.with_file_name(name)
}

/// A rolled file's name past `<file name>.`, split into its period and whether
/// it is the `.gz`. `None` for any name this module did not write.
fn rolled_period(rest: &str) -> Option<(&str, bool)> {
    let (period, gz) = match rest.strip_suffix(".gz") {
        Some(period) => (period, true),
        None => (rest, false),
    };
    let shape = |s: &str| s.bytes().enumerate().all(|(i, b)| match i {
        4 | 7 | 10 => b == b'-',
        _ => b.is_ascii_digit(),
    });
    ((period.len() == 10 || period.len() == 13) && shape(period)).then_some((period, gz))
}

/// Gzips every rolled file not yet gzipped, then deletes the oldest periods past
/// `keep`. Runs under the housekeeping lock, so two runs never race.
fn housekeep(path: &Path, keep: usize, compress: bool) -> io::Result<()> {
    let dir = match path.parent() {
        Some(d) if !d.as_os_str().is_empty() => d.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let prefix = format!("{}.", path.file_name().expect("checked at open").to_string_lossy());
    let names = || -> io::Result<Vec<String>> {
        Ok(fs::read_dir(&dir)?.filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter(|n| n.starts_with(&prefix)).collect())
    };
    let mut periods: Vec<String> = Vec::new();
    for name in names()? {
        let Some((period, gz)) = rolled_period(&name[prefix.len()..]) else { continue };
        // A failed gzip, likeliest on a full disk, leaves the plain file for the
        // next run and must not stop the retention below, which frees space.
        if !gz && compress && gzip(&dir.join(&name)).is_err() {
            let _ = fs::remove_file(dir.join(format!("{name}.gz.tmp")));
        }
        periods.push(period.to_string());
    }
    periods.sort();
    periods.dedup();
    if keep > 0 && periods.len() > keep {
        for period in &periods[..periods.len() - keep] {
            let rolled = dir.join(format!("{prefix}{period}"));
            let _ = fs::remove_file(with_suffix(&rolled, "gz.tmp"));
            let _ = fs::remove_file(with_suffix(&rolled, "gz"));
            let _ = fs::remove_file(rolled);
        }
    }
    Ok(())
}

/// `<rolled>` to `<rolled>.gz`, through `<rolled>.gz.tmp`, then deletes `<rolled>`.
fn gzip(rolled: &Path) -> io::Result<()> {
    let gz = with_suffix(rolled, "gz");
    let tmp = with_suffix(&gz, "tmp");
    let mut encoder = flate2::write::GzEncoder::new(File::create(&tmp)?, flate2::Compression::default());
    io::copy(&mut File::open(rolled)?, &mut encoder)?;
    encoder.finish()?.sync_all()?;
    fs::rename(&tmp, &gz)?;
    fs::remove_file(rolled)
}
