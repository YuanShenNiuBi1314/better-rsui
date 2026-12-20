//! Scroll containers for the self-written engine: wheel offset with a
//! critically-damped inertial glide, thin scrollbar geometry and viewport
//! clipping (hardware scissor rects applied by [`crate::engine::painter::Painter`]).
//!
//! The pure state machine in [`ScrollState`] / [`ScrollStore`] is headless and
//! unit-tested without a GPU or a window; `layout` drives it once per frame:
//!
//! * wheel input adds to `target` (`wheel(delta)`),
//! * [`ScrollStore::step`] advances the spring (`offset` chases `target`),
//! * dragging the scrollbar thumb sets `offset` directly and keeps momentum
//!   as an inertial glide when released (`end_drag`).
//!
//! ## XML usage
//! ```xml
//! <Scroll height="430" spacing="2"> ... </Scroll>
//! ```
//! `height` is the viewport height; content taller than the viewport is clipped
//! to the viewport rect and scrolled with the wheel or the thin scrollbar.
//! `Column` / `Row` containers degrade into the same scrollable viewport when
//! their flexible children hit their `min` bounds (see `layout.rs`).

use std::collections::HashMap;

/// Pixels scrolled per wheel notch (one notch = raw delta 120).
pub const WHEEL_STEP: f32 = 56.0;
/// Natural frequency (1/s) of the critically-damped catch-up spring.
/// At 16 rad/s the offset settles in roughly 0.30 s.
pub const SPRING_OMEGA: f32 = 16.0;
/// Minimum thumb length in px.
pub const MIN_THUMB: f32 = 24.0;
/// Thin scrollbar width in px (scaled by the UI scale at draw time).
pub const BAR_WIDTH: f32 = 6.0;
/// Seconds of glide kept after releasing a dragged thumb or a fling.
pub const FLING_SECONDS: f32 = 0.16;

/// Scroll state of one scrollable viewport, along a single axis.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScrollState {
    /// Current offset in px (`0` = top/left, `max_offset()` = bottom/right).
    pub offset: f32,
    /// Offset velocity in px/s (drives the inertial tail).
    pub velocity: f32,
    /// Offset the spring is chasing.
    pub target: f32,
    /// Content extent along the scroll axis in px.
    pub content: f32,
    /// Viewport extent along the scroll axis in px.
    pub viewport: f32,
    /// True while the scrollbar thumb is being dragged.
    pub dragging: bool,
    /// Pointer offset inside the thumb when the drag started.
    pub grab: f32,
}

impl ScrollState {
    /// Largest valid offset (`content - viewport`, never negative).
    #[inline]
    pub fn max_offset(&self) -> f32 {
        (self.content - self.viewport).max(0.0)
    }

    /// Whether the content overflows the viewport by more than half a pixel.
    #[inline]
    pub fn scrollable(&self) -> bool {
        self.max_offset() > 0.5
    }

    /// Updates the measured content / viewport extents and clamps offsets.
    pub fn set_metrics(&mut self, content: f32, viewport: f32) {
        self.content = content.max(0.0);
        self.viewport = viewport.max(0.0);
        let max = self.max_offset();
        self.target = self.target.clamp(0.0, max);
        self.offset = self.offset.clamp(0.0, max);
        if max <= 0.0 {
            self.velocity = 0.0;
        }
    }

    /// Applies wheel input `delta` measured in notches (positive scrolls
    /// toward larger offset: down / right). Returns `true` when the wheel was
    /// actually consumed (the scrollable range moved); callers use this to
    /// let unconsumed wheel events bubble to an outer scroll container.
    pub fn wheel(&mut self, delta: f32) -> bool {
        if !self.scrollable() || !delta.is_finite() {
            return false;
        }
        let before = self.target;
        self.target = (self.target + delta * WHEEL_STEP).clamp(0.0, self.max_offset());
        (self.target - before).abs() > 0.001
    }

    /// Advances the critically-damped spring toward `target` by `dt` seconds.
    pub fn step(&mut self, dt: f32) {
        let dt = dt.clamp(0.0, 0.05);
        if dt <= 0.0 || self.dragging {
            return;
        }
        let max = self.max_offset();
        if (self.target - self.offset).abs() < 0.05 && self.velocity.abs() < 0.5 {
            self.offset = self.target.clamp(0.0, max);
            self.velocity = 0.0;
            return;
        }
        let omega = SPRING_OMEGA;
        let accel = omega * omega * (self.target - self.offset) - 2.0 * omega * self.velocity;
        self.velocity += accel * dt;
        self.offset += self.velocity * dt;
        if self.offset <= 0.0 {
            self.offset = 0.0;
            if self.velocity < 0.0 {
                self.velocity = 0.0;
            }
        }
        if self.offset >= max {
            self.offset = max;
            if self.velocity > 0.0 {
                self.velocity = 0.0;
            }
        }
    }

