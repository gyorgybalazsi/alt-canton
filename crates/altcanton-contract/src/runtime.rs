//! What a `no_std` guest needs from somewhere, supplied once for every guest: a heap. Compiled
//! only for `wasm32-unknown-unknown`, the target `just build-contracts` builds guests for. A
//! native build gets it from std, which `lib.rs` links there. The panic handler is not here:
//! it calls the guest's own `abort` binding, which only the guest crate can name, so
//! `panic_handler!` defines it there.

#[global_allocator]
static ALLOCATOR: dlmalloc::GlobalDlmalloc = dlmalloc::GlobalDlmalloc;
