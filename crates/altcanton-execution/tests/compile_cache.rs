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

/// The env var that tells `child_builds_into_env_named_cache_dir` where to
/// compile. Unset, that test does nothing; it is set only by the process this
/// crate has no binary target to be, so `two_processes_sharing_one_cache_directory_produce_usable_entries`
/// spawns this very test binary as its own child instead.
const CACHE_DIR_ENV: &str = "ALTCANTON_COMPILE_CACHE_CHILD_DIR";

/// Not a test of anything on its own — a normal run leaves `CACHE_DIR_ENV`
/// unset and this returns immediately. It exists to be spawned as a child
/// process by `two_processes_sharing_one_cache_directory_produce_usable_entries`,
/// which sets the variable and reads this test's exit status; that test names
/// this one explicitly, so read the two together.
#[test]
fn child_builds_into_env_named_cache_dir() {
    let Ok(dir) = std::env::var(CACHE_DIR_ENV) else { return };
    let mut config = CacheConfig::new();
    config.with_directory(&dir);
    let cache = Cache::new(config).expect("a cache under the directory the parent named");
    ComponentRegistry::new_with_cache(fixtures(), Some(cache)).unwrap();
}

/// §12's second caveat, and the one the thread-based test above cannot reach:
/// two **processes**, not two threads in one, writing the same cache directory
/// at once. A participant and a synchronizer are separate OS processes, so the
/// contention §12 actually has to survive is file-level, between processes
/// that share no `Cache` handle at all — which is what this spawns and checks.
///
/// It creates a fresh, empty directory, then launches two copies of this test
/// binary at once (`child_builds_into_env_named_cache_dir`, over `--exact`),
/// both pointed at that directory by `CACHE_DIR_ENV`. Both find it empty, so
/// both compile all six fixtures cold and both write — that is the contention.
/// Once both exit successfully, a third, unrelated `Cache` built in this
/// process over the same directory must find what they left: hits, not a
/// corrupted directory.
#[test]
fn two_processes_sharing_one_cache_directory_produce_usable_entries() {
    let dir = std::env::temp_dir().join(format!("altcanton-cache-multiproc-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a fresh, empty cache directory");

    let exe = std::env::current_exe().expect("this test binary's own path");
    // Piped, not inherited: the child is itself a libtest binary, and it prints its own
    // `test result: ok. N passed; ...` line regardless of --nocapture. Inherited, that
    // line lands in this crate's own test log and gets summed into the suite total by
    // CLAUDE.md's `grep -oE '^test result: ok\. [0-9]+ passed'` recipe — silently
    // inflating every future count by two. Piping keeps it out of the log while still
    // giving a failing assertion below something to show. To watch a child directly:
    //   ALTCANTON_COMPILE_CACHE_CHILD_DIR=/tmp/probe cargo test -p altcanton-execution \
    //     --test compile_cache child_builds_into_env_named_cache_dir -- --exact --nocapture
    let spawn_child = |dir: &std::path::Path| {
        std::process::Command::new(&exe)
            .args(["child_builds_into_env_named_cache_dir", "--exact"])
            .env(CACHE_DIR_ENV, dir)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("spawn a child compiling into the shared cache directory")
    };
    // Spawned before either is waited on, so both run at once rather than in
    // sequence — sequential children never contend for the directory at all.
    //
    // What the hit assertion below can and cannot see. One successful child
    // compiles all six fixtures and fully populates the directory, so the
    // assertion passes even if the other child did nothing. That is why both
    // children's exit statuses are asserted here, and why the sabotage that
    // proves this test can fail has to redirect BOTH children: redirecting one
    // leaves it green. The contention itself comes from the spawn-before-wait
    // shape above, which no assertion can check — read it, do not simplify it.
    let a = spawn_child(&dir);
    let b = spawn_child(&dir);
    let a = a.wait_with_output().expect("the first child ran to completion");
    let b = b.wait_with_output().expect("the second child ran to completion");
    assert!(a.status.success(), "the first child failed to compile:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&a.stdout), String::from_utf8_lossy(&a.stderr));
    assert!(b.status.success(), "the second child failed to compile:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&b.stdout), String::from_utf8_lossy(&b.stderr));

    let mut config = CacheConfig::new();
    config.with_directory(&dir);
    let cache = Cache::new(config).expect("a cache under the directory the children shared");
    ComponentRegistry::new_with_cache(fixtures(), Some(cache.clone())).unwrap();
    assert!(cache.cache_hits() > 0,
        "a fresh cache over the directory two processes just compiled into found no hits: {:?}",
        (cache.cache_hits(), cache.cache_misses()));

    let _ = std::fs::remove_dir_all(&dir);
}
