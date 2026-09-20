//! One `solana-test-validator` per test binary, shared by every test in it.
//!
//! **Each test isolates itself with a fresh relay key.** The counter's address derives from the
//! relay's key, so a new key starts a new sequence at 0 on the same validator.
//!
//! **The validator outlives nothing.** A static is never dropped, so the harness cannot kill the
//! process from Rust. A shell watchdog does it instead: it polls the test binary's pid, and kills
//! the validator and deletes its ledger once the test binary has exited. A Ctrl-C to the whole
//! process group leaves both alive: a background child of `sh -c` ignores SIGINT whatever the
//! shell does, and the `trap` below says so rather than relying on that. The watchdog then stops
//! the validator itself.
//!
//! **It watches the process state, not `kill -0`.** A killed test binary is a zombie until its
//! parent reaps it, and `kill -0` succeeds on a zombie. Measured 2026-09-17: with `kill -0` the
//! watchdog waited over 60 s after a Ctrl-C; reading the state ends the wait at once.
//!
//! **A start is attempted once per binary.** The cell holds the failure too, so every test reports
//! the first start's cause instead of starting another validator over the same ledger and ports.

#![allow(dead_code)]

use solana_address::Address;
use solana_client::nonblocking::rpc_client::RpcClient;
use solana_commitment_config::CommitmentConfig;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tokio::sync::OnceCell;

pub const VALIDATOR_VERSION: &str = "solana-test-validator 4.2.2";
/// Eight ticks make a slot about 73 ms on this machine, measured 2026-09-17.
pub const TICKS_PER_SLOT: &str = "8";

pub struct Validator {
    pub rpc_url: String,
    pub ledger: PathBuf,
}

static VALIDATOR: OnceCell<Result<Validator, String>> = OnceCell::const_new();

/// A free port that is not `avoid`. The OS hands out consecutive ports here, and the validator
/// takes the port after `--rpc-port` for its websocket.
///
/// **It returns a `Result` rather than unwrapping.** A panic inside the cell's initialiser would
/// let the next waiting test start a second validator over this one's ledger and ports.
fn free_port(avoid: &[u16]) -> Result<u16, String> {
    loop {
        let bound = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| format!("no free port: {e}"))?;
        let port = bound.local_addr().map_err(|e| format!("no local address: {e}"))?.port();
        if !avoid.contains(&port) { return Ok(port); }
    }
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

pub async fn validator() -> &'static Validator {
    match VALIDATOR.get_or_init(start).await {
        Ok(v) => v,
        Err(cause) => panic!("{cause}"),
    }
}

/// The last lines of the validator's own log.
///
/// **Under `--quiet` the validator writes to `<ledger>/validator.log`**, and the shell captures
/// only the few lines it prints before that. `--log` would stream to the captured file instead, and
/// the two flags cannot be combined: `--quiet` with `--log` is rejected outright. Measured
/// 2026-09-17: the ledger's log held 1.2 MB where the captured file held 108 bytes. Both are read
/// here, the ledger's first, and the watchdog deletes neither before the binary exits.
fn tail(ledger: &std::path::Path, captured: &std::path::Path) -> String {
    let mut out = String::new();
    for log in [&ledger.join("validator.log"), captured] {
        let text = match std::fs::read_to_string(log) {
            Ok(text) => text,
            Err(e) => { out += &format!("<no log at {}: {e}>\n", log.display()); continue; }
        };
        let lines: Vec<&str> = text.lines().collect();
        out += &format!("--- the last lines of {} ---\n{}\n", log.display(),
            lines[lines.len().saturating_sub(20)..].join("\n"));
    }
    out
}

