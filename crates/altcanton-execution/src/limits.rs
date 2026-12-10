//! What one transaction may spend, across every store it starts.
//!
//! Each export call runs in a fresh store, and a store's own limits (fuel, memory)
//! apply to that store alone. A transaction starts four stores per create or
//! exercise, so per-store limits alone let one transaction multiply them by its
//! node count (safety report, finding 5). The budget here is shared by every store a
//! transaction starts.
//!
//! **Fuel and nodes are deterministic.** Every participant that re-runs a transaction
//! spends the same fuel in the same order, so a transaction over budget is over budget
//! everywhere, and the verdict agrees. The memory total is deterministic for the same
//! reason. **The deadline is not**: it is wall time, so it is set far above anything
//! the fuel and node budgets allow, as a backstop for host-side stalls and for a guest
//! that would otherwise block without spending fuel. Running past it is reported as
//! `ExErr::Store`, which no participant turns into a verdict.
//!
//! **A participant validating views shares one budget across the envelope.**
//! `Interpreter::run_core` runs once per top view, and a fresh budget per top would let
//! a submitter multiply the budget by its number of tops. An `Interpreter` serves one
//! envelope (`run.rs` builds one per envelope), and every `run_core` on it shares the
//! interpreter's budget.

use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use wasmtime::{ResourceLimiter, StoreLimits};

/// Fuel for one whole transaction, summed over every store it starts.
pub const FUEL_PER_TRANSACTION: u64 = 10 * crate::host::FUEL_PER_CALL;
/// Actions one transaction may record: creates, fetches and exercises, at any depth.
/// Each costs up to four fresh instances, whose setup fuel does not measure.
pub const MAX_NODES: u32 = 1_000;
/// Linear memory one transaction may hold at once, across every live store.
pub const MAX_MEMORY_PER_TRANSACTION: usize = 256 * 1024 * 1024;
/// Wall time one transaction may run. A backstop, not a budget: see the module docs.
/// Twice the store's `CALL_TIMEOUT`, so one slow store call cannot reach it alone.
/// Past it the interpreter reports `ExErr::Store`, never a verdict: wall time differs
/// between participants, so it must not decide a view.
pub const TRANSACTION_DEADLINE: Duration = Duration::from_secs(60);
/// Guest `log` calls one transaction may make. Each call costs the guest almost no
/// fuel, so without a count a loop could write millions of lines on every participant.
pub const MAX_LOG_LINES: u32 = 100;
/// How often the process-wide ticker advances every engine's epoch.
pub const EPOCH_TICK: Duration = Duration::from_millis(100);

/// One transaction's shared spend. Every `InterpCtx` of the transaction holds the same
/// one.
#[derive(Debug)]
pub struct Budget {
    /// Fuel handed to stores, less what they handed back. A live store's whole grant
    /// counts until it finishes, so the stores on the stack never hold more than the
    /// budget between them.
    fuel_reserved: AtomicU64,
    nodes: AtomicU32,
    logs: AtomicU32,
    memory: AtomicUsize,
    started: Instant,
}

impl Default for Budget {
    fn default() -> Self { Self::new() }
}

impl Budget {
    pub fn new() -> Self { Self::starting_at(Instant::now()) }

    /// A budget whose deadline counts from `started`. Tests use it to start past the
    /// deadline without waiting for it.
    pub fn starting_at(started: Instant) -> Self {
        Self { fuel_reserved: AtomicU64::new(0), nodes: AtomicU32::new(0), logs: AtomicU32::new(0),
            memory: AtomicUsize::new(0), started }
    }

    /// Reserves the fuel a new store gets: one call's worth, or what the transaction
    /// has not reserved yet if that is less. Errs when nothing is left.
    ///
    /// Reserving at the start, not charging at the end, is what bounds a nested call.
    /// A body that burns its fuel and then recurses would otherwise hand every
    /// level a fresh call's worth before any of them was charged.
    pub fn reserve_fuel(&self) -> Result<u64, String> {
        let mut grant = 0;
        self.fuel_reserved.try_update(Ordering::Relaxed, Ordering::Relaxed, |r| {
            grant = FUEL_PER_TRANSACTION.saturating_sub(r).min(crate::host::FUEL_PER_CALL);
            Some(r + grant)
        }).expect("the closure always returns Some");
        if grant == 0 {
            return Err(format!("the transaction has spent its fuel budget of {FUEL_PER_TRANSACTION}"));
        }
        Ok(grant)
    }

    /// Hands back what a finished store did not spend.
    pub fn refund_fuel(&self, left: u64) {
        self.fuel_reserved.fetch_sub(left, Ordering::Relaxed);
    }

    /// Whether one more guest log line may be written. False past [`MAX_LOG_LINES`].
    pub fn may_log(&self) -> bool {
        self.logs.fetch_add(1, Ordering::Relaxed) < MAX_LOG_LINES
    }

    /// Counts one action. Errs past [`MAX_NODES`].
    pub fn count_node(&self) -> Result<(), String> {
        let n = self.nodes.fetch_add(1, Ordering::Relaxed) + 1;
        if n > MAX_NODES {
            return Err(format!("the transaction records more than {MAX_NODES} actions"));
        }
        Ok(())
    }

