//! Opt-in per-phase frame profiler (`BETTER_RSUI_PROFILE=1`).
//!
//! When the variable is unset every hook is a single atomic load, so the
//! hot path is unchanged. When set:
//!
//! * [`enter`] / [`exit`] bracket every node rendered by `Renderer::render_node`
//!   and attribute *self time* (time inside the node minus the time its
//!   children took) to the node kind.
//! * [`time`] brackets the coarse frame phases (theme sync, background paint,
//!   document render, contrast outline pass, event dispatch).
//!
//! At the end of a `BETTER_RSUI_PERF` run [`dump`] prints per-frame averages to
//! stderr, sorted by total time, as `[brs-profile]` lines.

use std::cell::RefCell;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

static ON: OnceLock<bool> = OnceLock::new();

/// Whether profiling is enabled for this process.
#[must_use]
pub fn enabled() -> bool {
    *ON.get_or_init(|| {
        matches!(
            std::env::var("BETTER_RSUI_PROFILE").as_deref(),
            Ok("1" | "true" | "on" | "yes")
        )
    })
}

struct Entry {
    name: &'static str,
    self_ns: u64,
    total_ns: u64,
    calls: u64,
}

static TOTALS: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
static FRAMES: AtomicU64 = AtomicU64::new(0);

fn add(name: &'static str, self_ns: u64, total_ns: u64, calls: u64) {
    if let Ok(mut totals) = TOTALS.lock() {
        if let Some(entry) = totals.iter_mut().find(|entry| entry.name == name) {
            entry.self_ns = entry.self_ns.wrapping_add(self_ns);
            entry.total_ns = entry.total_ns.wrapping_add(total_ns);
            entry.calls = entry.calls.wrapping_add(calls);
        } else {
            totals.push(Entry {
                name,
                self_ns,
                total_ns,
                calls,
            });
        }
    }
}

/// Lap timer for splitting the self time of one node kind into sub-steps.
/// When profiling is off, laps are no-ops.
pub struct Mark {
    last: Instant,
}

impl Mark {
    /// Starts a lap timer at the current instant.
    #[must_use]
    pub fn start() -> Self {
        Self {
            last: Instant::now(),
        }
    }

    /// Records the time since the previous lap under `name`.
    #[inline]
    pub fn lap(&mut self, name: &'static str) {
        if !enabled() {
            return;
        }
        let now = Instant::now();
        let ns = now.saturating_duration_since(self.last).as_nanos() as u64;
        self.last = now;
        add(name, ns, ns, 1);
    }
}

/// Counts one profiled frame (called once per `NativeApp::ui`).
#[inline]
pub fn frame() {
    if enabled() {
        FRAMES.fetch_add(1, Ordering::Relaxed);
    }
}

/// Times a non-nested phase. Zero cost when profiling is off.
#[inline]
pub fn time<R>(name: &'static str, body: impl FnOnce() -> R) -> R {
    if !enabled() {
        return body();
    }
    let start = Instant::now();
    let output = body();
    let ns = start.elapsed().as_nanos() as u64;
    add(name, ns, ns, 1);
    output
}

struct Frame {
    kind: &'static str,
    start: Instant,
    child_ns: u64,
}

thread_local! {
    static STACK: RefCell<Vec<Frame>> = const { RefCell::new(Vec::new()) };
}

/// Starts timing one rendered node (call before rendering the node).
#[inline]
pub fn enter(kind: &'static str) {
    if !enabled() {
        return;
    }
    let start = Instant::now();
    STACK.with(|stack| {
        stack.borrow_mut().push(Frame {
            kind,
            start,
            child_ns: 0,
        });
    });
}

/// Stops timing the node started by the matching [`enter`] (call after the node
/// and all of its children have been rendered).
#[inline]
pub fn exit() {
    if !enabled() {
        return;
    }
    let now = Instant::now();
    STACK.with(|stack| {
        let mut stack = stack.borrow_mut();
        if let Some(frame) = stack.pop() {
            let total = now.saturating_duration_since(frame.start).as_nanos() as u64;
            let own = total.saturating_sub(frame.child_ns);
            add(frame.kind, own, total, 1);
            if let Some(parent) = stack.last_mut() {
                parent.child_ns = parent.child_ns.saturating_add(total);
            }
        }
    });
}

/// Prints the accumulated profile, averaged over the measured frames.
pub fn dump() {
    if !enabled() {
        return;
    }
    let frames = FRAMES.load(Ordering::Relaxed).max(1);
    let Ok(mut totals) = TOTALS.lock() else {
        return;
    };
    let per_frame = |ns: u64| ns as f64 / frames as f64 / 1e6;
    totals.sort_by(|a, b| b.total_ns.cmp(&a.total_ns));
    eprintln!(
        "[brs-profile] frames={frames} (values are per-frame averages; self=excludes children)"
    );
    for entry in totals.iter() {
        eprintln!(
            "[brs-profile] {:<22} total={:>7.3}ms  self={:>7.3}ms  calls/frame={:.1}",
            entry.name,
            per_frame(entry.total_ns),
            per_frame(entry.self_ns),
            entry.calls as f64 / frames as f64
        );
    }
    totals.clear();
    FRAMES.store(0, Ordering::Relaxed);
}