    /// Thumb `(start, length)` along a track of `track_len` px, or `None` when
    /// the content fits the viewport.
    pub fn thumb(&self, track_len: f32) -> Option<(f32, f32)> {
        let max = self.max_offset();
        if max <= 0.5 || track_len <= 1.0 {
            return None;
        }
        let ratio = (self.viewport / self.content.max(0.001)).clamp(0.0, 1.0);
        let len = (track_len * ratio).clamp(MIN_THUMB.min(track_len), track_len);
        let start = (self.offset.clamp(0.0, max) / max) * (track_len - len);
        Some((start, len))
    }

    /// If `pointer` (axis coordinate) lies on the thumb inside the track
    /// `[track_start, track_start + track_len]`, starts a drag and returns
    /// `true`.
    pub fn grab_thumb(&mut self, pointer: f32, track_start: f32, track_len: f32) -> bool {
        let Some((start, len)) = self.thumb(track_len) else {
            return false;
        };
        let thumb_start = track_start + start;
        if pointer >= thumb_start && pointer <= thumb_start + len {
            self.dragging = true;
            self.grab = pointer - thumb_start;
            self.velocity = 0.0;
            true
        } else {
            false
        }
    }

    /// Moves the thumb while it is dragged; `dt` is used to estimate the
    /// release velocity.
    pub fn drag_thumb(&mut self, pointer: f32, track_start: f32, track_len: f32, dt: f32) {
        let Some((_, len)) = self.thumb(track_len) else {
            return;
        };
        let travel = (track_len - len).max(1.0);
        let pos = ((pointer - self.grab - track_start) / travel).clamp(0.0, 1.0);
        let next = pos * self.max_offset();
        let dt = dt.max(0.001);
        self.velocity = ((next - self.offset) / dt).clamp(-6000.0, 6000.0);
        self.offset = next;
        self.target = next;
    }

    /// Ends a thumb drag and keeps its momentum as an inertial glide toward a
    /// projected target (`offset + velocity * FLING_SECONDS`).
    pub fn end_drag(&mut self) {
        if !self.dragging {
            return;
        }
        self.dragging = false;
        let max = self.max_offset();
        self.target = (self.offset + self.velocity * FLING_SECONDS).clamp(0.0, max);
        self.velocity = 0.0;
    }

    /// Starts an inertial glide with the given velocity in px/s.
    pub fn fling(&mut self, velocity: f32) {
        let max = self.max_offset();
        self.target = (self.offset + velocity * FLING_SECONDS).clamp(0.0, max);
        self.velocity = 0.0;
    }
}

/// Per-`UiState` collection of scroll states keyed by `"<kind>:<id|line>"`.
#[derive(Clone, Debug, Default)]
pub struct ScrollStore {
    states: HashMap<String, ScrollState>,
}

impl ScrollStore {
    /// Mutable state for `key`, created on first use.
    pub fn state(&mut self, key: &str) -> &mut ScrollState {
        self.states.entry(key.to_owned()).or_default()
    }

    /// Read-only state for `key`.
    pub fn get(&self, key: &str) -> Option<&ScrollState> {
        self.states.get(key)
    }

    /// Current offset of `key` (`0.0` when never scrolled).
    pub fn offset(&self, key: &str) -> f32 {
        self.states.get(key).map_or(0.0, |state| state.offset)
    }

    /// Feeds wheel `delta` (notches, positive = toward larger offset) into `key`.
    pub fn scroll_by(&mut self, key: &str, delta: f32) -> bool {
        self.state(key).wheel(delta)
    }

    /// Records the measured content / viewport extents of `key`.
    pub fn set_metrics(&mut self, key: &str, content: f32, viewport: f32) {
        self.state(key).set_metrics(content, viewport);
    }

    /// Advances every scroll state by `dt` seconds.
    pub fn step(&mut self, dt: f32) {
        for state in self.states.values_mut() {
            state.step(dt);
        }
    }

