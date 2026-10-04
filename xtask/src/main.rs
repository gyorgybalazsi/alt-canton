//! alt-canton dev tasks, as a `cargo xtask`.
//!
//! Run `cargo xtask` to list the tasks, and `cargo xtask <task>` to run one. The alias lives in
//! `.cargo/config.toml`. Every task runs from the repository root, wherever it is started from.
//! Each task calls its tools directly through xshell, with no shell in between.

use std::error::Error;
use std::io::{BufRead, BufReader};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, ExitCode, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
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

// The Layer 3 demo's four published ports. **They deliberately avoid Neo4j's defaults**, 7474 and
// 7687, which the `neo4j` task above and any local Neo4j — a Desktop instance, say — already use.
// `refuse_shadowed_ports` explains why sharing them fails silently rather than loudly.
const BROWSER_ALICE: u16 = 7574;
const BROWSER_BOB: u16 = 7575;
const BOLT_ALICE: u16 = 7787;
const BOLT_BOB: u16 = 7788;

// The demo's chain. It mirrors `neo4j-layer3`: one task starts it, one stops it, and
// `demo-layer3-up solana` calls the first. The ledger goes under the system temporary
// directory, so `validator-stop` can delete it by name.
const VALIDATOR_LEDGER: &str = "altcanton-demo-ledger";
const VALIDATOR_RPC_PORT: &str = "8899";

