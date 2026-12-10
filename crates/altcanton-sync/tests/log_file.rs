//! Issue #363: the log file rolls by period, gzips what it rolled, keeps the
//! newest `keep`, and reads its flags off a node's command line.
//!
//! Each test drives a [`RollingFile`] directly, with a clock it moves by hand,
//! in a folder of its own.

use altcanton_sync::logging::{LogOptions, Rolling, RollingFile, DEFAULT_KEEP, DEFAULT_STDERR_LEVEL};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tracing_subscriber::filter::LevelFilter;

/// 2026-12-09T10:00:00Z.
const DEC_9_10H: u64 = 1_796_810_400;
const DAY: u64 = 86_400;

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("altcanton-log-file-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A clock the test sets, in seconds since the epoch.
fn clock(at: u64) -> (Arc<AtomicU64>, Box<dyn Fn() -> SystemTime + Send>) {
    let now = Arc::new(AtomicU64::new(at));
    let read = now.clone();
    (now, Box::new(move || UNIX_EPOCH + Duration::from_secs(read.load(Ordering::SeqCst))))
}

/// The folder's names, but the writer's `.lock`, which every test has.
fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir).unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap()).filter(|n| !n.ends_with(".lock")).collect();
    names.sort();
    names
}

fn gunzip(path: &Path) -> String {
    let mut out = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(path).unwrap()).read_to_string(&mut out).unwrap();
    out
}

#[test]
fn a_period_is_the_utc_day_or_hour() {
    let at = |s: u64| UNIX_EPOCH + Duration::from_secs(s);
    assert_eq!(Rolling::Daily.period(at(DEC_9_10H)).unwrap(), "2026-12-09");
    assert_eq!(Rolling::Hourly.period(at(DEC_9_10H)).unwrap(), "2026-12-09-10");
    assert_eq!(Rolling::Daily.period(at(0)).unwrap(), "1970-01-01");
    // The last second of a leap day, and the first of the next.
    assert_eq!(Rolling::Hourly.period(at(1_709_251_199)).unwrap(), "2024-02-29-23");
    assert_eq!(Rolling::Daily.period(at(1_709_251_200)).unwrap(), "2024-03-01");
    assert_eq!(Rolling::Daily.period(at(951_782_400)).unwrap(), "2000-02-29");
    assert_eq!(Rolling::Never.period(at(DEC_9_10H)), None);
}

/// **A new day rolls the file, and the rolled one is gzipped beside it.** The
/// active file keeps its name and holds only the new day's lines.
#[test]
fn a_new_day_rolls_the_file_and_gzips_the_old_one() {
    let d = dir("daily");
    let path = d.join("node.log");
    let (now, clock) = clock(DEC_9_10H);
    let mut f = RollingFile::open_with_clock(&path, Rolling::Daily, 12, true, clock).unwrap();
    f.write_all(b"{\"day\":9}\n").unwrap();
    now.store(DEC_9_10H + 13 * 3_600 + 59 * 60, Ordering::SeqCst); // 23:59, the same day
    f.write_all(b"{\"day\":9,\"late\":true}\n").unwrap();
    now.store(DEC_9_10H + 14 * 3_600, Ordering::SeqCst); // 00:00 on the 10th
    f.write_all(b"{\"day\":10}\n").unwrap();
    f.settle();

    assert_eq!(names(&d), ["node.log", "node.log.2026-12-09.gz"]);
    assert_eq!(gunzip(&d.join("node.log.2026-12-09.gz")), "{\"day\":9}\n{\"day\":9,\"late\":true}\n");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "{\"day\":10}\n");
    let _ = std::fs::remove_dir_all(&d);
}

/// **Hourly names carry the hour; `off` leaves the rolled file as it is.**
#[test]
fn hourly_rolling_without_compression_keeps_plain_rolled_files() {
    let d = dir("hourly");
    let path = d.join("node.log");
    let (now, clock) = clock(DEC_9_10H);
    let mut f = RollingFile::open_with_clock(&path, Rolling::Hourly, 12, false, clock).unwrap();
    f.write_all(b"ten\n").unwrap();
    now.store(DEC_9_10H + 3_600, Ordering::SeqCst);
    f.write_all(b"eleven\n").unwrap();
    f.settle();
    assert_eq!(names(&d), ["node.log", "node.log.2026-12-09-10"]);
    assert_eq!(std::fs::read_to_string(d.join("node.log.2026-12-09-10")).unwrap(), "ten\n");
    let _ = std::fs::remove_dir_all(&d);
}

