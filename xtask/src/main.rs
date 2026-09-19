//! alt-canton dev tasks, as a `cargo xtask`.
//!
//! Run `cargo xtask` to list the tasks, and `cargo xtask <task>` to run one. The alias lives in
//! `.cargo/config.toml`. Every task runs from the repository root, wherever it is started from.
//! Each task calls its tools directly through xshell, with no shell in between.

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{ExitCode, Output};
use std::thread;
use std::time::Duration;

use xshell::{Shell, cmd};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const NEO4J_IMAGE: &str = "neo4j:5";
const NEO4J_NAME: &str = "altcanton-neo4j";
const NEO4J_AUTH: &str = "neo4j/password";
// Layer 3 gives every participant its own database, so the demo needs two.
const NEO4J_ALICE: &str = "altcanton-neo4j-alice";
const NEO4J_BOB: &str = "altcanton-neo4j-bob";
// The demo serves each browser its own guide from this port.
const GUIDE_PORT: &str = "8474";

// The guest crates, in the order `test-contracts` and `lint` name them. A new guest needs an entry
// here, a `members` entry in the root `Cargo.toml`, and, for a component, a row in `COMPONENTS`.
const GUESTS: &[&str] = &[
    "counter-guest",
    "iou-guest",
    "disclosure-lib",
    "disclosure-guest",
    "probes-guest",
    "token-lib",
    "token-guest",
    "market-guest",
];

// The WASM components `build-contracts` builds: source directory, crate, fixture name.
const COMPONENTS: &[(&str, &str, &str)] = &[
    ("example-contracts/counter", "counter_guest", "counter"),
    ("example-contracts/iou", "iou_guest", "iou"),
    ("adversarial-guests/probes", "probes_guest", "probes"),
    ("example-contracts/disclosure", "disclosure_guest", "disclosure"),
    ("example-contracts/token", "token_guest", "token"),
    ("example-contracts/market", "market_guest", "market"),
];

