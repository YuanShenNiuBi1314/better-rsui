//! Easing functions, a stable spring for custom widgets, named transition
//! presets and the warp engine that powers them.

/// Cubic easing with a fast start and a soft landing.
#[must_use]
pub fn ease_out_cubic(progress: f32) -> f32 {
    let t = progress.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// Hermite easing with zero velocity at both ends.
#[must_use]
pub fn smooth_step(progress: f32) -> f32 {
    let t = progress.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Linear interpolation.
#[must_use]
pub fn lerp(start: f32, end: f32, progress: f32) -> f32 {
    start + (end - start) * progress
}

/// Overshoots slightly before settling, which gives "pop" animations their snap.
#[must_use]
pub fn ease_out_back(progress: f32) -> f32 {
    let t = progress.clamp(0.0, 1.0);
    const C1: f32 = 1.701_58;
    const C3: f32 = C1 + 1.0;
    let u = t - 1.0;
    1.0 + C3 * u * u * u + C1 * u * u
}

/// Bouncing ease-out used by the `fall` preset.
#[must_use]
pub fn ease_out_bounce(progress: f32) -> f32 {
    let t = progress.clamp(0.0, 1.0);
    const N1: f32 = 7.5625;
    const D1: f32 = 2.75;
    if t < 1.0 / D1 {
        N1 * t * t
    } else if t < 2.0 / D1 {
        let u = t - 1.5 / D1;
        N1 * u * u + 0.75
    } else if t < 2.5 / D1 {
        let u = t - 2.25 / D1;
        N1 * u * u + 0.9375
    } else {
        let u = t - 2.625 / D1;
        N1 * u * u + 0.984_375
    }
}

/// A stable, frame-rate-independent damped spring for custom native widgets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    /// Current position.
    pub value: f32,
    /// Current velocity in units per second.
    pub velocity: f32,
    /// Destination position.
    pub target: f32,
    /// Spring stiffness.
    pub stiffness: f32,
    /// Velocity damping.
    pub damping: f32,
}

impl Spring {
    /// Creates a spring at rest.
    #[must_use]
    pub fn new(value: f32) -> Self {
        Self {
            value,
            velocity: 0.0,
            target: value,
            stiffness: 220.0,
            damping: 24.0,
        }
    }

    /// Changes the destination without resetting velocity.
    pub fn set_target(&mut self, target: f32) {
        self.target = target;
    }

    /// Advances the spring using bounded substeps.
    pub fn update(&mut self, delta_seconds: f32) {
        // Fixed 240 Hz integration keeps the spring stable without float-to-int casts.
        const SUBSTEPS: usize = 24;
        let delta = delta_seconds.clamp(0.0, 0.1);
        let step = delta / 24.0;
        for _ in 0..SUBSTEPS {
            let acceleration =
                (self.target - self.value) * self.stiffness - self.velocity * self.damping;
            self.velocity += acceleration * step;
            self.value += self.velocity * step;
        }
    }

    /// Whether the spring is visually at rest.
    #[must_use]
    pub fn is_settled(&self) -> bool {
        (self.target - self.value).abs() < 0.0001 && self.velocity.abs() < 0.0001
    }
}

/// Named, pre-installed transition presets. Use them with
/// `animation="genie"` on `<Tabs>`, `<Pages>` or `<Card>`, or call
/// [`render_warped`] directly from Rust.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Preset {
    /// No animation; content appears instantly.
    #[default]
    None,
    /// Cross-fade in place.
    Fade,
    /// Rise from below.
    SlideUp,
    /// Drop from above.
    SlideDown,
    /// Glide in from the right edge.
    SlideLeft,
    /// Glide in from the left edge.
    SlideRight,
    /// Scale up from 86% with a small overshoot.
    Pop,
    /// macOS "genie" launch: the panel twists, squeezes and flies out of the
    /// bottom-right corner, unrolling into place.
    Genie,
    /// Rotate + scale around the center.
    Swirl,
    /// Unfold horizontally from the left edge like a paper fan.
    Unfold,
    /// Drop in from above and bounce once.
    Fall,
    /// Arrive from 130% zoom.
    Zoom,
}

