//! Hot-path allocation audit: a counting global allocator plus snapshots.
//!
//! The counting allocator wraps the system allocator and keeps relaxed atomic
//! counters for allocations, deallocations and live bytes. Install it in a
//! binary entry point with:
//!
//! ```ignore
//! #[global_allocator]
//! static ALLOC: better_rsui::engine::perf::CountingAllocator =
//!     better_rsui::engine::perf::CountingAllocator;
//! ```
//!
//! `snapshot` / [`AllocSnapshot::delta`] measure how many allocations a
//! steady-state frame performs, which is the zero-allocation audit T14.3 asks
//! for (a lightweight stand-in for `dhat`).

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU64, Ordering};

static ALLOCS: AtomicU64 = AtomicU64::new(0);
static DEALLOCS: AtomicU64 = AtomicU64::new(0);
static BYTES_ALLOC: AtomicU64 = AtomicU64::new(0);
static BYTES_FREE: AtomicU64 = AtomicU64::new(0);

/// Point-in-time allocation counters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AllocSnapshot {
    /// Number of allocations recorded so far.
    pub allocs: u64,
    /// Number of deallocations recorded so far.
    pub deallocs: u64,
    /// Cumulative bytes handed out by allocations.
    pub bytes: u64,
    /// Cumulative bytes returned by deallocations.
    pub bytes_freed: u64,
}

impl AllocSnapshot {
    /// `(allocations, live bytes)` between `self` (earlier) and `now` (later).
    pub fn delta(&self, now: &AllocSnapshot) -> (u64, u64) {
        (
            now.allocs.saturating_sub(self.allocs),
            now.bytes.saturating_sub(self.bytes),
        )
    }
}

/// Reads the current allocation counters.
pub fn snapshot() -> AllocSnapshot {
    AllocSnapshot {
        allocs: ALLOCS.load(Ordering::Relaxed),
        deallocs: DEALLOCS.load(Ordering::Relaxed),
        bytes: BYTES_ALLOC.load(Ordering::Relaxed),
        bytes_freed: BYTES_FREE.load(Ordering::Relaxed),
    }
}

/// Resets all counters to zero.
pub fn reset() {
    ALLOCS.store(0, Ordering::Relaxed);
    DEALLOCS.store(0, Ordering::Relaxed);
    BYTES_ALLOC.store(0, Ordering::Relaxed);
    BYTES_FREE.store(0, Ordering::Relaxed);
}

/// Counting [`GlobalAlloc`]; see module docs for installation.
pub struct CountingAllocator;

unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        BYTES_ALLOC.fetch_add(layout.size() as u64, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        DEALLOCS.fetch_add(1, Ordering::Relaxed);
        BYTES_FREE.fetch_add(layout.size() as u64, Ordering::Relaxed);
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        BYTES_ALLOC.fetch_add(layout.size() as u64, Ordering::Relaxed);
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        DEALLOCS.fetch_add(1, Ordering::Relaxed);
        BYTES_ALLOC.fetch_add(new_size as u64, Ordering::Relaxed);
        BYTES_FREE.fetch_add(layout.size() as u64, Ordering::Relaxed);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_delta_computes_allocations_and_bytes() {
        let before = AllocSnapshot {
            allocs: 3,
            deallocs: 1,
            bytes: 128,
            bytes_freed: 32,
        };
        let after = AllocSnapshot {
            allocs: 10,
            deallocs: 5,
            bytes: 512,
            bytes_freed: 160,
        };
        let (allocs, bytes) = before.delta(&after);
        assert_eq!(allocs, 7);
        assert_eq!(bytes, 384);
    }

    #[test]
    fn reset_clears_counters() {
        reset();
        let empty = snapshot();
        assert_eq!(empty.allocs, 0);
        assert_eq!(empty.deallocs, 0);
        assert_eq!(empty.bytes, 0);
        assert_eq!(empty.bytes_freed, 0);
    }
}