async fn start() -> Result<Validator, String> {
    let version = std::process::Command::new("solana-test-validator").arg("--version").output()
        .map_err(|e| format!("solana-test-validator is not on PATH ({e}): the validator group needs Agave 4.2.2"))?;
    let version = String::from_utf8_lossy(&version.stdout);
    if !version.starts_with(VALIDATOR_VERSION) {
        return Err(format!("the validator group needs {VALIDATOR_VERSION}, found {version}"));
    }

    let rpc = free_port(&[])?;
    // `saturating_add`, not `+`: an ephemeral port reaches 65535 on this machine, and an
    // overflow panic here would escape the cell's initialiser — which is exactly what
    // `free_port`'s `Result` exists to prevent, because the next waiting test would then start a
    // second validator over this one's ledger. Found by a code review, 2026-09-20.
    let faucet = free_port(&[rpc, rpc.saturating_add(1)])?;
    let gossip = free_port(&[rpc, rpc.saturating_add(1), faucet])?;
    // The dynamic range must not overlap the ports above, which the OS hands out from 49152 on
    // this machine. A start between 20000 and 48900 that derives from this process id keeps two
    // test binaries run back to back apart.
    let base = 20_000 + (std::process::id() % 290) as u16 * 100;
    let ledger = std::env::temp_dir().join(format!("altcanton-validator-{}", std::process::id()));
    let log = ledger.with_extension("log");
    // Every path reaches the script as a positional argument, so a space in one cannot split it.
    let script = r#"trap '' INT
solana-test-validator --reset --quiet --ledger "$1" --bind-address 127.0.0.1 \
  --rpc-port "$3" --faucet-port "$4" --gossip-port "$5" --dynamic-port-range "$6" \
  --ticks-per-slot "$7" --bpf-program "$8" "$9" >"$2" 2>&1 &
v=$!
while state=$(ps -p "${10}" -o state= 2>/dev/null) && [ -n "$state" ] && [ "${state#Z}" = "$state" ]; do sleep 1; done
kill "$v"; wait "$v"; rm -rf "$1" "$2""#;
    // Never waited on, deliberately: the watchdog must outlive this call, because it is what stops
    // the validator once the test binary exits.
    #[allow(clippy::zombie_processes)]
    std::process::Command::new("sh").arg("-c").arg(script).arg("sh")
        .arg(&ledger).arg(&log).arg(rpc.to_string()).arg(faucet.to_string()).arg(gossip.to_string())
        .arg(format!("{base}-{}", base + 99)).arg(TICKS_PER_SLOT).arg(crate::ORDERING_PROGRAM_ID)
        .arg(fixture("altcanton_ordering.so")).arg(std::process::id().to_string())
        .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn().map_err(|e| format!("sh does not start: {e}"))?;

    let rpc_url = format!("http://127.0.0.1:{rpc}");
    let client = RpcClient::new(rpc_url.clone());
    let started = Instant::now();
    // Healthy is not enough: a preflight at finalized needs a finalized bank that holds the
    // program, so wait for the first finalized slot.
    loop {
        if let Ok(slot) = client.get_slot_with_commitment(CommitmentConfig::finalized()).await
            && slot > 0 { break; }
        if started.elapsed() > Duration::from_secs(60) {
            return Err(format!("the validator did not finalize a slot within 60 s:\n{}",
                tail(&ledger, &log)));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Ok(Validator { rpc_url, ledger })
}

/// A client at finalized, the only commitment this design uses.
pub fn rpc(v: &Validator) -> RpcClient {
    RpcClient::new_with_commitment(v.rpc_url.clone(), CommitmentConfig::finalized())
}

/// Airdrop to `key` and wait until the balance is visible at finalized, where every preflight
/// here simulates.
pub async fn fund(v: &Validator, key: &Address) { fund_at(&rpc(v), key).await }

/// The same, against any client. **The Layer 3 demo calls this one**: it takes its RPC endpoint
/// from `--rpc-url` and never starts a validator of its own.
pub async fn fund_at(client: &RpcClient, key: &Address) {
    client.request_airdrop(key, 10_000_000_000).await.unwrap();
    let started = Instant::now();
    while client.get_balance_with_commitment(key, CommitmentConfig::finalized()).await.unwrap().value == 0 {
        assert!(started.elapsed() < Duration::from_secs(30), "an airdrop to {key} did not finalize in 30 s");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}