impl Preset {
    /// Parses a preset name (case-insensitive, with a few aliases).
    #[must_use]
    pub fn parse(input: &str) -> Self {
        match input.trim().to_ascii_lowercase().as_str() {
            "none" | "off" | "" => Self::None,
            "fade" | "crossfade" => Self::Fade,
            "slide-up" | "slideup" | "up" => Self::SlideUp,
            "slide-down" | "slidedown" | "down" => Self::SlideDown,
            "slide-left" | "slideleft" | "from-right" | "left" => Self::SlideLeft,
            "slide-right" | "slideright" | "from-left" | "right" => Self::SlideRight,
            "pop" | "scale" | "spring" => Self::Pop,
            "genie" | "twist" | "mac" | "launch" => Self::Genie,
            "swirl" | "spin" => Self::Swirl,
            "unfold" | "fan" | "paper" => Self::Unfold,
            "fall" | "drop" | "bounce" => Self::Fall,
            "zoom" | "zoom-out" => Self::Zoom,
            _ => Self::None,
        }
    }

    /// Canonical name.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Fade => "fade",
            Self::SlideUp => "slide-up",
            Self::SlideDown => "slide-down",
            Self::SlideLeft => "slide-left",
            Self::SlideRight => "slide-right",
            Self::Pop => "pop",
            Self::Genie => "genie",
            Self::Swirl => "swirl",
            Self::Unfold => "unfold",
            Self::Fall => "fall",
            Self::Zoom => "zoom",
        }
    }

    /// Every preset, in showcase order.
    #[must_use]
    pub fn all() -> &'static [Preset] {
        &[
            Preset::Fade,
            Preset::SlideUp,
            Preset::SlideDown,
            Preset::SlideLeft,
            Preset::SlideRight,
            Preset::Pop,
            Preset::Genie,
            Preset::Swirl,
            Preset::Unfold,
            Preset::Fall,
            Preset::Zoom,
        ]
    }

    /// Default duration in milliseconds.
    #[must_use]
    pub fn default_ms(self) -> u64 {
        match self {
            Self::None => 0,
            Self::Fade => 200,
            Self::SlideUp | Self::SlideDown | Self::SlideLeft | Self::SlideRight => 260,
            Self::Pop => 280,
            Self::Genie => 520,
            Self::Swirl => 420,
            Self::Unfold => 380,
            Self::Fall => 460,
            Self::Zoom => 240,
        }
    }
}

// ---------------------------------------------------------------------------
// Native warp engine
// ---------------------------------------------------------------------------

#[cfg(feature = "native")]
pub(crate) use native::*;

#[cfg(feature = "native")]
mod native {
    use super::{Preset, ease_out_back, ease_out_bounce, ease_out_cubic, lerp};
    use eframe::egui::{self, Pos2, Rect, Vec2};
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    use std::sync::Arc;

    fn hash_str(value: &str) -> u64 {
        let mut hasher = DefaultHasher::new();
        value.hash(&mut hasher);
        hasher.finish()
    }

    /// Tracks a keyed transition. Returns `Some(progress)` in `0..1` while the
    /// animation is running, and `None` once it has settled (or when no
    /// animation was requested). The first call never animates.
    pub fn transition(
        ctx: &egui::Context,
        id: egui::Id,
        tag: &str,
        duration_ms: u64,
    ) -> Option<f32> {
        if duration_ms == 0 {
            return None;
        }
        let tag_hash = hash_str(tag);
        let now = ctx.input(|input| input.time);
        let state: Option<(u64, f64)> = ctx.data(|data| data.get_temp(id));
        match state {
            None => {
                ctx.data_mut(|data| data.insert_temp(id, (tag_hash, now)));
                None
            }
            Some((previous, started)) => {
                if previous == tag_hash {
                    let elapsed = (now - started) * 1000.0;
                    let duration = duration_ms as f64;
                    if elapsed >= duration {
                        return None;
                    }
                    // Keep animating even if the app is otherwise idle.
                    ctx.request_repaint();
                    Some((elapsed / duration).clamp(0.0, 1.0) as f32)
                } else {
                    ctx.data_mut(|data| data.insert_temp(id, (tag_hash, now)));
                    ctx.request_repaint();
                    Some(0.0)
                }
            }
        }
    }

