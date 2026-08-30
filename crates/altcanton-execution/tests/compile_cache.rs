//! §12's decision: wasmtime's compilation cache, and the two caveats it names.

use altcanton_execution::host::ComponentRegistry;
use wasmtime::{Cache, CacheConfig};

fn fixtures() -> Vec<(String, std::path::PathBuf)> {
    ["counter", "disclosure", "iou", "market", "probes", "token"].iter()
        .map(|m| ((*m).to_string(), format!("tests/fixtures/{m}.wasm").into()))
        .collect()
}

/// A cache of this test's own, under a directory no other test shares. The
/// removal first matters: a run that failed before its cleanup would otherwise
/// leave a warm directory behind and make the cold half of the measurement lie.
fn cache_in(name: &str) -> (Cache, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("altcanton-cache-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut config = CacheConfig::new();
    config.with_directory(&dir);
    (Cache::new(config).expect("a cache under the temp directory"), dir)
}

/// The measurement §12 rests on, stated as a fact the suite keeps true: a
/// second registry over the same components reads what the first compiled.
/// It *asserts* on the hit and miss counters, because a timing assertion is a
/// flake, and it *prints* the two times, because the counters say the cache is
/// consulted and only the clock says it is worth consulting.
#[test]
fn a_second_registry_reads_the_first_ones_compilation() {
    let (cache, dir) = cache_in("hits");

    let cold = std::time::Instant::now();
    ComponentRegistry::new_with_cache(fixtures(), Some(cache.clone())).unwrap();
    let cold = cold.elapsed();
    let after_first = (cache.cache_hits(), cache.cache_misses());
    assert_eq!(after_first.0, 0, "a cold cache hits nothing");
    assert!(after_first.1 > 0, "a cold cache misses; got {after_first:?}");

    let warm = std::time::Instant::now();
    ComponentRegistry::new_with_cache(fixtures(), Some(cache.clone())).unwrap();
    let warm = warm.elapsed();
    assert!(cache.cache_hits() > 0, "the second registry hit nothing: {:?}",
        (cache.cache_hits(), cache.cache_misses()));

    println!("six fixtures: cold {cold:?}, warm {warm:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// §12's first caveat: the cache directory is shared across concurrently
/// running tests. Wasmtime writes an entry to a lock path and renames it into
/// place, which is atomic, so concurrent writers do not tear one another's
/// entries. This asserts that rather than assuming it.
#[test]
fn concurrent_registries_share_one_cache_directory() {
    let (cache, dir) = cache_in("concurrent");
    std::thread::scope(|s| {
        let handles: Vec<_> = (0..4).map(|_| {
            let cache = cache.clone();
            s.spawn(move || ComponentRegistry::new_with_cache(fixtures(), Some(cache)).is_ok())
        }).collect();
        for h in handles {
            assert!(h.join().expect("no thread panicked"), "a concurrent registry failed to build");
        }
    });
    let _ = std::fs::remove_dir_all(&dir);
}

/// A registry with no cache still builds. A process that cannot open its cache
/// directory must run slowly rather than refuse to start.
#[test]
fn a_registry_without_a_cache_still_builds() {
    ComponentRegistry::new_with_cache(fixtures(), None).unwrap();
}
