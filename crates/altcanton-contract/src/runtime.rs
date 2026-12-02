//! What a `no_std` guest needs from somewhere, supplied once for every guest: a heap and a
//! panic handler. Compiled only for `wasm32-unknown-unknown`, the target `just build-contracts`
//! builds guests for. A native build gets both from std, which `lib.rs` links there.

#[global_allocator]
static ALLOCATOR: dlmalloc::GlobalDlmalloc = dlmalloc::GlobalDlmalloc;

/// A panic traps, and the host turns the trap into a rejection, as before. The message is not
/// carried out: the host gave a std guest no stdio either, so none was carried before.
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    core::arch::wasm32::unreachable()
}