    /// Number of tracked scroll containers.
    pub fn len(&self) -> usize {
        self.states.len()
    }

    /// Whether no scroll state has been created yet.
    pub fn is_empty(&self) -> bool {
        self.states.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metrics_clamp_offsets() {
        let mut state = ScrollState::default();
        state.set_metrics(1000.0, 300.0);
        assert_eq!(state.max_offset(), 700.0);
        assert!(state.scrollable());
        state.offset = 900.0;
        state.target = 900.0;
        state.set_metrics(1000.0, 300.0);
        assert_eq!(state.offset, 700.0);
        assert_eq!(state.target, 700.0);
        state.set_metrics(200.0, 300.0);
        assert_eq!(state.max_offset(), 0.0);
        assert!(!state.scrollable());
        assert_eq!(state.offset, 0.0);
    }

    #[test]
    fn wheel_moves_target_and_clamps_at_bounds() {
        let mut state = ScrollState::default();
        state.set_metrics(1000.0, 300.0);
        assert!(state.wheel(1.0));
        assert_eq!(state.target, WHEEL_STEP);
        assert!(state.wheel(100.0));
        assert_eq!(state.target, 700.0);
        // Further scrolling down at the bottom is not consumed (bubbles up).
        assert!(!state.wheel(1.0));
        assert!(state.wheel(-100.0));
        assert_eq!(state.target, 0.0);
        assert!(!state.wheel(-1.0));
        // A container that cannot scroll never consumes the wheel.
        state.set_metrics(100.0, 300.0);
        assert!(!state.wheel(2.0));
    }

    #[test]
    fn spring_converges_to_target_with_inertial_tail() {
        let mut state = ScrollState::default();
        state.set_metrics(2000.0, 500.0);
        state.wheel(2.0);
        let target = state.target;
        assert!((target - 2.0 * WHEEL_STEP).abs() < 0.01);
        assert_eq!(state.offset, 0.0);
        // First step moves but does not teleport.
        state.step(1.0 / 60.0);
        assert!(state.offset > 0.0 && state.offset < target * 0.25);
        // Bounded, monotonic approach to the target.
        let mut previous = state.offset;
        for _ in 0..120 {
            state.step(1.0 / 60.0);
            assert!(state.offset + 0.001 >= previous);
            assert!(state.offset <= target + 0.001);
            previous = state.offset;
        }
        assert!((state.offset - target).abs() < 0.1);
        assert!(state.velocity.abs() < 1.0);
    }

    #[test]
    fn thumb_geometry_and_drag_mapping() {
        let mut state = ScrollState::default();
        assert!(state.thumb(400.0).is_none());
        state.set_metrics(2000.0, 400.0);
        let (start, len) = state.thumb(400.0).unwrap();
        assert_eq!(len, 80.0); // 400 * 400/2000
        assert_eq!(start, 0.0);
        // Grab the middle of the thumb and drag it a quarter of the travel.
        let track_start = 20.0;
        assert!(state.grab_thumb(track_start + 10.0, track_start, 400.0));
        assert!(state.dragging);
        assert!((state.grab - 10.0).abs() < 0.001);
        // Travel = 400 - 80 = 320. Dragging 160 px reaches half of max offset.
        state.drag_thumb(track_start + 10.0 + 160.0, track_start, 400.0, 1.0 / 60.0);
        assert!((state.offset - 800.0).abs() < 0.01);
        assert!(state.velocity > 0.0);
        // Releasing keeps momentum: the target is projected past the offset.
        state.end_drag();
        assert!(!state.dragging);
        assert!(state.target > state.offset);
        // Pointer misses the thumb when it is far away.
        assert!(!state.grab_thumb(10_000.0, track_start, 400.0));
    }

    #[test]
    fn store_scroll_by_and_step() {
        let mut store = ScrollStore::default();
        assert!(store.is_empty());
        store.set_metrics("col:a", 1000.0, 200.0);
        store.set_metrics("col:b", 100.0, 200.0);
        assert_eq!(store.len(), 2);
        assert!(store.scroll_by("col:a", 1.0));
        assert!(!store.scroll_by("col:b", 1.0));
        for _ in 0..120 {
            store.step(1.0 / 60.0);
        }
        assert!((store.offset("col:a") - WHEEL_STEP).abs() < 0.5);
        assert_eq!(store.offset("col:b"), 0.0);
        assert_eq!(store.get("missing").map_or(0.0, |s| s.offset), 0.0);
    }
}