/// **`never` never rolls**, however far the clock moves.
#[test]
fn never_keeps_one_file() {
    let d = dir("never");
    let path = d.join("node.log");
    let (now, clock) = clock(DEC_9_10H);
    let mut f = RollingFile::open_with_clock(&path, Rolling::Never, 12, true, clock).unwrap();
    f.write_all(b"a\n").unwrap();
    now.store(DEC_9_10H + 40 * DAY, Ordering::SeqCst);
    f.write_all(b"b\n").unwrap();
    f.settle();
    assert_eq!(names(&d), ["node.log"]);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "a\nb\n");
    let _ = std::fs::remove_dir_all(&d);
}

/// **Only the newest `keep` rolled files stay**, and a file that only shares the
/// prefix is never touched. Fifteen days roll fourteen files at keep 12.
#[test]
fn the_oldest_rolled_files_past_keep_are_deleted() {
    let d = dir("keep");
    let path = d.join("node.log");
    std::fs::write(d.join("node.log.notes"), "mine").unwrap();
    std::fs::write(d.join("other.log.2026-01-01.gz"), "mine").unwrap();
    let (now, clock) = clock(DEC_9_10H);
    let mut f = RollingFile::open_with_clock(&path, Rolling::Daily, 12, true, clock).unwrap();
    let rolled_in = |d: &Path| names(d).into_iter().filter(|n| n.ends_with(".gz") && n.starts_with("node.log."))
        .collect::<Vec<_>>();
    for day in 0..15 {
        now.store(DEC_9_10H + day * DAY, Ordering::SeqCst);
        writeln!(f, "{day}").unwrap();
        f.settle();
        // Checked after every roll, so a prune that deletes one too many shows at
        // the thirteenth, whatever the twelfth left.
        assert_eq!(rolled_in(&d).len(), (day as usize).min(12), "day {day}: {:?}", names(&d));
    }
    let names = names(&d);
    let rolled = rolled_in(&d);
    assert_eq!(rolled.len(), 12, "{names:?}");
    // Day 0 (12-09) and day 1 (12-10) are the two oldest, and go.
    assert_eq!(rolled.first().unwrap().as_str(), "node.log.2026-12-11.gz");
    assert_eq!(rolled.last().unwrap().as_str(), "node.log.2026-12-22.gz");
    assert!(names.contains(&"node.log.notes".to_string()) && names.contains(&"other.log.2026-01-01.gz".to_string()));
    let _ = std::fs::remove_dir_all(&d);
}

/// **keep 0 keeps every rolled file**, as logback's `maxHistory` 0 does.
#[test]
fn keep_zero_deletes_nothing() {
    let d = dir("keep0");
    let path = d.join("node.log");
    let (now, clock) = clock(DEC_9_10H);
    let mut f = RollingFile::open_with_clock(&path, Rolling::Daily, 0, true, clock).unwrap();
    for day in 0..5 {
        now.store(DEC_9_10H + day * DAY, Ordering::SeqCst);
        writeln!(f, "{day}").unwrap();
        f.settle();
    }
    assert_eq!(names(&d).len(), 5, "{:?}", names(&d));
    let _ = std::fs::remove_dir_all(&d);
}

/// **A restart finishes what a killed process left**: a file from an earlier
/// day is rolled at open, a rolled file left uncompressed is gzipped, and a
/// half-written `.gz.tmp` beside it is overwritten from its source.
#[test]
fn opening_rolls_an_old_file_and_finishes_interrupted_compression() {
    let d = dir("restart");
    let path = d.join("node.log");
    std::fs::write(&path, "from the 8th\n").unwrap();
    std::fs::File::options().write(true).open(&path).unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_secs(DEC_9_10H - DAY)).unwrap();
    std::fs::write(d.join("node.log.2026-12-06"), "from the 6th\n").unwrap();
    std::fs::write(d.join("node.log.2026-12-07"), "from the 7th\n").unwrap();
    std::fs::write(d.join("node.log.2026-12-07.gz.tmp"), "truncated").unwrap();

    let (_now, clock) = clock(DEC_9_10H);
    let mut f = RollingFile::open_with_clock(&path, Rolling::Daily, 12, true, clock).unwrap();
    f.write_all(b"from the 9th\n").unwrap();
    f.settle();

    assert_eq!(names(&d), ["node.log", "node.log.2026-12-06.gz", "node.log.2026-12-07.gz", "node.log.2026-12-08.gz"]);
    assert_eq!(gunzip(&d.join("node.log.2026-12-06.gz")), "from the 6th\n");
    assert_eq!(gunzip(&d.join("node.log.2026-12-07.gz")), "from the 7th\n");
    assert_eq!(gunzip(&d.join("node.log.2026-12-08.gz")), "from the 8th\n");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "from the 9th\n");
    let _ = std::fs::remove_dir_all(&d);
}

