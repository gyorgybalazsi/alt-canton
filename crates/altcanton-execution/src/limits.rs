//! What one transaction may spend, across every store it starts.
//!
//! Each export call runs in a fresh store, and a store's own limits (fuel, memory)
//! apply to that store alone. A transaction starts three stores per create and four
//! per exercise, so per-store limits alone let one transaction multiply them by its
//! node count (safety report, finding 5). The budget here is shared by every store a
//! transaction starts.
//!
//! **Fuel and nodes are deterministic.** Every participant that re-runs a transaction
//! spends the same fuel in the same order, so a transaction over budget is over budget
//! everywhere, and the verdict agrees. The memory total is deterministic for the same
//! reason. **The deadline is not**: it is wall time, so it is set far above anything
//! the fuel and node budgets allow, as a backstop for host-side stalls and for a guest
//! that would otherwise block without spending fuel.

use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use wasmtime::{ResourceLimiter, StoreLimits};

/// Fuel for one whole transaction, summed over every store it starts.
pub const FUEL_PER_TRANSACTION: u64 = 10 * crate::host::FUEL_PER_CALL;
/// Actions one transaction may record: creates, fetches and exercises, at any depth.
/// Each costs three or four fresh instances, whose setup fuel does not measure.
pub const MAX_NODES: u32 = 1_000;
/// Linear memory one transaction may hold at once, across every live store.
pub const MAX_MEMORY_PER_TRANSACTION: usize = 256 * 1024 * 1024;
/// Wall time one transaction may run. A backstop, not a budget: see the module docs.
pub const TRANSACTION_DEADLINE: Duration = Duration::from_secs(30);
/// How often the process-wide ticker advances every engine's epoch.
pub const EPOCH_TICK: Duration = Duration::from_millis(100);

/// One transaction's shared spend. Every `InterpCtx` of the transaction holds the same
/// one.
#[derive(Debug)]
pub struct Budget {
    fuel_spent: AtomicU64,
    nodes: AtomicU32,
    memory: AtomicUsize,
    started: Instant,
}

impl Default for Budget {
    fn default() -> Self { Self::new() }
}

impl Budget {
    pub fn new() -> Self {
        Self { fuel_spent: AtomicU64::new(0), nodes: AtomicU32::new(0),
            memory: AtomicUsize::new(0), started: Instant::now() }
    }

    /// The fuel a new store gets: one call's worth, or what the transaction has left
    /// if that is less.
    pub fn fuel_for_call(&self) -> u64 {
        let left = FUEL_PER_TRANSACTION.saturating_sub(self.fuel_spent.load(Ordering::Relaxed));
        left.min(crate::host::FUEL_PER_CALL)
    }

    /// Charges what one store spent. Errs once the transaction's total passes its
    /// budget, so an accepted transaction never spent more than
    /// [`FUEL_PER_TRANSACTION`].
    ///
    /// A store still on the stack below a nested call was given its fuel before the
    /// nested call spent any, so the running total can pass the budget by at most
    /// the fuel the stores on the stack hold. The check at each charge is what turns
    /// that overshoot into a failed transaction rather than an accepted one.
    pub fn charge_fuel(&self, spent: u64) -> Result<(), String> {
        let total = self.fuel_spent.fetch_add(spent, Ordering::Relaxed) + spent;
        if total > FUEL_PER_TRANSACTION {
            return Err(format!("the transaction spent {total} fuel, over its budget of \
                {FUEL_PER_TRANSACTION}"));
        }
        Ok(())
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
/// first use. One thread serves every engine: `Interpreter::new` runs per request,
/// so a thread per engine would be a thread per request. The ticker holds weak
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

    /// The boundary: exactly the budget is accepted, one more unit is not.
    #[test]
    fn fuel_up_to_the_budget_is_accepted_and_one_more_is_not() {
        let b = Budget::new();
        assert!(b.charge_fuel(FUEL_PER_TRANSACTION).is_ok());
        assert_eq!(b.fuel_for_call(), 0);
        assert!(b.charge_fuel(1).is_err());
    }

    #[test]
    fn a_new_store_gets_at_most_one_calls_fuel() {
        let b = Budget::new();
        assert_eq!(b.fuel_for_call(), crate::host::FUEL_PER_CALL);
        b.charge_fuel(FUEL_PER_TRANSACTION - 5).unwrap();
        assert_eq!(b.fuel_for_call(), 5);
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