// The ordering program's address, which `validator` preloads the program at.
//
// **A fourth copy, deliberately, and one test now covers all four.** Depending on
// `altcanton-chain` for this single `&str` takes xtask's dependency tree from 3 crates to 692,
// and `cargo xtask` builds itself before it runs — so every dev task would wait for
// `solana-client` and `tonic` to relink after any edit below them.
// `the_four_copies_of_the_program_address_agree` reads this file, so the copy cannot drift.
const ORDERING_PROGRAM_ID: &str = "3NSz6X49CBjTFPvY7fudNKBQ8X1t2mqQHCYQWQJokTS3";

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
    ("neo4j-layer3", "Start the Layer 3 demo's two databases (browsers: 7574 alice, 7575 bob)"),
    ("neo4j-layer3-stop", "Stop the two databases started by `neo4j-layer3`"),
    ("demo-layer3", "Run the Layer 3 demo against already-running databases, with the guest fixtures already built"),
    ("demo-layer3-up", "One-shot: start both databases, wait until they accept connections, then run the Layer 3 demo. Takes the ordering, grpc or solana, defaulting to grpc"),
    ("demo-multidomain-up", "One-shot: start the databases, then run piece 2a's demo: one participant, two synchronizers. Takes the ordering, grpc or solana, defaulting to grpc"),
    ("topology", "Order one topology transaction through a running synchronizer: `topology <url> add|remove member <id> [<key>]`, `... hosting <party> <participant>` or `... party-key <party> <key>`, each with a `--sign <keypair>` per consenting key"),
    ("party", "An external party's wallet (piece 5-3): `party keygen <file>`, `party id <name> <file>`, `party register <synchronizer-url> <name> <file> <participant> <participant-keypair>`, or `party submit <participant-url> <file> <name> --create <module>:<template> [field=value]...` (or `--exercise <contract-id> <choice> [field=value]...`), or `party reassign <participant-url> <file> <name> <contract-id> <target-domain>`"),
    ("validator", "Start a local solana-test-validator for the Solana ordering demo (RPC: http://127.0.0.1:8899)"),
    ("validator-stop", "Stop the validator started by `validator` and delete its ledger"),
    ("test", "Run the full workspace test suite (needs Docker for the integration tests)"),
    ("test-contracts", "Run the guest crates' own tests on the host target, alone"),
    ("lint", "Clippy over the workspace, the guests at -D warnings, and the Anchor programs"),
    ("build-contracts", "Build the example-contract WASM components and copy them into the execution crate's test fixtures"),
    ("build-explorer", "Build the ledger explorer's browser UI to WASM with wasm-bindgen, into explorer-ui/dist"),
    ("explorer-up", "One-shot: install wasm-bindgen if needed, build the explorer, start the Layer 3 demo and the explorer against alice, and clean everything up on Ctrl-C. Takes the ordering, grpc or solana, defaulting to grpc"),
    ("explorer-down", "Stop what `explorer-up` started, for when it could not clean up itself"),
    ("explorer", "Run the ledger explorer's bridge against a running participant: `explorer --node <id> --store-uri <uri> --participant <url> [--store-pass <pw>] [--component <package>=<path>]...`"),
    ("build-program", "Build the ordering program and its test probe with Anchor, and copy both `.so` files into the chain crate's fixtures"),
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
            // `cargo xtask demo-layer3-up` runs the gRPC demo, and `... solana` runs it on the
            // chain. The argument defaults to `grpc`, so the command that worked before this
            // branch still works.
            let ordering = std::env::args().nth(2).unwrap_or_else(|| "grpc".to_string());
            if ordering != "grpc" && ordering != "solana" {
                return Err(format!("demo-layer3-up takes grpc or solana, not {ordering}").into());
            }
            neo4j_layer3(&sh)?;
            println!("Waiting for both Neo4j databases to accept connections...");
            wait_for_neo4j(&sh, &[NEO4J_ALICE, NEO4J_BOB])?;
            if ordering == "solana" {
                validator(&sh)?;
            }
            build_contracts(&sh)?;
            cmd!(sh, "cargo run -p altcanton-participant --example demo_layer3 -- --ordering {ordering}")
                .run()?;
        }
        Some("demo-multidomain-up") => {
            // Piece 2a's demo: two in-process synchronizers, or with `solana` two counters on one
            // validator. It uses alice's database, which `neo4j-layer3` recreates fresh, because
            // a store written before 2a is refused.
            let ordering = std::env::args().nth(2).unwrap_or_else(|| "grpc".to_string());
            if ordering != "grpc" && ordering != "solana" {
                return Err(format!("demo-multidomain-up takes grpc or solana, not {ordering}").into());
            }
            neo4j_layer3(&sh)?;
            println!("Waiting for both Neo4j databases to accept connections...");
            wait_for_neo4j(&sh, &[NEO4J_ALICE, NEO4J_BOB])?;
            if ordering == "solana" {
                validator(&sh)?;
            }
            build_contracts(&sh)?;
            cmd!(sh, "cargo run -p altcanton-participant --example demo_multidomain -- --ordering {ordering}")
                .run()?;
        }
        Some("topology") => {
            // Piece 3, T6. Every argument after the task goes to the admin client as is.
            let rest: Vec<String> = std::env::args().skip(2).collect();
            cmd!(sh, "cargo run -q -p altcanton-sync --bin altcanton-topology -- {rest...}").run()?;
        }
        Some("party") => party(&sh)?,
        Some("validator") => validator(&sh)?,
        Some("validator-stop") => validator_stop(&sh),
        Some("test") => cmd!(sh, "cargo test --workspace").run()?,
        Some("test-contracts") => test_contracts(&sh)?,
        Some("lint") => lint(&sh)?,
        Some("build-contracts") => build_contracts(&sh)?,
        Some("build-program") => build_program(&sh)?,
        Some("build-explorer") => build_explorer(&sh)?,
        Some("explorer-up") => {
            let ordering = std::env::args().nth(2).unwrap_or_else(|| "grpc".to_string());
            if ordering != "grpc" && ordering != "solana" {
                return Err(format!("explorer-up takes grpc or solana, not {ordering}").into());
            }
            explorer_up(&sh, &ordering)?;
        }
        Some("explorer-down") => explorer_down(&sh),
        Some("explorer") => {
            let rest: Vec<String> = std::env::args().skip(2).collect();
            cmd!(sh, "cargo run -q -p altcanton-explorer -- {rest...}").run()?;
        }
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