/// **A file from today is appended to, not rolled**, so a restart within a day
/// keeps one file for the day.
#[test]
fn opening_appends_to_a_file_from_the_same_period() {
    let d = dir("append");
    let path = d.join("node.log");
    std::fs::write(&path, "before the restart\n").unwrap();
    // Left uncompressed by a kill during an earlier run's housekeeping: opening
    // without a roll still finishes it.
    std::fs::write(d.join("node.log.2026-12-07"), "from the 7th\n").unwrap();
    let (_now, clock) = clock(DEC_9_10H);
    // The file's mtime is now, so 2026-12-09 only if the machine's clock says so;
    // set it to the test clock's day.
    std::fs::File::options().write(true).open(&path).unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_secs(DEC_9_10H - 3_600)).unwrap();
    let mut f = RollingFile::open_with_clock(&path, Rolling::Daily, 12, true, clock).unwrap();
    f.write_all(b"after\n").unwrap();
    f.settle();
    assert_eq!(names(&d), ["node.log", "node.log.2026-12-07.gz"]);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "before the restart\nafter\n");
    let _ = std::fs::remove_dir_all(&d);
}

/// **A rolled name already taken is never overwritten.** A clock that went back
/// across a period would otherwise replace that period's file; the lines stay in
/// the active file instead.
#[test]
fn a_taken_rolled_name_is_not_overwritten() {
    let d = dir("taken");
    let path = d.join("node.log");
    std::fs::write(d.join("node.log.2026-12-09.gz"), "an earlier 9th").unwrap();
    let (now, clock) = clock(DEC_9_10H);
    let mut f = RollingFile::open_with_clock(&path, Rolling::Daily, 12, true, clock).unwrap();
    f.write_all(b"9th again\n").unwrap();
    now.store(DEC_9_10H + DAY, Ordering::SeqCst);
    f.write_all(b"10th\n").unwrap();
    f.settle();
    assert_eq!(std::fs::read_to_string(d.join("node.log.2026-12-09.gz")).unwrap(), "an earlier 9th");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "9th again\n10th\n");
    let _ = std::fs::remove_dir_all(&d);
}

/// **Opening creates the file's folder.**
#[test]
fn opening_creates_the_folder() {
    let d = dir("mkdir");
    let path = d.join("a/b/node.log");
    let mut f = RollingFile::open(&path, Rolling::Daily, 12, true).unwrap();
    f.write_all(b"x\n").unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "x\n");
    let _ = std::fs::remove_dir_all(&d);
}

fn split(args: &[&str]) -> Result<(LogOptions, Vec<String>), String> {
    LogOptions::split(args.iter().map(|s| s.to_string()))
}

/// **The flags come out; every other argument stays, in order.**
#[test]
fn split_takes_the_logging_flags_and_leaves_the_rest() {
    let (opts, rest) = split(&["--listen", "x", "--log-file", "/tmp/a.log", "--log-rolling", "hourly",
        "--log-keep", "3", "--mediator", "m", "--log-compress", "off", "--log-level-stderr", "info"]).unwrap();
    assert_eq!(rest, ["--listen", "x", "--mediator", "m"]);
    assert_eq!(opts, LogOptions { file: Some("/tmp/a.log".into()), rolling: Rolling::Hourly, keep: 3,
        compress: false, stderr_level: LevelFilter::INFO });
}

/// **The defaults are Canton's rolling values, on.** Only checked with the
/// variable unset, since tests share the process's environment.
#[test]
fn split_defaults_to_daily_gzip_keep_twelve() {
    let (opts, rest) = split(&["--id", "p1"]).unwrap();
    assert_eq!(rest, ["--id", "p1"]);
    assert_eq!((opts.file, opts.rolling, opts.keep, opts.compress), (None, Rolling::Daily, DEFAULT_KEEP, true));
    assert_eq!(DEFAULT_KEEP, 12);
    if std::env::var_os("LOG_LEVEL_STDERR").is_none() {
        assert_eq!(opts.stderr_level, DEFAULT_STDERR_LEVEL);
        assert_eq!(DEFAULT_STDERR_LEVEL, LevelFilter::WARN);
    }
}