    /// Epoch ticks a new store may run before its deadline, or `None` once the
    /// transaction is past it.
    pub fn ticks_left(&self) -> Option<u64> {
        let left = TRANSACTION_DEADLINE.checked_sub(self.started.elapsed())?;
        Some((left.as_millis() / EPOCH_TICK.as_millis()).max(1) as u64)
    }

    #[cfg(test)]
    fn memory_held(&self) -> usize { self.memory.load(Ordering::Relaxed) }
}

/// A store's resource limiter: the per-store `StoreLimits`, and the transaction's
/// memory total on top. What a store grew is released when the store drops.
pub struct TxLimiter {
    inner: StoreLimits,
    budget: Arc<Budget>,
    held: usize,
}

impl TxLimiter {
    pub fn new(inner: StoreLimits, budget: Arc<Budget>) -> Self { Self { inner, budget, held: 0 } }
}

impl ResourceLimiter for TxLimiter {
    fn memory_growing(&mut self, current: usize, desired: usize, maximum: Option<usize>)
        -> wasmtime::Result<bool>
    {
        if !self.inner.memory_growing(current, desired, maximum)? { return Ok(false); }
        let delta = desired.saturating_sub(current);
        let before = self.budget.memory.fetch_add(delta, Ordering::Relaxed);
        if before + delta > MAX_MEMORY_PER_TRANSACTION {
            self.budget.memory.fetch_sub(delta, Ordering::Relaxed);
            return Ok(false);
        }
        self.held += delta;
        Ok(true)
    }
    fn table_growing(&mut self, current: usize, desired: usize, maximum: Option<usize>)
        -> wasmtime::Result<bool>
    {
        self.inner.table_growing(current, desired, maximum)
    }
    fn instances(&self) -> usize { self.inner.instances() }
    fn tables(&self) -> usize { self.inner.tables() }
    fn memories(&self) -> usize { self.inner.memories() }
}

impl Drop for TxLimiter {
    fn drop(&mut self) { self.budget.memory.fetch_sub(self.held, Ordering::Relaxed); }
}

/// Registers an engine with the process-wide epoch ticker, starting the ticker on
/// first use. One thread serves every engine: a test or a tool may build an
/// engine per request (`Interpreter::new`), so a thread per engine would be a thread per request. The ticker holds weak
/// references and forgets an engine once it drops.
pub fn tick_epochs_of(engine: &wasmtime::Engine) {
    static ENGINES: OnceLock<Arc<Mutex<Vec<wasmtime::EngineWeak>>>> = OnceLock::new();
    let engines = ENGINES.get_or_init(|| {
        let engines: Arc<Mutex<Vec<wasmtime::EngineWeak>>> = Arc::default();
        let held = engines.clone();
        std::thread::Builder::new().name("altcanton-epoch".into()).spawn(move || loop {
            std::thread::sleep(EPOCH_TICK);
            let mut list = held.lock().expect("epoch list lock poisoned");
            list.retain(|w| match w.upgrade() {
                Some(e) => { e.increment_epoch(); true }
                None => false,
            });
        }).expect("spawn the epoch ticker");
        engines
    });
    engines.lock().expect("epoch list lock poisoned").push(engine.weak());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reservations add up to exactly the budget and no further, however many stores
    /// are live at once.
    #[test]
    fn live_stores_never_hold_more_than_the_budget() {
        let b = Budget::new();
        let calls = FUEL_PER_TRANSACTION / crate::host::FUEL_PER_CALL;
        for _ in 0..calls {
            assert_eq!(b.reserve_fuel().unwrap(), crate::host::FUEL_PER_CALL);
        }
        assert!(b.reserve_fuel().is_err());
        b.refund_fuel(5);
        assert_eq!(b.reserve_fuel().unwrap(), 5);
    }

    #[test]
    fn the_log_cap_admits_exactly_max_log_lines() {
        let b = Budget::new();
        for _ in 0..MAX_LOG_LINES { assert!(b.may_log()); }
        assert!(!b.may_log());
    }

    #[test]
    fn the_node_cap_admits_exactly_max_nodes() {
        let b = Budget::new();
        for _ in 0..MAX_NODES { b.count_node().unwrap(); }
        assert!(b.count_node().is_err());
    }

    /// Memory grown under one store counts against the transaction until that store
    /// drops, and a growth past the total is refused.
    #[test]
    fn memory_is_shared_across_stores_and_released_on_drop() {
        let b = Arc::new(Budget::new());
        let limits = || wasmtime::StoreLimitsBuilder::new().build();
        let mut first = TxLimiter::new(limits(), b.clone());
        assert!(first.memory_growing(0, MAX_MEMORY_PER_TRANSACTION, None).unwrap());
        let mut second = TxLimiter::new(limits(), b.clone());
        assert!(!second.memory_growing(0, 1, None).unwrap());
        drop(first);
        assert_eq!(b.memory_held(), 0);
        assert!(second.memory_growing(0, 1, None).unwrap());
    }
}
