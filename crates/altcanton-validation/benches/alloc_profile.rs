//! One pass over each stage, with its wall time and the heap allocations it
//! made, as a table: `cargo bench -p altcanton-validation --bench alloc_profile`.
//!
//! Criterion's timings are the ones to quote. This exists for the allocation
//! counts, which say how much of a stage's time is `String` and `Vec` churn,
//! and for one quick table over all shapes. Each time is the median of five
//! runs.

mod common;

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

struct Counting;
static ALLOCS: AtomicU64 = AtomicU64::new(0);
static BYTES: AtomicU64 = AtomicU64::new(0);

// SAFETY: forwards every call to `System` unchanged, and only counts.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Relaxed);
        BYTES.fetch_add(l.size() as u64, Relaxed);
        // SAFETY: the caller's contract is `System`'s.
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        // SAFETY: the caller's contract is `System`'s.
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        ALLOCS.fetch_add(1, Relaxed);
        BYTES.fetch_add(n as u64, Relaxed);
        // SAFETY: the caller's contract is `System`'s.
        unsafe { System.realloc(p, l, n) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

fn main() {
    // `cargo bench` passes `--bench`; anything else not starting with `-` is a filter.
    let filter: Option<String> = std::env::args().skip(1).find(|a| !a.starts_with('-'));
    let stages = common::stages();
    println!("| fixture | stage | median ms | allocations | MB allocated |");
    println!("|---|---|---:|---:|---:|");
    for (name, shape, sizes) in common::shapes() {
        for nodes in sizes {
            let f = common::fixture(name, shape, nodes);
            eprintln!("{}", common::describe(&f));
            for (stage, run) in &stages {
                let label = format!("{}/{stage}", f.name);
                if filter.as_ref().is_some_and(|x| !label.contains(x.as_str())) { continue; }
                let (a0, b0) = (ALLOCS.load(Relaxed), BYTES.load(Relaxed));
                run(&f);
                let (a, b) = (ALLOCS.load(Relaxed) - a0, BYTES.load(Relaxed) - b0);
                let mut times: Vec<f64> = (0..5).map(|_| {
                    let t = Instant::now();
                    run(&f);
                    t.elapsed().as_secs_f64() * 1e3
                }).collect();
                times.sort_by(|x, y| x.total_cmp(y));
                println!("| {} | {stage} | {:.3} | {a} | {:.2} |", f.name, times[2], b as f64 / 1e6);
            }
        }
    }
}