#[test]
fn split_refuses_bad_values() {
    for (args, wanted) in [
        (&["--log-rolling", "weekly"][..], "--log-rolling takes daily, hourly or never"),
        (&["--log-keep", "many"][..], "--log-keep: not a number"),
        (&["--log-compress", "yes"][..], "--log-compress takes on or off"),
        (&["--log-level-stderr", "loud"][..], "--log-level-stderr takes off, error"),
        (&["--log-file", ""][..], "--log-file must not be empty"),
        (&["--log-file"][..], "--log-file needs a value"),
    ] {
        let err = split(args).unwrap_err();
        assert!(err.contains(wanted), "{args:?}: {err}");
    }
}

/// **One process per log file.** A second writer on the same file is refused at
/// open, naming the fix, because at a roll it would rename the file under the
/// first one's handle. The lock goes with the writer.
#[test]
fn a_second_writer_on_one_file_is_refused() {
    let d = dir("lock");
    let path = d.join("node.log");
    let first = RollingFile::open(&path, Rolling::Daily, 12, true).unwrap();
    assert!(d.join("node.log.lock").exists());
    let err = RollingFile::open(&path, Rolling::Daily, 12, true).err().expect("the second writer is refused");
    assert_eq!(err.kind(), std::io::ErrorKind::WouldBlock);
    assert!(err.to_string().contains("give this one its own --log-file"), "{err}");
    drop(first);
    RollingFile::open(&path, Rolling::Daily, 12, true).expect("free again once the first is gone");
    let _ = std::fs::remove_dir_all(&d);
}

/// **A gzip that fails does not stop retention**, which is what frees space on a
/// full disk. The oldest rolled "file" here is a folder, so reading it fails;
/// its half-written `.gz.tmp` is removed, and the prune still runs.
#[test]
fn a_failed_gzip_still_lets_retention_run() {
    let d = dir("gzip-fails");
    let path = d.join("node.log");
    std::fs::create_dir(d.join("node.log.2026-12-01")).unwrap();
    std::fs::write(d.join("node.log.2026-12-05.gz"), "old").unwrap();
    std::fs::write(d.join("node.log.2026-12-06.gz"), "newest").unwrap();
    let (_now, clock) = clock(DEC_9_10H);
    let mut f = RollingFile::open_with_clock(&path, Rolling::Daily, 1, true, clock).unwrap();
    f.settle();
    // 12-01 is pruned too, but a folder survives `remove_file`; 12-05 is gone.
    assert_eq!(names(&d), ["node.log", "node.log.2026-12-01", "node.log.2026-12-06.gz"]);
    let _ = std::fs::remove_dir_all(&d);
}

/// **`LOG_LEVEL_STDERR` reaches a process that takes no logging flags**, such as
/// a demo, through `from_env`; blank means unset, and a typo is refused.
#[test]
fn the_stderr_variable_sets_the_level_without_flags() {
    assert_eq!(LogOptions::with_stderr_env(None).unwrap().stderr_level, LevelFilter::WARN);
    assert_eq!(LogOptions::with_stderr_env(Some(" ")).unwrap().stderr_level, LevelFilter::WARN);
    assert_eq!(LogOptions::with_stderr_env(Some("info")).unwrap().stderr_level, LevelFilter::INFO);
    assert!(LogOptions::with_stderr_env(Some("loud")).unwrap_err().contains("LOG_LEVEL_STDERR takes"));
}

/// **A failed reopen after a roll puts the file back**, so the open handle keeps
/// writing under the active name, and no housekeeping gzips or deletes a file
/// still being written. Rolling resumes at the next period, under that period's
/// name, holding the lines of both.
#[test]
fn a_failed_reopen_after_a_roll_puts_the_file_back() {
    let d = dir("reopen");
    let path = d.join("node.log");
    let (now, clock) = clock(DEC_9_10H);
    let mut f = RollingFile::open_with_clock(&path, Rolling::Daily, 12, true, clock).unwrap();
    f.write_all(b"9th\n").unwrap();
    f.set_reopen(|_| Err(std::io::Error::other("no file descriptors left")));
    now.store(DEC_9_10H + DAY, Ordering::SeqCst);
    f.write_all(b"10th\n").unwrap();
    f.settle();
    assert_eq!(names(&d), ["node.log"], "nothing rolled, nothing left under a rolled name");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "9th\n10th\n");

    f.set_reopen(|p| std::fs::OpenOptions::new().create(true).append(true).open(p));
    now.store(DEC_9_10H + 2 * DAY, Ordering::SeqCst);
    f.write_all(b"11th\n").unwrap();
    f.settle();
    assert_eq!(names(&d), ["node.log", "node.log.2026-12-10.gz"]);
    assert_eq!(gunzip(&d.join("node.log.2026-12-10.gz")), "9th\n10th\n");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "11th\n");
    let _ = std::fs::remove_dir_all(&d);
}