// Names every process that listens on loopback alone, given one `lsof` listing.
//
// **A loopback-only bind is the whole fault.** Docker publishes on the wildcard address and a
// local app such as Neo4j Desktop binds `127.0.0.1`. The two are different addresses, so both
// binds succeed and neither call errors. A client then dials `127.0.0.1`, the kernel prefers the
// more specific bind, and the connection reaches the app rather than the container. Measured
// 2026-09-20: `com.docke` held `*:7787` while `java` held `127.0.0.1:7687`.
//
// A wildcard listener is left alone. Docker cannot bind over it, so `docker run` refuses and
// names the port itself.
//
// **This matches on the address, never on the process name.** `lsof` truncates COMMAND to nine
// characters, so Docker reads as `com.docke`, and any name test would be guessing at that width.
//
// **It is split out from the command so a test can drive it**, because no test can arrange for a
// real listener. `lsof` prints one header line and then one line per socket, so a process on
// both stacks appears twice; the pid deduplicates it.
fn loopback_listeners(listing: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for line in listing.lines().skip(1) {
        let mut fields = line.split_whitespace();
        let (Some(command), Some(pid)) = (fields.next(), fields.next()) else {
            continue;
        };
        // `fields` has already yielded COMMAND and PID, so this scans the columns after them.
        if !fields.any(binds_loopback) {
            continue;
        }
        let who = format!("{command}, pid {pid}");
        if !found.contains(&who) {
            found.push(who);
        }
    }
    found
}

// True for an `lsof` address field bound to loopback: `127.0.0.1:7687`, `[::1]:7687` or
// `localhost:7687`. A wildcard bind reads `*:7687`, and every other column either holds no colon
// or no digits after one.
fn binds_loopback(field: &str) -> bool {
    let Some((host, port)) = field.rsplit_once(':') else {
        return false;
    };
    if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    host.starts_with("127.") || host == "[::1]" || host == "localhost"
}

// Stops before `docker run` when a loopback-only listener already holds one of these ports.
fn refuse_shadowed_ports(sh: &Shell, ports: &[u16]) -> Result<()> {
    let mut held = Vec::new();
    for port in ports {
        let spec = format!("-iTCP:{port}");
        let Ok(out) = cmd!(sh, "lsof -nP {spec} -sTCP:LISTEN").quiet().ignore_status().output()
        else {
            return Ok(());
        };
        for who in loopback_listeners(&String::from_utf8_lossy(&out.stdout)) {
            held.push(format!("    port {port} is held by {who}"));
        }
    }
    if held.is_empty() {
        return Ok(());
    }
    Err(format!(
        "another process already listens on a port this task publishes:\n{}\n\
         Docker would bind it too, on the wildcard address, and neither bind would fail. A client\n\
         dialling 127.0.0.1 then reaches that process rather than the container, and the demo dies\n\
         with its password. Stop it and run this again.",
        held.join("\n")
    )
    .into())
}