const TASKS: &[(&str, &str)] = &[
    ("neo4j", "Start a local Neo4j for the demo (browser: http://localhost:7474, login neo4j/password)"),
    ("neo4j-stop", "Stop the local Neo4j started by `neo4j`"),
    ("demo", "Run the demo against an already-running Neo4j (see `neo4j`)"),
    ("demo-up", "One-shot: start Neo4j, wait until it accepts connections, then run the demo"),
    ("demo-layer2", "Run the Layer 2 (WASM execution) demo against an already-running Neo4j with fixtures already built"),
    ("demo-layer2-up", "One-shot: start Neo4j, wait until it accepts connections, build the guest fixtures, then run the Layer 2 demo"),
    ("neo4j-layer3", "Start the two per-participant Neo4j databases for the Layer 3 demo"),
    ("neo4j-layer3-stop", "Stop the two databases started by `neo4j-layer3`"),
    ("demo-layer3", "Run the Layer 3 demo against already-running databases, with the guest fixtures already built"),
    ("demo-layer3-up", "One-shot: start both databases, wait until they accept connections, then run the Layer 3 demo"),
    ("test", "Run the full workspace test suite (needs Docker for the integration tests)"),
    ("test-contracts", "Run the guest crates' own tests on the host target, alone"),
    ("lint", "Clippy over the workspace, the guests at -D warnings, and the Anchor programs"),
    ("build-contracts", "Build the example-contract WASM components and copy them into the execution crate's test fixtures"),
    ("build-program", "Build the ordering program and its test probe with Anchor, and copy both `.so` files into the chain crate's fixtures"),
    ("sabotage", "Re-read the sabotage table in HANDOVER.md, \"Evidence the tests can fail\""),
];

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<()> {
    // `std::fs` resolves against the process directory and xshell against its own, so move both.
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .ok_or("xtask has no parent directory")?;
    std::env::set_current_dir(root)?;
    let sh = Shell::new()?;

    let task = std::env::args().nth(1);
    match task.as_deref() {
        None | Some("help" | "--help" | "-h") => list(),
        Some("neo4j") => neo4j(&sh)?,
        Some("neo4j-stop") => neo4j_stop(&sh),
        Some("demo") => cmd!(sh, "cargo run -p altcanton-ledger --example demo").run()?,
        Some("demo-up") => {
            neo4j(&sh)?;
            println!("Waiting for Neo4j to accept connections...");
            wait_for_neo4j(&sh, &[NEO4J_NAME])?;
            cmd!(sh, "cargo run -p altcanton-ledger --example demo").run()?;
        }
        Some("demo-layer2") => cmd!(sh, "cargo run -p altcanton-execution --example demo").run()?,
        Some("demo-layer2-up") => {
            neo4j(&sh)?;
            println!("Waiting for Neo4j to accept connections...");
            wait_for_neo4j(&sh, &[NEO4J_NAME])?;
            build_contracts(&sh)?;
            cmd!(sh, "cargo run -p altcanton-execution --example demo").run()?;
        }
        Some("neo4j-layer3") => neo4j_layer3(&sh)?,
        Some("neo4j-layer3-stop") => neo4j_layer3_stop(&sh),
        Some("demo-layer3") => {
            cmd!(sh, "cargo run -p altcanton-participant --example demo_layer3").run()?
        }
        Some("demo-layer3-up") => {
            neo4j_layer3(&sh)?;
            println!("Waiting for both Neo4j databases to accept connections...");
            wait_for_neo4j(&sh, &[NEO4J_ALICE, NEO4J_BOB])?;
            build_contracts(&sh)?;
            cmd!(sh, "cargo run -p altcanton-participant --example demo_layer3").run()?;
        }
        Some("test") => cmd!(sh, "cargo test --workspace").run()?,
        Some("test-contracts") => test_contracts(&sh)?,
        Some("lint") => lint(&sh)?,
        Some("build-contracts") => build_contracts(&sh)?,
        Some("build-program") => build_program(&sh)?,
        Some("sabotage") => sabotage(&sh)?,
        Some(other) => {
            list();
            return Err(format!("unknown task: {other}").into());
        }
    }
    Ok(())
}

fn list() {
    println!("Available tasks:");
    for (name, description) in TASKS {
        println!("    {name:<18} # {description}");
    }
}

fn neo4j(sh: &Shell) -> Result<()> {
    let auth = format!("NEO4J_AUTH={NEO4J_AUTH}");
    cmd!(sh, "docker run -d --rm --name {NEO4J_NAME} -p 7474:7474 -p 7687:7687 -e {auth} {NEO4J_IMAGE}")
        .run()?;
    Ok(())
}

// A failed stop is ignored: no container to remove is not an error here.
fn neo4j_stop(sh: &Shell) {
    let _ = cmd!(sh, "docker rm -f {NEO4J_NAME}").run();
}

// Polls each container until cypher-shell answers, 40 tries 3 s apart. It goes on after the last
// try whether or not one answered, and the task's next step then reports the failure.
fn wait_for_neo4j(sh: &Shell, names: &[&str]) -> Result<()> {
    for _ in 0..40 {
        let mut ready = true;
        for name in names {
            let out = cmd!(sh, "docker exec {name} cypher-shell -u neo4j -p password 'RETURN 1'")
                .quiet()
                .ignore_status()
                .output()?;
            ready &= out.status.success();
        }
        if ready {
            println!("ready");
            break;
        }
        thread::sleep(Duration::from_secs(3));
    }
    Ok(())
}

