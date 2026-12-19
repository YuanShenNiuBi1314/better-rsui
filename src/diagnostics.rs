//! Opt-in runtime diagnostics: event tracing, frame statistics, node geometry
//! and a headless frame-time benchmark.
//!
//! Everything here is dormant until an environment variable switches it on, so
//! a normal build pays one atomic load per hook and writes nothing.
//!
//! | variable | effect |
//! | --- | --- |
//! | `BETTER_RSUI_TRACE=1` | append `[brs-trace]` lines for every dispatched event |
//! | `BETTER_RSUI_STATS=1` | append `[brs-stats]` lines every 30 frames |
//! | `BETTER_RSUI_INSPECT=1` | append `[brs-rect]` lines for every node with an `id` |
//! | `BETTER_RSUI_PERF=240` | run 240 frames, write `brs-perf.json`, then close |
//!
//! `BETTER_RSUI_LOG_DIR` picks the output directory (default: the working
//! directory). Files are truncated on the first write of a run, so a benchmark
//! never mixes two runs together.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

/// Milliseconds since the Unix epoch, used to correlate a click with the frame
/// that handled it.
#[must_use]
pub fn epoch_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis())
        .unwrap_or(0)
}

fn flag(name: &str) -> bool {
    std::env::var_os(name).is_some_and(|value| {
        let text = value.to_string_lossy();
        !matches!(text.as_ref(), "0" | "false" | "no" | "off" | "")
    })
}