    /// Maps one vertex of the animating subtree. `t` runs from 0 (start) to 1
    /// (settled); every preset is the identity at `t = 1`.
    #[must_use]
    pub fn warp_point(preset: Preset, t: f32, rect: Rect, p: Pos2) -> Pos2 {
        let t = t.clamp(0.0, 1.0);
        let e = ease_out_cubic(t);
        let center = rect.center();
        match preset {
            Preset::None | Preset::Fade => p,
            Preset::SlideUp => p + Vec2::new(0.0, (1.0 - e) * rect.height() * 0.45),
            Preset::SlideDown => p - Vec2::new(0.0, (1.0 - e) * rect.height() * 0.45),
            Preset::SlideLeft => p + Vec2::new((1.0 - e) * rect.width() * 0.30, 0.0),
            Preset::SlideRight => p - Vec2::new((1.0 - e) * rect.width() * 0.30, 0.0),
            Preset::Pop => center + (p - center) * lerp(0.84, 1.0, ease_out_back(t)),
            Preset::Zoom => center + (p - center) * lerp(1.32, 1.0, e),
            Preset::Swirl => {
                let scale = lerp(0.62, 1.0, e);
                let angle = (1.0 - e) * 1.35;
                rotate_around(center, p, angle, scale)
            }
            Preset::Unfold => {
                let sx = lerp(0.04, 1.0, e);
                let anchor_x = rect.left();
                let skew_y = (1.0 - e) * 0.18;
                let y = p.y + (p.x - anchor_x) * skew_y;
                Pos2::new(anchor_x + (p.x - anchor_x) * sx, y)
            }
            Preset::Fall => p - Vec2::new(0.0, (1.0 - ease_out_bounce(t)) * rect.height() * 0.7),
            Preset::Genie => {
                let anchor = rect.right_bottom();
                let eb = ease_out_back(t);
                let s = lerp(0.08, 1.0, eb);
                let ny = ((p.y - rect.top()) / rect.height().max(1.0)).clamp(0.0, 1.0);
                // Funnel: the top edge squeezes harder than the bottom, so the
                // panel pours out of the corner like a genie.
                let squeeze = 1.0 - (1.0 - e) * 0.62 * (1.0 - ny);
                let rel = p - anchor;
                let sx = rel.x * s * squeeze;
                let sy = rel.y * s;
                let angle = (1.0 - e) * 1.15;
                let (sin, cos) = angle.sin_cos();
                let rx = sx * cos - sy * sin;
                let ry = sx * sin + sy * cos;
                // A travelling ripple adds the "twist" while in flight.
                let wave = ((ny * std::f32::consts::TAU * 1.4) + (1.0 - e) * 5.0).sin()
                    * (1.0 - e)
                    * rect.height()
                    * 0.045;
                anchor + Vec2::new(rx + wave * 0.5, ry + wave)
            }
        }
    }

    /// Opacity multiplier that accompanies a warp.
    #[must_use]
    pub fn fade_alpha(preset: Preset, t: f32) -> f32 {
        match preset {
            Preset::None => 1.0,
            Preset::Fade => t.clamp(0.0, 1.0),
            Preset::Genie => (t * 3.0).clamp(0.0, 1.0),
            _ => (t * 2.4).clamp(0.0, 1.0),
        }
    }

    fn rotate_around(center: Pos2, p: Pos2, angle_rad: f32, scale: f32) -> Pos2 {
        let rel = (p - center) * scale;
        let (sin, cos) = angle_rad.sin_cos();
        center + Vec2::new(rel.x * cos - rel.y * sin, rel.x * sin + rel.y * cos)
    }