// Starts one Layer 3 database, whose browser loads the demo's guide for `party`.
fn start_participant_db(sh: &Shell, name: &str, party: &str, browser_port: u16, bolt_port: u16) -> Result<()> {
    let guide = format!("http://localhost:{GUIDE_PORT}");
    let browser = format!("{browser_port}:7474");
    let bolt = format!("{bolt_port}:7687");
    let auth = format!("NEO4J_AUTH={NEO4J_AUTH}");
    let connect = format!("NEO4J_browser_post__connect__cmd=style {guide}/demo.grass; play {guide}/{party}.html");
    let whitelist = format!("NEO4J_browser_remote__content__hostname__whitelist={guide}");
    cmd!(sh, "docker run -d --rm --name {name} -p {browser} -p {bolt} -e {auth} -e {connect} -e {whitelist} {NEO4J_IMAGE}")
        .run()?;
    Ok(())
}

// Restart these for a clean run: bootstrap() never clears data, and a Created node written before
// the template_module/template_name split fails to read.
// alice: browser http://localhost:7474, bolt neo4j://localhost:7687
// bob:   browser http://localhost:7475, bolt neo4j://localhost:7688
// Stop `neo4j` first — alice reuses its ports.
fn neo4j_layer3(sh: &Shell) -> Result<()> {
    start_participant_db(sh, NEO4J_ALICE, "alice", 7474, 7687)?;
    start_participant_db(sh, NEO4J_BOB, "bob", 7475, 7688)
}

fn neo4j_layer3_stop(sh: &Shell) {
    let _ = cmd!(sh, "docker rm -f {NEO4J_ALICE}").run();
    let _ = cmd!(sh, "docker rm -f {NEO4J_BOB}").run();
}

fn guest_flags() -> Vec<&'static str> {
    GUESTS.iter().flat_map(|g| ["-p", g]).collect()
}

// The guests are root workspace members, so `cargo test --workspace` runs these tests too. Each one
// pins the code refs the host registers. `token-lib` and `disclosure-lib` are plain libraries
// rather than components, and they are where their packages' templates live; `token` and `market`
// are the components that cross the package boundary, and `disclosure` is the component the
// Layer 3 demo drives.
fn test_contracts(sh: &Shell) -> Result<()> {
    let guests = guest_flags();
    cmd!(sh, "cargo test {guests...}").run()?;
    Ok(())
}

// The workspace line reaches the eight guest crates, but it cannot carry `-D warnings`: seven
// warnings stand there on purpose, and the `altcanton-sync` clippy note in CLAUDE.md counts them.
// The second line holds the guests to `-D warnings`, so this task fails on a new guest warning.
// Three unused imports once shipped from a guest when no lint line reached the guests, and
// `cargo clippy` exits 0 on warnings. `--no-deps` keeps the flag off `altcanton-contract`, which the
// guests depend on and which the workspace line already lints.
// The third line lints the Anchor programs. They are a workspace of their own, so the first line
// never reaches them.
fn lint(sh: &Shell) -> Result<()> {
    let guests = guest_flags();
    cmd!(sh, "cargo clippy --workspace --all-targets").run()?;
    cmd!(sh, "cargo clippy --no-deps {guests...} --all-targets -- -D warnings").run()?;
    cmd!(sh, "cargo clippy --manifest-path solana-programs/ordering/Cargo.toml --workspace --all-targets -- -D warnings")
        .run()?;
    Ok(())
}

// The guests are root workspace members, so each build lands in the root `target/`.
fn build_contracts(sh: &Shell) -> Result<()> {
    cmd!(sh, "rustup target add wasm32-wasip1").run()?;
    let fixtures = "crates/altcanton-execution/tests/fixtures";
    sh.create_dir(fixtures)?;
    for (dir, krate, fixture) in COMPONENTS {
        {
            let _dir = sh.push_dir(dir);
            cmd!(sh, "cargo component build --release").run()?;
        }
        sh.copy_file(
            format!("target/wasm32-wasip1/release/{krate}.wasm"),
            format!("{fixtures}/{fixture}.wasm"),
        )?;
    }
    Ok(())
}

