//! Floating overlay layout, used by plugins such as floating balls, docks and
//! toasts.
//!
//! Several plugins frequently ask for the same corner of the window. Instead of
//! stacking on top of each other, every overlay registers its desired rectangle
//! through [`place`]; when two requests collide, the later one is pushed to the
//! next free slot (below, or above when the bottom edge is reached) and stays
//! inside the window. The result is stable from frame to frame because the
//! order is the plugin registration order, not hash order.

use eframe::egui::{self, Pos2, Rect, Vec2};
use std::sync::atomic::{AtomicU64, Ordering};

static LAYOUT_KEY: AtomicU64 = AtomicU64::new(0x4252_5346_4c4f_4154); // "BRSFLOAT"

fn layout_id() -> egui::Id {
    egui::Id::new(("brs-floating-layout", LAYOUT_KEY.load(Ordering::Relaxed)))
}

#[derive(Clone)]
struct FloatingPass {
    pass: u64,
    placed: Vec<Rect>,
}

impl Default for FloatingPass {
    fn default() -> Self {
        Self {
            pass: u64::MAX,
            placed: Vec::new(),
        }
    }
}

/// Resolves a non-overlapping rectangle for a floating overlay.
///
/// * `id` — stable name of the overlay (used for diagnostics).
/// * `bounds` — the window content rectangle the overlay must stay inside.
/// * `size` — desired size of the overlay.
/// * `desired` — the top-left corner the plugin would like to use.
/// * `gap` — minimum free space between two overlays.
///
/// Overlays that request the same corner are stacked vertically; when the
/// bottom edge is reached the stack continues upwards. The final rectangle is
/// always clamped inside `bounds`.
#[must_use]
pub fn place(
    ctx: &egui::Context,
    id: &str,
    bounds: Rect,
    size: Vec2,
    desired: Pos2,
    gap: f32,
) -> Rect {
    let pass_nr = ctx.cumulative_pass_nr();
    let mut layout: FloatingPass = ctx.data_mut(|data| {
        let mut pass = data.get_temp::<FloatingPass>(layout_id()).unwrap_or_default();
        if pass.pass != pass_nr {
            pass.pass = pass_nr;
            pass.placed.clear();
        }
        pass
    });
    let size = Vec2::new(
        size.x.min(bounds.width().max(1.0)),
        size.y.min(bounds.height().max(1.0)),
    );
    let mut candidate = Rect::from_min_size(desired, size);
    candidate = clamp_inside(candidate, bounds);
    let gap = gap.max(0.0);
    let blocked = |rect: Rect, placed: &[Rect]| -> Option<Rect> {
        placed
            .iter()
            .copied()
            .find(|other| other.expand(gap * 0.5).intersects(rect))
    };
    let mut attempts = 0;
    while let Some(other) = blocked(candidate, &layout.placed) {
        attempts += 1;
        if attempts > 64 {
            break;
        }
        // Prefer moving below the colliding overlay; when that would leave the
        // window, move above it instead.
        let below = clamp_inside(
            Rect::from_min_size(Pos2::new(candidate.left(), other.bottom() + gap), size),
            bounds,
        );
        if (below.top() - candidate.top()).abs() > 0.5 && !below.intersects(other) {
            candidate = below;
            continue;
        }
        let above = clamp_inside(
            Rect::from_min_size(Pos2::new(candidate.left(), other.top() - gap - size.y), size),
            bounds,
        );
        if (above.top() - candidate.top()).abs() > 0.5 && !above.intersects(other) {
            candidate = above;
        } else {
            break;
        }
    }
    let _ = id;
    layout.placed.push(candidate);
    ctx.data_mut(|data| data.insert_temp(layout_id(), layout));
    candidate
}

fn clamp_inside(rect: Rect, bounds: Rect) -> Rect {
    let max_x = (bounds.right() - rect.width()).max(bounds.left());
    let max_y = (bounds.bottom() - rect.height()).max(bounds.top());
    let x = rect.left().clamp(bounds.left(), max_x);
    let y = rect.top().clamp(bounds.top(), max_y);
    Rect::from_min_size(Pos2::new(x, y), rect.size())
}

/// Returns the top-left corner of a named anchor inside `bounds`.
///
/// Named anchors: `top-left`, `top-right`, `bottom-left`, `bottom-right`,
/// `top-center`, `bottom-center`, `center`, `left-center`, `right-center`.
#[must_use]
pub fn anchor(bounds: Rect, name: &str, size: Vec2, margin: f32) -> Pos2 {
    let (ax, ay) = match name.trim().to_ascii_lowercase().as_str() {
        "top-left" | "tl" => (0.0, 0.0),
        "top-right" | "tr" => (1.0, 0.0),
        "bottom-left" | "bl" => (0.0, 1.0),
        "bottom-right" | "br" => (1.0, 1.0),
        "top-center" | "tc" | "top" => (0.5, 0.0),
        "bottom-center" | "bc" | "bottom" => (0.5, 1.0),
        "left-center" | "lc" | "left" => (0.0, 0.5),
        "right-center" | "rc" | "right" => (1.0, 0.5),
        _ => (0.5, 0.5),
    };
    let x = bounds.left() + margin + (bounds.width() - size.x - margin * 2.0) * ax;
    let y = bounds.top() + margin + (bounds.height() - size.y - margin * 2.0) * ay;
    Pos2::new(x.max(bounds.left()), y.max(bounds.top()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anchors_hit_the_corners() {
        let bounds = Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 300.0));
        let size = Vec2::new(40.0, 40.0);
        assert_eq!(anchor(bounds, "top-left", size, 10.0), Pos2::new(10.0, 10.0));
        assert_eq!(anchor(bounds, "bottom-right", size, 10.0), Pos2::new(350.0, 250.0));
        assert_eq!(anchor(bounds, "center", size, 0.0), Pos2::new(180.0, 130.0));
    }

    #[test]
    fn clamp_keeps_rect_inside() {
        let bounds = Rect::from_min_size(Pos2::ZERO, Vec2::new(100.0, 100.0));
        let rect = Rect::from_min_size(Pos2::new(90.0, -20.0), Vec2::new(30.0, 30.0));
        let clamped = clamp_inside(rect, bounds);
        assert_eq!(clamped.min, Pos2::new(70.0, 0.0));
    }
}