//! Returns freed heap pages to the OS on Linux/glibc: glibc keeps freed
//! blocks in per-thread arenas, so short-lived decode spikes inflate RSS
//! for the life of the process unless large blocks are mmap-backed and the
//! arena count / trim behaviour are tuned down.

/// Caps glibc arenas and makes frame-sized allocations mmap-backed so they
/// return to the OS on drop instead of being retained in a thread arena.
/// Must run before worker threads spawn to bound the arena count from the
/// start; idempotent within a process.
#[allow(unsafe_code)]
pub fn tune_allocator() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        use std::sync::Once;
        static TUNED: Once = Once::new();
        TUNED.call_once(|| {
            unsafe extern "C" {
                fn mallopt(param: std::ffi::c_int, value: std::ffi::c_int) -> std::ffi::c_int;
            }
            // glibc <malloc.h> mallopt parameters.
            const M_TRIM_THRESHOLD: std::ffi::c_int = -1;
            const M_MMAP_THRESHOLD: std::ffi::c_int = -3;
            const M_ARENA_MAX: std::ffi::c_int = -8;
            // SAFETY: mallopt takes two plain integers by value, aliases no
            // memory, and is documented safe to call concurrently; the
            // calling is single-shot via `Once`.
            unsafe {
                let _ = mallopt(M_ARENA_MAX, 2);
                let _ = mallopt(M_MMAP_THRESHOLD, 128 * 1024);
                let _ = mallopt(M_TRIM_THRESHOLD, 128 * 1024);
            }
        });
    }
}

/// Releases completely-sparse top-of-heap pages back to the OS (glibc only).
#[allow(unsafe_code)]
pub(crate) fn trim_allocator() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        unsafe extern "C" {
            fn malloc_trim(pad: usize) -> std::ffi::c_int;
        }
        // SAFETY: takes only a padding size, no pointers to alias; safe concurrently.
        let _ = unsafe { malloc_trim(0) };
    }
}