// A task of its own: no other task runs this build, so no second silent fixture rewrite exists,
// and only this one needs avm's anchor-cli 1.2.0, Agave 4.2.2 and platform-tools v1.57. Both `.so`
// files are committed, because the build reproduces byte for byte (measured 2026-09-15).
//
// The PATH prefix is there because avm's `anchor` proxy calls `agave-install`, and a shell without
// Agave's bin directory fails the build. `--ignore-keys` silences a warning about the deploy keypair
// `anchor build` writes to `target/deploy`. Nothing deploys these programs: a test loads the `.so`.
fn build_program(sh: &Shell) -> Result<()> {
    let home = std::env::var("HOME")?;
    let path = std::env::var("PATH")?;
    let path = format!("{home}/.local/share/solana/install/active_release/bin:{path}");
    {
        let _dir = sh.push_dir("solana-programs/ordering");
        cmd!(sh, "anchor build --ignore-keys").env("PATH", path).run()?;
    }
    let fixtures = "crates/altcanton-chain/tests/fixtures";
    sh.create_dir(fixtures)?;
    for so in ["altcanton_ordering", "altcanton_ordering_probe"] {
        sh.copy_file(
            format!("solana-programs/ordering/target/deploy/{so}.so"),
            format!("{fixtures}/{so}.so"),
        )?;
    }
    Ok(())
}

// --- sabotage ------------------------------------------------------------------------------------
//
// Re-reads the sabotage table in HANDOVER.md, "Evidence the tests can fail".
//
// Each sabotage breaks one promise `create_args` or `exercise_args` makes, then reports which tests
// go red in each crate. A cell that reads 0 where the table says otherwise means a test stopped
// guarding what it was written to guard.
//
// Run it whenever you add a test to either crate. **It prints the table's rows as markdown**, so
// replace the whole block between the header row and the blank line after it. Do not edit a cell:
// three hand-taken readings in that section went stale as tests arrived, which is why this exists.
//
// **A 0 must mean "every test passed", never "nothing was measured."** Eight ways it could have lied
// and no longer can:
//
//   1. A sabotage whose pattern matches nothing is a no-op. `sed` exits 0 on no match, so `subst`
//      fails when the file does not change.
//   2. A pattern that drifts onto a `///` line changes the file without sabotaging anything, because
//      both helpers' rustdoc quotes their shapes. `subst` requires a changed line that is code.
//   3. A crate that fails to build prints `did not build` rather than 0, and the probe's own error
//      goes to stderr so the cause is visible rather than guessed at.
//   4. A run that fails without naming a test — an abort, a `process::exit`, a harness error —
//      prints `failed without naming a test`. It is reported even when another target did name one.
//   5. `cargo test` stops at the first failing target, so every run passes `--no-fail-fast`.
//   6. The crates and their test targets are discovered rather than hardcoded, so a helper assertion
//      added anywhere under `crates/` still reaches a cell. A crate whose only helper use is an
//      example gets a cell saying no test names a helper, which is a reading rather than a silence.
//   7. A crate that names a helper through a path that is not a target — `tests/common/mod.rs`, say —
//      would fall through to an unfiltered run of every target in it, reporting unrelated failures as
//      this sabotage's. The task refuses instead, naming the file.
//   8. The task fails when any cell is not a count, so a scripted freshness check can tell an
//      unmeasured row from a measured one without parsing the table.
//
// **The output is deterministic**, so a re-run that differs from the committed table means something
// changed. libtest reports failures in completion order, which varies under parallelism, so the
// names are sorted: unsorted, five runs of one row gave four distinct outputs.
//
// It edits `crates/altcanton-contract/src/lib.rs` in place and restores it with `git checkout`, so
// it refuses to start when that file has uncommitted changes.
//
// The substitutions stay in `sed`, so each sabotage expression keeps its BRE meaning: `(` is
// literal and `.` matches any character. The rest is plain Rust. This task replaced a bash recipe
// in the justfile, and on 2026-09-19 both printed byte-identical tables.
//
// The guest crates are out of scope, though `cargo test -p` reaches them. `helper_crates` and
// `mode_of` both read `crates/`, so no guest reaches a cell. `helper_crates` takes
// the directory name as the package name. Every crate under `crates/` matches; one that did not
// would read `did not build` with cargo's own "package not found" on stderr. Six of the eight
// guests do not match: `example-contracts/counter` is the package `counter-guest`. No guest test
// names a helper today. Adding one means changing both functions, and the search would then
// also match the `//!` mention in `disclosure-lib`.

