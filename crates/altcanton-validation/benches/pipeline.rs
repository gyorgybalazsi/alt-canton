//! Criterion timings of the request path's CPU stages over large transactions.
//!
//! `cargo bench -p altcanton-validation --bench pipeline` runs every stage over
//! each shape at the sizes `common::shapes` gives. `-- <filter>` narrows it, for example
//! `-- 'deep/'` or `-- informee_tree`. The stages are in `common/mod.rs`; the
//! allocation counts beside them come from the `alloc_profile` bench.

mod common;

use criterion::{criterion_group, criterion_main, Criterion, SamplingMode};
use std::time::Duration;

fn pipeline(c: &mut Criterion) {
    let stages = common::stages();
    for (name, shape, sizes) in common::shapes() {
        for nodes in sizes {
            let f = common::fixture(name, shape, nodes);
            eprintln!("{}", common::describe(&f));
            let mut g = c.benchmark_group(f.name.clone());
            g.sampling_mode(SamplingMode::Flat)
                .sample_size(10)
                .warm_up_time(Duration::from_millis(500))
                .measurement_time(Duration::from_secs(3));
            for (stage, run) in &stages {
                g.bench_function(*stage, |b| b.iter(|| run(&f)));
            }
            g.finish();
        }
    }
}

criterion_group!(benches, pipeline);
criterion_main!(benches);