    /// Renders `draw` into a private layer and warps the tessellated result
    /// according to `preset` at `progress`, painting it back into the parent.
    ///
    /// Because the warp works on the tessellated GPU mesh, every glyph, icon,
    /// rounded corner and gradient inside the subtree twists as one piece —
    /// the same trick macOS uses for its genie effect.
    pub fn render_warped<R>(
        ui: &mut egui::Ui,
        id: egui::Id,
        rect: Rect,
        preset: Preset,
        progress: f32,
        draw: impl FnOnce(&mut egui::Ui) -> R,
    ) -> R {
        if !(0.0..1.0).contains(&progress) || preset == Preset::None {
            return draw(ui);
        }
        let ctx = ui.ctx().clone();
        let mut result: Option<R> = None;
        let mut draw = Some(draw);
        let area = egui::Area::new(id)
            .order(egui::Order::Middle)
            .fixed_pos(rect.min)
            .constrain(false)
            .interactable(true)
            .show(&ctx, |ui| {
                ui.set_clip_rect(rect);
                ui.set_min_size(rect.size());
                ui.set_max_size(rect.size());
                if let Some(draw) = draw.take() {
                    result = Some(draw(ui));
                }
            });
        let layer = area.response.layer_id;
        let mut taken: Vec<egui::epaint::ClippedShape> = Vec::new();
        ctx.graphics_mut(|graphics| {
            let Some(list) = graphics.get_mut(layer) else {
                return;
            };
            for entry in list.all_entries() {
                if !matches!(entry.shape, egui::Shape::Noop) {
                    taken.push(entry.clone());
                }
            }
            let count = list.all_entries().len();
            for index in 0..count {
                list.mutate_shape(egui::layers::ShapeIdx(index), |clipped| {
                    clipped.shape = egui::Shape::Noop;
                });
            }
        });
        if !taken.is_empty() {
            let ppp = ctx.pixels_per_point();
            let primitives = ctx.tessellate(taken, ppp);
            let alpha = fade_alpha(preset, progress);
            let painter = ui.painter().with_clip_rect(rect);
            for clipped in primitives {
                if let egui::epaint::Primitive::Mesh(mesh) = clipped.primitive {
                    let warped = crate::contrast::warp_mesh(
                        &mesh,
                        |p| warp_point(preset, progress, rect, p),
                        alpha,
                    );
                    painter.add(egui::Shape::Mesh(Arc::new(warped)));
                }
            }
        }
        result.expect("warp draw closure always runs")
    }

    #[cfg(test)]
    mod warp_tests {
        use super::*;

        #[test]
        fn every_preset_settles_to_identity() {
            let rect = Rect::from_min_size(Pos2::new(10.0, 20.0), Vec2::new(400.0, 300.0));
            let probe = Pos2::new(123.0, 77.0);
            for preset in Preset::all() {
                let settled = warp_point(*preset, 1.0, rect, probe);
                assert!(
                    (settled - probe).length() < 0.01,
                    "{preset:?} did not settle: {settled:?}"
                );
                let _ = warp_point(*preset, 0.0, rect, probe);
                assert_eq!(fade_alpha(*preset, 1.0), 1.0);
            }
        }

        #[test]
        fn genie_pulls_content_towards_the_bottom_right() {
            let rect = Rect::from_min_size(Pos2::new(0.0, 0.0), Vec2::new(400.0, 300.0));
            let top_left = Pos2::new(0.0, 0.0);
            let start = warp_point(Preset::Genie, 0.0, rect, top_left);
            let distance_end = (start - rect.right_bottom()).length();
            let distance_origin = (top_left - rect.right_bottom()).length();
            assert!(distance_end < distance_origin, "start={start:?}");
            let mid = warp_point(Preset::Genie, 0.5, rect, top_left);
            assert!((mid - top_left).length() > 0.0);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easing_is_bounded() {
        assert_eq!(ease_out_cubic(-1.0), 0.0);
        assert_eq!(ease_out_cubic(2.0), 1.0);
        assert_eq!(smooth_step(0.5), 0.5);
        assert!((ease_out_back(0.0)).abs() < 0.01);
        assert!((ease_out_back(1.0) - 1.0).abs() < 0.001);
        assert!((ease_out_bounce(1.0) - 1.0).abs() < 0.01);
    }

    #[test]
    fn springs_converge() {
        let mut spring = Spring::new(0.0);
        spring.set_target(1.0);
        for _ in 0..600 {
            spring.update(1.0 / 120.0);
        }
        assert!(spring.is_settled(), "{spring:?}");
    }

    #[test]
    fn presets_parse_and_have_durations() {
        assert_eq!(Preset::parse("genie"), Preset::Genie);
        assert_eq!(Preset::parse("Slide-Up"), Preset::SlideUp);
        assert_eq!(Preset::parse("nope"), Preset::None);
        for preset in Preset::all() {
            assert!(preset.default_ms() > 0);
            assert_eq!(Preset::parse(preset.name()), *preset);
        }
    }
}