const SABOTAGE_LIB: &str = "crates/altcanton-contract/src/lib.rs";

const SABOTAGES: &[(&str, &str)] = &[
    (
        "s/make(T::MODULE, T::NAME, tpl.leaves())/make(T::NAME, T::MODULE, tpl.leaves())/",
        "Hand `T::NAME`, `T::MODULE` to the constructor in `create_args`",
    ),
    (
        "s/make(T::MODULE, T::NAME, tpl.leaves())/make(T::MODULE, T::NAME, Vec::new())/",
        "Discard the template's leaves in `create_args`",
    ),
    (
        r"s/^        arg\.leaves(),$/        Vec::new(),/",
        "Discard the choice's leaves in `exercise_args`",
    ),
    (
        "s/^        <C::Tpl as Template>::NAME,$/        <C as Choice>::NAME,/",
        "Pass the choice's own name where `exercise_args` owes the template's",
    ),
    (
        "s/^        <C::Tpl as Template>::MODULE,$/        <C::Tpl as Template>::NAME,/",
        "Pass the template's name where `exercise_args` owes its module",
    ),
];

fn names_helper(file: &Path) -> bool {
    fs::read_to_string(file).is_ok_and(|s| s.contains("create_args") || s.contains("exercise_args"))
}

// The `.rs` files under `dir`, recursively or at its top level only. A missing directory has none.
fn rust_files(dir: &Path, recursive: bool) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else { return files };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if recursive {
                files.extend(rust_files(&path, true));
            }
        } else if path.extension().is_some_and(|e| e == "rs") {
            files.push(path);
        }
    }
    files.sort();
    files
}

fn helper_files(dir: &Path, recursive: bool) -> Vec<PathBuf> {
    rust_files(dir, recursive).into_iter().filter(|f| names_helper(f)).collect()
}

// Every crate under `crates/` whose src/, tests/ or examples/ names a helper, sorted by name.
fn helper_crates() -> Result<Vec<String>> {
    let mut crates = Vec::new();
    for entry in fs::read_dir("crates")? {
        let dir = entry?.path();
        let names = ["src", "tests", "examples"]
            .iter()
            .any(|sub| !helper_files(&dir.join(sub), true).is_empty());
        if names {
            crates.push(dir.file_name().ok_or("unnamed crate directory")?.to_string_lossy().into_owned());
        }
    }
    crates.sort();
    Ok(crates)
}

enum Mode {
    Targets(Vec<String>),
    Whole,
    Untested,
    Unmeasurable,
}

// How to measure one crate, decided once. `tests/common/mod.rs` is not a target, so `targets` looks
// only at the top level of `tests/`.
fn mode_of(krate: &str) -> Mode {
    let dir = Path::new("crates").join(krate);
    let targets: Vec<String> = helper_files(&dir.join("tests"), false)
        .iter()
        .filter_map(|f| f.file_stem().map(|s| s.to_string_lossy().into_owned()))
        .collect();
    if !targets.is_empty() {
        Mode::Targets(targets)
    } else if !helper_files(&dir.join("src"), true).is_empty() {
        Mode::Whole
    } else if !helper_files(&dir.join("examples"), true).is_empty() {
        Mode::Untested
    } else {
        Mode::Unmeasurable
    }
}