fn dir() -> PathBuf {
    std::env::var_os("BETTER_RSUI_LOG_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn open(name: &str) -> Option<File> {
    let path = dir().join(name);
    OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(path)
        .ok()
}

#[derive(Default)]
struct SinkState {
    file: Option<File>,
    /// Set after the first attempt so a missing directory is not retried on
    /// every single frame.
    tried: bool,
}

struct Sink {
    state: Mutex<SinkState>,
    armed: OnceLock<bool>,
}

impl Sink {
    const fn new() -> Self {
        Self {
            state: Mutex::new(SinkState {
                file: None,
                tried: false,
            }),
            armed: OnceLock::new(),
        }
    }

    fn write(&self, file_name: &str, env: &str, line: &str) {
        let armed = *self.armed.get_or_init(|| flag(env));
        if !armed {
            return;
        }
        let Ok(mut guard) = self.state.lock() else {
            return;
        };
        if !guard.tried {
            guard.tried = true;
            guard.file = open(file_name);
        }
        if let Some(file) = &mut guard.file {
            let _ = writeln!(file, "{line}");
        }
    }
}

static TRACE: Sink = Sink::new();
static STATS: Sink = Sink::new();
static RECTS: Sink = Sink::new();

/// Records one dispatched event. `kind` is `click` or `changed`.
pub fn trace(action: &str, kind: &str) {
    TRACE.write(
        "brs-trace.log",
        "BETTER_RSUI_TRACE",
        &format!("[brs-trace] t={} event={action} kind={kind}", epoch_ms()),
    );
}

/// Records the rectangle a node actually occupied this frame.
pub fn rect(id: &str, kind: &str, rect: &eframe::egui::Rect) {
    RECTS.write(
        "brs-rects.log",
        "BETTER_RSUI_INSPECT",
        &format!(
            "[brs-rect] id={id} kind={kind} x={:.2} y={:.2} w={:.2} h={:.2}",
            rect.min.x,
            rect.min.y,
            rect.width(),
            rect.height()
        ),
    );
}

/// Whether node geometry should be collected. Checked once per node, so it is
/// kept out of the write path.
#[must_use]
pub fn inspect_enabled() -> bool {
    *RECTS
        .armed
        .get_or_init(|| flag("BETTER_RSUI_INSPECT"))
}

/// Milliseconds spent parsing and validating the document, captured once.
static PARSE_MS: Mutex<Option<f64>> = Mutex::new(None);

/// Stores the document-load duration so the perf report can include it.
pub fn record_parse_ms(millis: f64) {
    if let Ok(mut slot) = PARSE_MS.lock() {
        *slot = Some(millis);
    }
}

fn parse_ms() -> f64 {
    PARSE_MS.lock().ok().and_then(|slot| *slot).unwrap_or(0.0)
}

struct FrameLog {
    frame: u64,
    nodes: usize,
    samples: Vec<f32>,
    budget: u64,
    done: bool,
}

static FRAMES: Mutex<FrameLog> = Mutex::new(FrameLog {
    frame: 0,
    nodes: 0,
    samples: Vec::new(),
    budget: 0,
    done: false,
});

static START: OnceLock<std::time::Instant> = OnceLock::new();

fn perf_budget() -> u64 {
    std::env::var("BETTER_RSUI_PERF")
        .ok()
        .and_then(|text| text.trim().parse().ok())
        .unwrap_or(0)
}

/// Whether a benchmark budget is configured. When true the app repaints every
/// frame instead of idling, otherwise it would sit waiting for input and never
/// reach the budget.
#[must_use]
pub fn perf_active() -> bool {
    perf_budget() > 0
}

/// Percentile of an already-sorted slice, clamped to the last element.
fn percentile(sorted: &[f32], fraction: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let index = ((sorted.len() - 1) as f64 * fraction).round() as usize;
    f64::from(sorted[index.min(sorted.len() - 1)])
}

/// Called once per rendered frame with the CPU time the UI callback consumed.
///
/// Returns `true` on the frame the benchmark budget is exhausted; the caller
/// then closes the window so the process exits cleanly.
pub fn frame(cpu_ms: f32, fps: f32, nodes: usize) -> bool {
    let mut log = match FRAMES.lock() {
        Ok(log) => log,
        Err(poisoned) => poisoned.into_inner(),
    };
    START.get_or_init(std::time::Instant::now);
    log.frame += 1;
    log.nodes = log.nodes.max(nodes);
    if log.budget == 0 {
        log.budget = perf_budget();
    }
    if log.budget > 0 {
        log.samples.push(cpu_ms);
    }
    let frame = log.frame;
    let nodes = log.nodes;
    let budget = log.budget;
    let done = log.done;
    let (p50, p95, max, mean, count) = summary(&log.samples);
    drop(log);

    STATS.write(
        "brs-stats.log",
        "BETTER_RSUI_STATS",
        &format!(
            "[brs-stats] t={} frame={frame} fps={fps:.1} cpu_ms={cpu_ms:.3} nodes={nodes}",
            epoch_ms()
        ),
    );

    if budget == 0 || done || frame < budget {
        return false;
    }
    report(count, mean, p50, p95, max, fps, nodes);
    if let Ok(mut log) = FRAMES.lock() {
        log.done = true;
    }
    true
}

fn summary(samples: &[f32]) -> (f64, f64, f64, f64, usize) {
    if samples.is_empty() {
        return (0.0, 0.0, 0.0, 0.0, 0);
    }
    let mut sorted: Vec<f32> = samples.to_vec();
    sorted.sort_by(f32::total_cmp);
    let mean = sorted.iter().map(|value| f64::from(*value)).sum::<f64>() / sorted.len() as f64;
    (
        percentile(&sorted, 0.50),
        percentile(&sorted, 0.95),
        percentile(&sorted, 1.0),
        mean,
        sorted.len(),
    )
}

fn report(count: usize, mean: f64, p50: f64, p95: f64, max: f64, fps: f32, nodes: usize) {
    let samples = FRAMES
        .lock()
        .map(|log| {
            log.samples
                .iter()
                .take(240)
                .map(|value| format!("{value:.4}"))
                .collect::<Vec<_>>()
                .join(",")
        })
        .unwrap_or_default();
    let parse = parse_ms();
    let wall_ms = START
        .get()
        .map(|start| start.elapsed().as_secs_f64() * 1000.0)
        .unwrap_or(0.0);
    let fps_wall = if wall_ms > 0.0 {
        (count.saturating_sub(1)) as f64 * 1000.0 / wall_ms
    } else {
        0.0
    };
    let json = format!(
        "{{\n  \"frames\": {count},\n  \"nodes\": {nodes},\n  \"us_per_node\": {us_per_node:.3},\n  \"cpu_ms_mean\": {mean:.4},\n  \"cpu_ms_p50\": {p50:.4},\n  \"cpu_ms_p95\": {p95:.4},\n  \"cpu_ms_max\": {max:.4},\n  \"fps_observed\": {fps:.2},\n  \"wall_ms\": {wall_ms:.2},\n  \"fps_wall\": {fps_wall:.2},\n  \"parse_ms\": {parse:.4},\n  \"samples\": [{samples}]\n}}\n",
        us_per_node = if nodes > 0 { p50 * 1000.0 / nodes as f64 } else { 0.0 }
    );
    let path = dir().join("brs-perf.json");
    if let Ok(mut file) = File::create(&path) {
        let _ = file.write_all(json.as_bytes());
    }
    eprintln!("better-rsui: perf {json}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentile_handles_empty_and_single() {
        assert!(percentile(&[], 0.5).abs() < f64::EPSILON);
        assert!((percentile(&[2.0], 0.95) - 2.0).abs() < f64::EPSILON);
    }

    #[test]
    fn percentile_picks_expected_slots() {
        let sorted = [1.0, 2.0, 3.0, 4.0, 5.0];
        assert!((percentile(&sorted, 0.5) - 3.0).abs() < f64::EPSILON);
        assert!((percentile(&sorted, 1.0) - 5.0).abs() < f64::EPSILON);
    }

    #[test]
    fn summary_reports_mean_and_extremes() {
        let (p50, p95, max, mean, count) = summary(&[4.0, 1.0, 3.0, 2.0]);
        assert_eq!(count, 4);
        assert!((mean - 2.5).abs() < 1e-6);
        assert!((max - 4.0).abs() < f64::EPSILON);
        assert!((p50 - 2.0).abs() < f64::EPSILON || (p50 - 3.0).abs() < f64::EPSILON);
        assert!((p95 - 4.0).abs() < f64::EPSILON);
    }
}