fn neo4j(sh: &Shell) -> Result<()> {
    refuse_shadowed_ports(sh, &[7474, 7687])?;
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
// alice: browser http://localhost:7574, bolt neo4j://localhost:7787
// bob:   browser http://localhost:7575, bolt neo4j://localhost:7788
// These no longer collide with `neo4j`, so the two tasks can run at once.
fn neo4j_layer3(sh: &Shell) -> Result<()> {
    refuse_shadowed_ports(sh, &[BROWSER_ALICE, BROWSER_BOB, BOLT_ALICE, BOLT_BOB])?;
    start_participant_db(sh, NEO4J_ALICE, "alice", BROWSER_ALICE, BOLT_ALICE)?;
    start_participant_db(sh, NEO4J_BOB, "bob", BROWSER_BOB, BOLT_BOB)
}

fn neo4j_layer3_stop(sh: &Shell) {
    let _ = cmd!(sh, "docker rm -f {NEO4J_ALICE}").run();
    let _ = cmd!(sh, "docker rm -f {NEO4J_BOB}").run();
}

// **`--reset` and a named ledger.** The demo starts from sequence 0 every run, and the relay
// key it generates is fresh anyway, so a stale ledger would only cost disk. The program is
// preloaded at its constant address, exactly as the validator group does it, so nothing deploys
// and no deploy keypair exists.
//
// It runs in the background and this task does not wait for it. **The demo waits instead**, in
// `wait_for_chain`. `xtask` depends on `xshell` and nothing else: it has no tokio and no HTTP
// client, and `RpcClient` is async, so a poll here would cost this task a runtime. The demo
// already has both, and it is the consumer that must not race. **The cost is that this task
// returns before the chain is up**, so the two `println!`s below say so.
//
// **`std::process::Command`, not xshell.** `xshell` 0.2.7's `Cmd` offers `run`, `output`,
// `ignore_status` and `quiet`, and every one of them waits for the child. This task must not
// wait, so it spawns the process itself. It needs no watchdog either, because `validator-stop`
// is what stops it; `altcanton_chain::testing::start` spawns a watchdog only because a test
// binary cannot kill a process it never drops.
#[allow(clippy::zombie_processes)]
/// Piece 5-3, K5: the wallet. `register` orders the party's key and then its hosting, the
/// party's key consenting to both and the participant's key to the hosting. The key comes first,
/// because a party key cannot follow a hosting. Every other form goes to the wallet as is.
fn party(sh: &Shell) -> Result<()> {
    let rest: Vec<String> = std::env::args().skip(2).collect();
    let wallet = |args: &[&str]| cmd!(sh, "cargo run -q -p altcanton-participant --bin altcanton-wallet -- {args...}");
    match rest.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["register", url, name, file, participant, participant_key] => {
            let key = wallet(&["pubkey", file]).read()?;
            let id = wallet(&["id", name, file]).read()?;
            let topology = |args: &[&str]| cmd!(sh, "cargo run -q -p altcanton-sync --bin altcanton-topology -- {args...}").run();
            topology(&[url, "add", "party-key", &id, &key, "--sign", file])?;
            topology(&[url, "add", "hosting", &id, participant, "--sign", participant_key, "--sign", file])?;
            println!("{id} is hosted on {participant}, and only its own key can submit for it");
        }
        args => wallet(args).run()?,
    }
    Ok(())
}

fn validator(_sh: &Shell) -> Result<()> {
    let ledger = std::env::temp_dir().join(VALIDATOR_LEDGER);
    let log = ledger.with_extension("log");
    let so = "crates/altcanton-chain/tests/fixtures/altcanton_ordering.so";
    std::process::Command::new("solana-test-validator")
        .args(["--reset", "--quiet", "--ledger"])
        .arg(&ledger)
        .args(["--bind-address", "127.0.0.1", "--rpc-port", VALIDATOR_RPC_PORT,
               "--ticks-per-slot", "8", "--bpf-program",
               ORDERING_PROGRAM_ID, so])
                // **Not `/dev/null`.** This task does not wait, so a start that fails at once — the RPC
        // port already bound by a validator nothing stopped — would otherwise leave no trace, and
        // the demo would report a 60 s timeout minutes later with no cause. The log sits beside
        // the ledger, and `validator-stop` removes both. `testing.rs::tail` does the same for the
        // test harness. Found by a code review, 2026-09-20.
        .stdin(std::process::Stdio::null())
        .stdout(std::fs::File::create(&log)?)
        .stderr(std::fs::File::create(&log)?)
        .spawn()?;
    println!("solana-test-validator starting on http://127.0.0.1:{VALIDATOR_RPC_PORT}");
    println!("Its ledger is {}; `cargo xtask validator-stop` removes both.", ledger.display());
    Ok(())
}

// A failed stop is ignored: no validator to kill is not an error here. The pattern matches the
// ledger path, which is what makes it this demo's validator rather than any other.
fn validator_stop(sh: &Shell) {
    let _ = cmd!(sh, "pkill -f {VALIDATOR_LEDGER}").run();
    let ledger = std::env::temp_dir().join(VALIDATOR_LEDGER);
    let _ = std::fs::remove_file(ledger.with_extension("log"));
    let _ = std::fs::remove_dir_all(ledger);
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
    cmd!(sh, "cargo clippy --manifest-path explorer-ui/Cargo.toml --all-targets -- -D warnings").run()?;
    Ok(())
}