// The exit status as bash's `$?` reports it: the code, or 128 plus a killing signal.
fn exit_status(out: &Output) -> i32 {
    use std::os::unix::process::ExitStatusExt;
    out.status.code().or_else(|| out.status.signal().map(|s| 128 + s)).unwrap_or(-1)
}

// cargo writes its errors to stderr and libtest writes results to stdout. The bash recipe this task
// replaced merged the two with `2>&1`. Every check below counts lines, so reading one stream after
// the other gives the same counts.
fn both_streams(out: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
}

// One table cell: a count and the tests that went red, or why the reading is not a count.
fn reds(sh: &Shell, krate: &str, targets: &[String]) -> Result<String> {
    let mut args = vec!["-q".to_owned(), "-p".to_owned(), krate.to_owned(), "--no-fail-fast".to_owned()];
    for t in targets {
        args.extend(["--test".to_owned(), t.clone()]);
    }
    // `cmd!` consumes what it splices, and both runs below splice these arguments.
    let args = &args;
    let probe = cmd!(sh, "cargo test {args...} --no-run").quiet().ignore_status().output()?;
    if !probe.status.success() {
        // Any cargo failure lands here, not only a compile error, so print it rather than name a
        // cause. A lock conflict and a type error must not read the same in the table.
        let text = both_streams(&probe);
        let lines: Vec<&str> = text.lines().collect();
        eprintln!("{}", lines[lines.len().saturating_sub(3)..].join("\n"));
        return Ok("did not build".to_owned());
    }
    let run = cmd!(sh, "cargo test {args...}").quiet().ignore_status().output()?;
    let status = exit_status(&run);
    let text = both_streams(&run);
    let lines: Vec<&str> = text.lines().collect();

    // Sorted, because libtest reports failures in completion order. A `String` sorts by bytes,
    // which is the order `LC_ALL=C sort` gives.
    let mut names: Vec<&str> = lines
        .iter()
        .filter(|l| l.ends_with("FAILED"))
        .map(|l| {
            let l = l.strip_prefix("test ").unwrap_or(l);
            let l = l.strip_prefix("tests::").unwrap_or(l);
            l.strip_suffix(" --- FAILED").or_else(|| l.strip_suffix(" ... FAILED")).unwrap_or(l)
        })
        .collect();
    let n = names.len();
    names.sort_unstable();
    let red = names.iter().map(|name| format!("`{name}`")).collect::<Vec<_>>().join(", ");

    // A target that aborts prints `error: test failed` with no `test result: FAILED` of its own.
    let failed_targets = lines.iter().filter(|l| l.starts_with("error: test failed")).count();
    let reported_targets = lines.iter().filter(|l| l.starts_with("test result: FAILED")).count();
    if failed_targets > reported_targets {
        let others = if red.is_empty() { String::new() } else { format!("; others: {red}") };
        return Ok(format!("a target failed without naming a test (exit {status}){others}"));
    }
    if status != 0 && n == 0 {
        return Ok(format!("failed without naming a test (exit {status})"));
    }
    Ok(if n == 0 { "0".to_owned() } else { format!("{n} red: {red}") })
}

// Prints one markdown row, and returns whether every cell in it is a count.
fn report(sh: &Shell, label: &str, crates: &[String]) -> Result<bool> {
    let mut row = format!("| {label}");
    let mut measured = true;
    for krate in crates {
        let cell = match mode_of(krate) {
            Mode::Untested => "no test names a helper".to_owned(),
            Mode::Whole => reds(sh, krate, &[])?,
            Mode::Targets(targets) => reds(sh, krate, &targets)?,
            Mode::Unmeasurable => unreachable!("sabotage refuses an unmeasurable crate before measuring"),
        };
        // "no test names a helper" is a reading, not a gap in the measurement: nothing guards it.
        if !(cell == "0" || cell.contains("red:") || cell == "no test names a helper") {
            measured = false;
        }
        row.push_str(&format!(" | {cell}"));
    }
    println!("{row} |");
    Ok(measured)
}

