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
//!
//! **Within that one start, a lost port is retried on fresh ports** (issue #194). `free_port`
//! releases the port it probes, and the validator binds it later, so another process can take it in
//! between. The validator then logs `AddrInUse` and never serves, and every test in the binary
//! failed after a 60 s wait. Now the start reads the logs while it waits, stops that validator
//! through the watchdog's stop file, and launches another on new ports and a new ledger.

#![allow(dead_code)]

use solana_address::Address;
use solana_client::nonblocking::rpc_client::RpcClient;
use solana_commitment_config::CommitmentConfig;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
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

/// How many launches one start makes when each loses a port. Three, because one lost port is the
/// whole failure issue #194 records, and losing three running is no longer a race.
pub const ATTEMPTS: u32 = 3;

/// Numbers this process's launches, so each gets a ledger and a dynamic range of its own.
static LAUNCHES: AtomicU32 = AtomicU32::new(0);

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

/// The ports one launch asks for. The websocket takes `rpc + 1`, so `pick_ports` avoids that too.
#[derive(Debug, Clone, Copy)]
pub struct Ports { pub rpc: u16, pub faucet: u16, pub gossip: u16 }

pub fn pick_ports() -> Result<Ports, String> {
    let rpc = free_port(&[])?;
    // `saturating_add`, not `+`: an ephemeral port reaches 65535 on this machine, and an
    // overflow panic here would escape the cell's initialiser — which is exactly what
    // `free_port`'s `Result` exists to prevent, because the next waiting test would then start a
    // second validator over this one's ledger. Found by a code review, 2026-09-20.
    let faucet = free_port(&[rpc, rpc.saturating_add(1)])?;
    let gossip = free_port(&[rpc, rpc.saturating_add(1), faucet])?;
    Ok(Ports { rpc, faucet, gossip })
}

/// What one launch came to.
pub enum Launch {
    /// The validator finalized a slot.
    Ready(Validator),
    /// Its log reported a port already in use. The validator has been told to stop, and the
    /// string holds its logs' last lines.
    PortTaken(String),
}

/// Whether a validator's log reports a bind that failed. Agave prints the error's `Debug` in some
/// places and its `Display` in others; both lines below are from issue #194, on macOS, where the
/// code is 48. Linux's code is 98 and carries the same kind and message.
pub fn reports_port_taken(log: &str) -> bool {
    log.contains("AddrInUse") || log.contains("Address already in use")
}

async fn start() -> Result<Validator, String> {
    let version = std::process::Command::new("solana-test-validator").arg("--version").output()
        .map_err(|e| format!("solana-test-validator is not on PATH ({e}): the validator group needs Agave 4.2.2"))?;
    let version = String::from_utf8_lossy(&version.stdout);
    if !version.starts_with(VALIDATOR_VERSION) {
        return Err(format!("the validator group needs {VALIDATOR_VERSION}, found {version}"));
    }

    let mut lost = String::new();
    for attempt in 1..=ATTEMPTS {
        match launch(pick_ports()?).await? {
            Launch::Ready(v) => return Ok(v),
            Launch::PortTaken(tail) => lost += &format!("launch {attempt} of {ATTEMPTS} lost a port:\n{tail}"),
        }
    }
    Err(format!("every launch lost a port to another process:\n{lost}"))
}

/// One validator on `ports`, with a ledger of its own, and a watchdog that stops it when the test
/// binary exits or when its stop file appears.
pub async fn launch(ports: Ports) -> Result<Launch, String> {
    let n = LAUNCHES.fetch_add(1, Ordering::Relaxed);
    // The dynamic range must not overlap the ports above, which the OS hands out from 49152 on
    // this machine. A start between 20000 and 48900 that derives from this process id keeps two
    // test binaries run back to back apart, and the launch number keeps one binary's launches apart.
    let base = 20_000 + ((std::process::id() + n * 7) % 290) as u16 * 100;
    let ledger = std::env::temp_dir().join(format!("altcanton-validator-{}-{n}", std::process::id()));
    let log = ledger.with_extension("log");
    let stop = ledger.with_extension("stop");
    // Every path reaches the script as a positional argument, so a space in one cannot split it.
    let script = r#"trap '' INT
solana-test-validator --reset --quiet --ledger "$1" --bind-address 127.0.0.1 \
  --rpc-port "$3" --faucet-port "$4" --gossip-port "$5" --dynamic-port-range "$6" \
  --ticks-per-slot "$7" --bpf-program "$8" "$9" >"$2" 2>&1 &
v=$!
while [ ! -e "${11}" ] && state=$(ps -p "${10}" -o state= 2>/dev/null) && [ -n "$state" ] && [ "${state#Z}" = "$state" ]; do sleep 1; done
kill "$v"; wait "$v"; rm -rf "$1" "$2" "${11}""#;
    // Never waited on, deliberately: the watchdog must outlive this call, because it is what stops
    // the validator once the test binary exits.
    #[allow(clippy::zombie_processes)]
    std::process::Command::new("sh").arg("-c").arg(script).arg("sh")
        .arg(&ledger).arg(&log).arg(ports.rpc.to_string()).arg(ports.faucet.to_string())
        .arg(ports.gossip.to_string())
        .arg(format!("{base}-{}", base + 99)).arg(TICKS_PER_SLOT).arg(crate::ORDERING_PROGRAM_ID)
        .arg(fixture("altcanton_ordering.so")).arg(std::process::id().to_string()).arg(&stop)
        .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn().map_err(|e| format!("sh does not start: {e}"))?;

    let rpc_url = format!("http://127.0.0.1:{}", ports.rpc);
    let client = RpcClient::new(rpc_url.clone());
    let started = Instant::now();
    let mut polls = 0u32;
    // Healthy is not enough: a preflight at finalized needs a finalized bank that holds the
    // program, so wait for the first finalized slot.
    loop {
        if let Ok(slot) = client.get_slot_with_commitment(CommitmentConfig::finalized()).await
            && slot > 0 { break; }
        // The logs once a second, not every poll: the ledger's log reaches a megabyte.
        polls += 1;
        if polls.is_multiple_of(10) {
            let logs = [ledger.join("validator.log"), log.clone()].iter()
                .filter_map(|p| std::fs::read_to_string(p).ok()).collect::<String>();
            if reports_port_taken(&logs) {
                let tail = tail(&ledger, &log);
                std::fs::write(&stop, b"").map_err(|e| format!("no stop file at {}: {e}", stop.display()))?;
                return Ok(Launch::PortTaken(tail));
            }
        }
        if started.elapsed() > Duration::from_secs(60) {
            return Err(format!("the validator did not finalize a slot within 60 s:\n{}",
                tail(&ledger, &log)));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Ok(Launch::Ready(Validator { rpc_url, ledger }))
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

#[cfg(test)]
mod tests {
    use super::reports_port_taken;

    /// The two lines issue #194 quotes, one per binary that failed, and a control written here.
    #[test]
    fn the_logged_bind_failures_read_as_a_port_taken() {
        assert!(reports_port_taken("JSON RPC service unavailable error: Os { code: 48, kind: AddrInUse, message: \"Address already in use\" }"));
        assert!(reports_port_taken("Faucet failed to start: Address already in use (os error 48)"));
        assert!(!reports_port_taken("solana_core::validator] Validator started"));
    }
}