// The explorer's UI is a workspace of its own, so Dioxus resolves from `explorer-ui/Cargo.lock`
// and never moves the root lock the guests build from. `wasm-bindgen` must be exactly the version
// that lock pins, because the CLI and the crate share an unversioned ABI; the task checks it
// rather than let a mismatch fail at page load.
fn build_explorer(sh: &Shell) -> Result<()> {
    cmd!(sh, "rustup target add wasm32-unknown-unknown").run()?;
    let (pinned, installed) = wasm_bindgen_versions(sh)?;
    if !installed.contains(&pinned) {
        return Err(format!("wasm-bindgen {pinned} is needed, and the PATH has {:?}: run `cargo install \
            wasm-bindgen-cli --version {pinned} --locked`", installed.trim()).into());
    }
    {
        let _dir = sh.push_dir("explorer-ui");
        cmd!(sh, "cargo build --release --target wasm32-unknown-unknown").run()?;
        cmd!(sh, "wasm-bindgen --target web --no-typescript --out-dir dist
            target/wasm32-unknown-unknown/release/altcanton-explorer-ui.wasm").run()?;
        sh.copy_file("index.html", "dist/index.html")?;
    }
    println!("Built explorer-ui/dist. Serve it with `cargo xtask explorer ...`.");
    Ok(())
}

// The version `explorer-ui/Cargo.lock` pins, and what `wasm-bindgen --version` prints, empty when
// the PATH has none.
fn wasm_bindgen_versions(sh: &Shell) -> Result<(String, String)> {
    let lock = sh.read_file("explorer-ui/Cargo.lock")?;
    let pinned = lock.split("[[package]]")
        .find(|p| p.contains("\nname = \"wasm-bindgen\"\n"))
        .and_then(|p| p.lines().find_map(|l| l.strip_prefix("version = \"")))
        .map(|v| v.trim_end_matches('"').to_string())
        .ok_or("explorer-ui/Cargo.lock pins no wasm-bindgen")?;
    let installed = cmd!(sh, "wasm-bindgen --version").quiet().ignore_status().read().unwrap_or_default();
    Ok((pinned, installed))
}

// Set by the Ctrl-C handler `explorer_up` installs, and read by its wait loop.
static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn on_stop(_: libc::c_int) {
    STOP.store(true, Ordering::SeqCst);
}

// The two binaries `explorer_up` runs. **It runs them directly, never through `cargo run`**: a kill
// reaches the process it names, and cargo would leave its child running.
const DEMO_BIN: &str = "target/debug/examples/demo_layer3";
const EXPLORER_BIN: &str = "target/debug/altcanton-explorer";
// Where the two processes' stderr goes: the JSON events, which would bury the narration.
const EXPLORER_LOGS: &str = "target/explorer-up";

// The explorer against the Layer 3 demo, in one task: set up, build, run, and clean up.
//
// **Ctrl-C stops everything this started, and only Ctrl-C or a child's exit ends it.** The task
// catches SIGINT and SIGTERM itself, and starts both children in a process group of their own, so
// the terminal's Ctrl-C reaches this task alone and the cleanup runs in a fixed order: the
// explorer, the demo, the databases, and the validator after a solana run. A task killed outright
// cannot clean up, and `explorer-down` does it instead.
fn explorer_up(sh: &Shell, ordering: &str) -> Result<()> {
    let (pinned, installed) = wasm_bindgen_versions(sh)?;
    if !installed.contains(&pinned) {
        println!("Installing wasm-bindgen-cli {pinned}, which explorer-ui/Cargo.lock pins...");
        cmd!(sh, "cargo install wasm-bindgen-cli --version {pinned} --locked").run()?;
    }
    build_explorer(sh)?;
    neo4j_layer3(sh)?;
    let result = explorer_run(sh, ordering);
    explorer_down(sh);
    result
}

fn explorer_run(sh: &Shell, ordering: &str) -> Result<()> {
    // SAFETY: the handler only stores to an atomic, which is async-signal-safe.
    unsafe {
        libc::signal(libc::SIGINT, on_stop as extern "C" fn(libc::c_int) as libc::sighandler_t);
        libc::signal(libc::SIGTERM, on_stop as extern "C" fn(libc::c_int) as libc::sighandler_t);
    }
    println!("Waiting for both Neo4j databases to accept connections...");
    wait_for_neo4j(sh, &[NEO4J_ALICE, NEO4J_BOB])?;
    if ordering == "solana" {
        validator(sh)?;
    }
    // **No `build-contracts`, unlike `demo-layer3-up`.** The committed fixtures are what the demo
    // and the explorer load, so this task needs no `cargo component` and rewrites no fixture.
    cmd!(sh, "cargo build -p altcanton-participant --example demo_layer3 -p altcanton-explorer").run()?;
    sh.create_dir(EXPLORER_LOGS)?;
    let demo_log = format!("{EXPLORER_LOGS}/demo.log");
    let explorer_log = format!("{EXPLORER_LOGS}/explorer.log");

    let spawn = |bin: &str, args: &[&str], log: &str| -> Result<Child> {
        Ok(Command::new(bin).args(args)
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(std::fs::File::create(log)?)
            .spawn()?)
    };
    // Each child's stdout is echoed by a thread of its own, which hands the main loop every line.
    let echo = |child: &mut Child, tx: mpsc::Sender<String>| {
        let out = child.stdout.take().expect("stdout is piped");
        thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(std::io::Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
    };

    let mut children: Vec<Child> = Vec::new();
    let result = (|| -> Result<()> {
        let (tx, rx) = mpsc::channel();
        children.push(spawn(DEMO_BIN, &["--ordering", ordering], &demo_log)?);
        echo(&mut children[0], tx);
        // The demo prints alice's submission address, then runs its scenario, and asks for a
        // Ctrl-C once it is done. The explorer starts then, so its first read shows the scenario.
        let mut submission = None;
        wait_line(&rx, &mut children, &demo_log, |l| {
            if let Some(url) = l.strip_prefix("alice's submission service: ") {
                submission = Some(url.trim().to_string());
            }
            l.starts_with("Press Ctrl-C to stop")
        })?;
        let Some(submission) = submission else {
            return Err(format!("the demo never printed alice's submission service; see {demo_log}").into());
        };

        let (tx, rx) = mpsc::channel();
        children.push(spawn(EXPLORER_BIN, &["--node", "alice-node",
            "--store-uri", &format!("neo4j://127.0.0.1:{BOLT_ALICE}"), "--store-pass", "password",
            "--participant", &submission,
            "--component", "disclosure=crates/altcanton-execution/tests/fixtures/disclosure.wasm"],
            &explorer_log)?);
        echo(&mut children[1], tx);
        let url = wait_line(&rx, &mut children, &explorer_log, |l| l.starts_with("The explorer is at "))?;
        println!();
        println!("{url}, against alice's participant.");
        println!("Events: {demo_log} and {explorer_log}.");
        println!("Press Ctrl-C to stop the explorer and the demo and remove both databases.");
        while !STOP.load(Ordering::SeqCst) {
            exited(&mut children, &[&demo_log, &explorer_log])?;
            thread::sleep(Duration::from_millis(200));
        }
        println!();
        Ok(())
    })();
    for child in &mut children {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

// Echoes `rx`'s lines until one satisfies `done`, and returns it. It gives up on Ctrl-C, or when a
// child exits, naming the log that says why.
fn wait_line(rx: &mpsc::Receiver<String>, children: &mut [Child], log: &str,
    mut done: impl FnMut(&str) -> bool) -> Result<String> {
    loop {
        if STOP.load(Ordering::SeqCst) {
            return Err("stopped".into());
        }
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(line) => {
                if done(&line) {
                    return Ok(line);
                }
                println!("{line}");
            }
            Err(mpsc::RecvTimeoutError::Timeout) => exited(children, &[log])?,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                exited(children, &[log])?;
                return Err(format!("a process closed its output early; see {log}").into());
            }
        }
    }
}

// An error when any child has exited, since `explorer_up` expects both to run until it stops them.
fn exited(children: &mut [Child], logs: &[&str]) -> Result<()> {
    for child in children.iter_mut() {
        if let Some(status) = child.try_wait()? {
            return Err(format!("a process exited ({status}); see {}", logs.join(" and ")).into());
        }
    }
    Ok(())
}

// Stops the two processes `explorer-up` starts, the demo's databases, and its validator when one
// runs. It matches the binaries' paths, which this task's own command line does not hold.
fn explorer_down(sh: &Shell) {
    let _ = cmd!(sh, "pkill -f {EXPLORER_BIN}").quiet().ignore_status().run();
    let _ = cmd!(sh, "pkill -f {DEMO_BIN}").quiet().ignore_status().run();
    neo4j_layer3_stop(sh);
    validator_stop(sh);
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
//
// `RUSTUP_TOOLCHAIN` is removed because rustup sets it for every process `cargo xtask` starts, and
// anchor-lang-idl 0.1.4's IDL build then runs `cargo` with the literal argument `+{toolchain}`, a
// missing `format!` (`build.rs`, `fn build`). Without it the IDL build reads `rust-toolchain.toml`.
fn build_program(sh: &Shell) -> Result<()> {
    let home = std::env::var("HOME")?;
    let path = std::env::var("PATH")?;
    let path = format!("{home}/.local/share/solana/install/active_release/bin:{path}");
    {
        let _dir = sh.push_dir("solana-programs/ordering");
        cmd!(sh, "anchor build --ignore-keys").env("PATH", path).env_remove("RUSTUP_TOOLCHAIN").run()?;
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

#[cfg(test)]
mod tests {
    use super::loopback_listeners;

    // Captured from `lsof -nP -iTCP:7687 -sTCP:LISTEN` on 2026-09-20, with a Neo4j Desktop
    // instance running. It is the listener that breaks the demo.
    const DESKTOP: &str = "\
COMMAND     PID          USER   FD   TYPE             DEVICE SIZE/OFF NODE NAME
java       9356 gyorgybalazsi  783u  IPv6 0xdff7570450618055      0t0  TCP 127.0.0.1:7687 (LISTEN)";

    // Captured the same day from `lsof -nP -iTCP:7787 -sTCP:LISTEN`, with `docker run -p
    // 7787:7687 neo4j:5` publishing. **`lsof` truncates COMMAND to nine characters**, so the
    // name reads `com.docke`, which is why nothing here matches on the process name.
    const DOCKER: &str = "\
COMMAND     PID          USER   FD   TYPE             DEVICE SIZE/OFF NODE NAME
com.docke 83849 gyorgybalazsi  285u  IPv6 0xb409e91e76661a36      0t0  TCP *:7787 (LISTEN)";

    #[test]
    fn a_loopback_listener_is_named_with_its_pid() {
        assert_eq!(loopback_listeners(DESKTOP), ["java, pid 9356"]);
    }

    #[test]
    fn a_wildcard_listener_is_ignored() {
        assert!(loopback_listeners(DOCKER).is_empty());
    }

    #[test]
    fn a_free_port_names_nobody() {
        assert!(loopback_listeners("").is_empty());
    }

    // A dual-stack process gets one `lsof` line per stack. Reporting it twice would read as two
    // programs fighting over one port.
    #[test]
    fn one_process_on_two_stacks_is_named_once() {
        let both = format!("{DESKTOP}\njava       9356 gyorgybalazsi  784u  IPv4 0x18540ff00fd14e33      0t0  TCP 127.0.0.1:7687 (LISTEN)");
        assert_eq!(loopback_listeners(&both), ["java, pid 9356"]);
    }

    // The IPv6 loopback renders as `[::1]`, not `127.0.0.1`.
    #[test]
    fn the_ipv6_loopback_counts_too() {
        let six = "COMMAND     PID          USER   FD   TYPE             DEVICE SIZE/OFF NODE NAME\nnode       4242 gyorgybalazsi   23u  IPv6 0x0000000000000001      0t0  TCP [::1]:7574 (LISTEN)";
        assert_eq!(loopback_listeners(six), ["node, pid 4242"]);
    }
}