fn is_clean(sh: &Shell, cached: bool) -> Result<bool> {
    let lib = SABOTAGE_LIB;
    let out = if cached {
        cmd!(sh, "git diff --cached --quiet -- {lib}")
    } else {
        cmd!(sh, "git diff --quiet -- {lib}")
    }
    .quiet()
    .ignore_status()
    .output()?;
    Ok(out.status.success())
}

// Applies one sed expression to the helper file, and fails unless it changed a line of code.
fn subst(sh: &Shell, expr: &str) -> Result<()> {
    let lib = SABOTAGE_LIB;
    let tmp = format!("{lib}.tmp");
    let out = cmd!(sh, "sed -e {expr} {lib}").quiet().output()?;
    fs::write(&tmp, out.stdout)?;
    fs::rename(&tmp, lib)?;
    if is_clean(sh, false)? {
        return Err(format!("sabotage matched nothing, so nothing was measured: {expr}").into());
    }
    let diff = cmd!(sh, "git diff -U0 -- {lib}").quiet().read()?;
    let code_changed = diff
        .lines()
        .filter(|l| l.starts_with('+') && !l.starts_with("+++"))
        .any(|l| !l[1..].trim_start().starts_with("//"));
    if !code_changed {
        return Err(format!("sabotage only changed comment lines, so nothing was measured: {expr}").into());
    }
    Ok(())
}

// Restores the helper file when `sabotage` returns, by success or by error. A Ctrl-C kills the
// process before this runs, so check `git status` after an interrupted run.
struct Restore<'a>(&'a Shell);

impl Drop for Restore<'_> {
    fn drop(&mut self) {
        let sh = self.0;
        let lib = SABOTAGE_LIB;
        let _ = cmd!(sh, "git checkout -- {lib}").quiet().run();
        let _ = fs::remove_file(format!("{lib}.tmp"));
    }
}

// Each sabotage breaks one promise `create_args` or `exercise_args` makes, then reports which tests
// go red in each crate. It prints the table's rows as markdown: replace the whole block between the
// header row and the blank line after it, and never edit a cell. It fails when any cell is not a
// count. It edits the helper file in place and restores it with `git checkout`, so it refuses to
// start when that file has uncommitted changes.
fn sabotage(sh: &Shell) -> Result<()> {
    let lib = SABOTAGE_LIB;
    if !is_clean(sh, false)? || !is_clean(sh, true)? {
        return Err(format!(
            "refusing to run: {lib} has uncommitted changes, and this task restores it with git checkout"
        )
        .into());
    }
    let crates = helper_crates()?;
    if crates.is_empty() {
        return Err("no crate names a helper; there is nothing to measure".into());
    }
    for krate in &crates {
        if let Mode::Unmeasurable = mode_of(krate) {
            let files = helper_files(&Path::new("crates").join(krate), true)
                .iter()
                .map(|f| f.display().to_string())
                .collect::<Vec<_>>()
                .join(",");
            return Err(format!(
                "crate {krate} names a helper, but not in src/, examples/, or a tests/*.rs target: {files}\n\
                 measuring every target in it would report unrelated failures as this sabotage's"
            )
            .into());
        }
    }

    let header: String = crates.iter().map(|c| format!(" | `{c}`")).collect();
    let sep = "|---".repeat(crates.len());
    println!("| Sabotage{header} |");
    println!("|---{sep}|");

    let _restore = Restore(sh);
    let mut measured = true;
    for (expr, label) in SABOTAGES {
        subst(sh, expr)?;
        measured &= report(sh, label, &crates)?;
        cmd!(sh, "git checkout -- {lib}").quiet().run()?;
    }
    if !measured {
        return Err("at least one cell is not a count, so the table is not a complete reading".into());
    }
    Ok(())
}
