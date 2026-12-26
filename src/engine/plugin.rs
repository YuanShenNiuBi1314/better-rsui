//! Plugin registry, floating seat layout and the five built-in floating plugins.
//!
//! A [`Plugin`] contributes a floating overlay to a named anchor seat. The
//! registry resolves every seat each frame: plugins sharing an anchor are
//! stacked along the anchor's stacking axis with a declared gap, so two
//! plugins that request the same corner never paint on top of each other.
//!
//! Layering and hit testing: the page renders first; the plugin layer renders
//! afterwards and therefore stays on top. Before the page consumes a click the
//! registry runs a pre-pass that records which plugin seat contains the
//! pointer, so floating widgets keep priority over page controls
//! ("hit-test plugins first, then page").
//!
//! Actions dispatched from XML:
//!
//! * `plugin:register=<name>` — re-install a built-in plugin by name.
//! * `plugin:unregister=<name>` — remove a built-in plugin by name.
//! * `plugin:toggle=<name>` — install when absent, remove otherwise.
//!
//! Registration changes are queued as [`PluginCmd`] on [`UiState`] and drained
//! by the app host at the start of the next frame.

use crate::engine::layout::UiState;
use crate::engine::painter::Painter;
use std::collections::HashMap;

// ---------------------------------------------------------------------------
// Geometry
// ---------------------------------------------------------------------------

/// Size in physical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size {
    /// Width in px.
    pub w: f32,
    /// Height in px.
    pub h: f32,
}

impl Size {
    /// Creates a size from `(w, h)`.
    #[must_use]
    pub const fn new(w: f32, h: f32) -> Self {
        Self { w, h }
    }
}

/// Stacking direction for plugins that share an anchor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    /// Stack vertically (top/bottom anchors).
    Vertical,
    /// Stack horizontally (left/right anchors).
    Horizontal,
}

/// Named anchor seat inside the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Anchor {
    /// Top-left corner.
    TopLeft,
    /// Top edge, centred horizontally.
    TopCenter,
    /// Top-right corner.
    TopRight,
    /// Left edge, centred vertically.
    LeftCenter,
    /// Right edge, centred vertically.
    RightCenter,
    /// Bottom-left corner.
    BottomLeft,
    /// Bottom edge, centred horizontally.
    BottomCenter,
    /// Bottom-right corner.
    BottomRight,
}

impl Anchor {
    /// Parses an anchor spec string. Accepts long names (`top-left`,
    /// `bottom-center`, …) and short codes (`tl`, `br`, `tc`, …). Unknown
    /// specs fall back to [`Anchor::BottomRight`].
    #[must_use]
    pub fn parse(spec: &str) -> Self {
        match spec.trim().to_ascii_lowercase().as_str() {
            "top-left" | "tl" => Self::TopLeft,
            "top-center" | "tc" | "top" => Self::TopCenter,
            "top-right" | "tr" => Self::TopRight,
            "left-center" | "lc" | "left" => Self::LeftCenter,
            "right-center" | "rc" | "right" => Self::RightCenter,
            "bottom-left" | "bl" => Self::BottomLeft,
            "bottom-center" | "bc" | "bottom" => Self::BottomCenter,
            "center" => Self::TopCenter,
            _ => Self::BottomRight,
        }
    }

    /// The axis plugins at this anchor are stacked along.
    #[must_use]
    pub fn axis(self) -> Axis {
        match self {
            Self::LeftCenter | Self::RightCenter => Axis::Horizontal,
            _ => Axis::Vertical,
        }
    }
}

/// Axis-aligned rectangle in physical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    /// Left edge x.
    pub x: f32,
    /// Top edge y.
    pub y: f32,
    /// Width in px.
    pub w: f32,
    /// Height in px.
    pub h: f32,
}

impl Rect {
    /// Creates a rectangle from `(x, y, w, h)`.
    #[must_use]
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    /// Right edge x.
    #[must_use]
    pub fn right(self) -> f32 {
        self.x + self.w
    }

    /// Bottom edge y.
    #[must_use]
    pub fn bottom(self) -> f32 {
        self.y + self.h
    }

    /// Whether `(x, y)` lies inside the rectangle (edges inclusive).
    #[must_use]
    pub fn contains(self, x: f32, y: f32) -> bool {
        x >= self.x && x <= self.right() && y >= self.y && y <= self.bottom()
    }

    /// Whether two rectangles overlap at all.
    #[must_use]
    pub fn intersects(self, other: Rect) -> bool {
        self.x < other.right()
            && self.right() > other.x
            && self.y < other.bottom()
            && self.bottom() > other.y
    }
}

// ---------------------------------------------------------------------------
// Context and trait
// ---------------------------------------------------------------------------

/// Per-frame draw context handed to a plugin.
pub struct PluginCtx<'a> {
    /// Painter for this frame.
    pub painter: &'a mut Painter,
    /// Reactive UI state.
    pub state: &'a mut UiState,
    /// Window width in px.
    pub width: f32,
    /// Window height in px.
    pub height: f32,
    /// Animation clock (seconds since start).
    pub time: f32,
    /// True when the pointer went down inside this plugin's seat this frame.
    /// The plugin layer consumes the click before the page sees it.
    pub clicked: bool,
    /// Resolved seat rectangle for this plugin.
    pub seat: Rect,
}

impl<'a> PluginCtx<'a> {
    /// The resolved seat rectangle for this plugin.
    #[must_use]
    pub fn rect_seat(&self) -> Rect {
        self.seat
    }
    /// Whether the pointer currently lies inside `rect` (hover test).
    #[must_use]
    pub fn hover(&self, rect: Rect) -> bool {
        rect.contains(self.state.mouse.0, self.state.mouse.1)
    }

    /// Whether the pointer clicked inside `rect` this frame.
    #[must_use]
    pub fn hit(&self, rect: Rect) -> bool {
        self.clicked && self.hover(rect)
    }
}

/// A floating plugin: a named bundle of seat geometry and one `draw` call per
/// frame.
pub trait Plugin {
    /// Stable unique name; used for registration and removal.
    fn name(&self) -> &str;

    /// Preferred anchor seat.
    fn anchor(&self) -> Anchor;

    /// Slot index within the anchor group: lower slots sit closer to the
    /// anchor edge. Equal slots keep registration order.
    fn slot(&self) -> usize {
        0
    }

    /// Desired overlay size in px.
    fn size(&self) -> Size;

    /// Size actually occupied in the current frame. Plugins whose content can
    /// be empty (for example the notification centre) return a zero size so
    /// their seat does not swallow clicks meant for the page underneath.
    fn active_size(&self, _state: &UiState) -> Size {
        self.size()
    }

    /// Draw one frame. `cx.clicked` is set when the pointer went down inside
    /// this seat this frame.
    fn draw(&mut self, cx: &mut PluginCtx<'_>);
}

// ---------------------------------------------------------------------------
// Command queue
// ---------------------------------------------------------------------------

/// Pending registration change, queued on [`UiState`] and drained by the app host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PluginCmd {
    /// Re-install the named built-in plugin (replace any previous entry).
    Register(String),
    /// Remove the named plugin.
    Unregister(String),
    /// Install when absent, remove otherwise.
    Toggle(String),
}

// ---------------------------------------------------------------------------
// Registry
// ---------------------------------------------------------------------------

struct Entry {
    name: String,
    plugin: Box<dyn Plugin>,
    rect: Rect,
    hit: bool,
}

/// Registry of installed floating plugins, owning per-frame seat resolution.
pub struct Plugins {
    entries: Vec<Entry>,
    /// Minimum free space between two overlays sharing a seat (px).
    pub gap: f32,
    /// Margin from the window edge (px).
    pub margin: f32,
    factories: HashMap<&'static str, fn() -> Box<dyn Plugin>>,
}

impl Default for Plugins {
    fn default() -> Self {
        Self::builtin()
    }
}

impl Plugins {
    /// Empty registry with no built-in plugins or factories.
    #[must_use]
    pub fn empty() -> Self {
        Self {
            entries: Vec::new(),
            gap: 12.0,
            margin: 16.0,
            factories: HashMap::new(),
        }
    }

    /// Registry pre-loaded with the five built-in plugins and their factories.
    #[must_use]
    pub fn builtin() -> Self {
        let mut plugins = Self::empty();
        plugins.factories = builtin_factories();
        for name in ["orb", "dock", "media", "hud", "toast"] {
            if let Some(factory) = plugins.factories.get(name) {
                plugins.insert_boxed(factory());
            }
        }
        plugins
    }

    /// Installs an arbitrary plugin instance, replacing any entry under its
    /// name. Returns `true` when a new entry was added.
    pub fn register(&mut self, plugin: Box<dyn Plugin>) -> bool {
        let name = plugin.name().to_owned();
        let was_absent = !self.is_registered(&name);
        self.unregister(&name);
        self.insert_boxed(plugin);
        was_absent
    }

    fn insert_boxed(&mut self, plugin: Box<dyn Plugin>) {
        self.entries.push(Entry {
            name: plugin.name().to_owned(),
            plugin,
            rect: Rect::default(),
            hit: false,
        });
    }

    /// Re-installs a built-in plugin by name. Returns `false` when the name is
    /// not a known factory.
    pub fn register_named(&mut self, name: &str) -> bool {
        let factory = match self.factories.get(name) {
            Some(factory) => *factory,
            None => return false,
        };
        self.unregister(name);
        self.insert_boxed(factory());
        true
    }

    /// Removes every entry owned by `name`. Returns whether anything was removed.
    pub fn unregister(&mut self, name: &str) -> bool {
        let before = self.entries.len();
        self.entries.retain(|entry| entry.name != name);
        self.entries.len() != before
    }

    /// Whether `name` currently has an installed entry.
    #[must_use]
    pub fn is_registered(&self, name: &str) -> bool {
        self.entries.iter().any(|entry| entry.name == name)
    }

    /// Distinct plugin names currently installed, sorted.
    #[must_use]
    pub fn names(&self) -> Vec<&str> {
        let mut names: Vec<&str> = self.entries.iter().map(|entry| entry.name.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        names
    }

    /// Number of installed entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether nothing is installed.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Drains pending [`PluginCmd`]s from state and applies them.
    pub fn apply_pending(&mut self, state: &mut UiState) {
        for cmd in state.plugin_cmds.drain(..) {
            match cmd {
                PluginCmd::Register(name) => {
                    self.register_named(&name);
                }
                PluginCmd::Unregister(name) => {
                    self.unregister(&name);
                }
                PluginCmd::Toggle(name) => {
                    if self.is_registered(&name) {
                        self.unregister(&name);
                    } else {
                        self.register_named(&name);
                    }
                }
            }
        }
    }

    /// Pre-pass: record which plugin seat contains the pointer and consume the
    /// pressed flag so the page cannot see the click. Runs before the page
    /// renders.
    pub fn pre_pass(&mut self, state: &mut UiState) {
        if !state.pressed {
            return;
        }
        let (x, y) = state.mouse;
        for entry in self.entries.iter_mut().rev() {
            let interactive = entry.rect.w > 0.0 && entry.rect.h > 0.0;
            if interactive && entry.rect.contains(x, y) {
                entry.hit = true;
                state.pressed = false;
                break;
            }
        }
    }

    /// Resolves seats and draws every installed plugin.
    pub fn draw_all(
        &mut self,
        painter: &mut Painter,
        state: &mut UiState,
        width: f32,
        height: f32,
    ) {
        self.resolve(width, height, state);
        for entry in &mut self.entries {
            let clicked = entry.hit;
            let seat = entry.rect;
            let now = state.time;
            let mut cx = PluginCtx {
                painter,
                state,
                width,
                height,
                time: now,
                clicked,
                seat,
            };
            entry.plugin.draw(&mut cx);
            entry.hit = false;
        }
    }

    /// Hit-test the topmost installed plugin containing `(x, y)`. Plugins are
    /// ordered so later entries paint above earlier ones.
    #[must_use]
    pub fn hit_test(&self, x: f32, y: f32) -> Option<&str> {
        self.entries
            .iter()
            .rev()
            .find(|entry| entry.rect.w > 0.0 && entry.rect.h > 0.0 && entry.rect.contains(x, y))
            .map(|entry| entry.name.as_str())
    }

    /// Resolved seat rectangle of `name` from the last layout pass.
    #[must_use]
    pub fn rect_of(&self, name: &str) -> Option<Rect> {
        self.entries
            .iter()
            .find(|entry| entry.name == name)
            .map(|entry| entry.rect)
    }

    /// Whether the named plugin was flagged as clicked in the last pre-pass.
    #[must_use]
    pub fn is_hit(&self, name: &str) -> bool {
        self.entries
            .iter()
            .find(|entry| entry.name == name)
            .map_or(false, |entry| entry.hit)
    }

    /// Resolves non-overlapping rectangles for every installed entry.
    pub fn resolve(&mut self, width: f32, height: f32, state: &UiState) {
        let margin = self.margin.max(0.0);
        let gap = self.gap.max(0.0);
        let width = width.max(1.0);
        let height = height.max(1.0);

        // Group indices by anchor, preserving registration order.
        let mut groups: HashMap<Anchor, Vec<usize>> = HashMap::new();
        for (index, entry) in self.entries.iter().enumerate() {
            groups.entry(entry.plugin.anchor()).or_default().push(index);
        }
        for members in groups.values_mut() {
            members.sort_by(|&a, &b| {
                let sa = self.entries[a].plugin.slot();
                let sb = self.entries[b].plugin.slot();
                sa.cmp(&sb).then(a.cmp(&b))
            });
        }

        for members in groups.values() {
            let anchor = self.entries[members[0]].plugin.anchor();
            let mut placed: Vec<Rect> = Vec::new();
            // Running coordinate along the stacking axis.
            let mut cursor = match anchor {
                Anchor::TopLeft | Anchor::TopCenter | Anchor::TopRight => margin,
                Anchor::BottomLeft | Anchor::BottomCenter | Anchor::BottomRight => height - margin,
                Anchor::LeftCenter => margin,
                Anchor::RightCenter => width - margin,
            };
            for &index in members {
                let entry = &self.entries[index];
                let size = entry.plugin.active_size(state);
                if size.w <= 0.0 || size.h <= 0.0 {
                    self.entries[index].rect = Rect::default();
                    continue;
                }
                let w = size.w.min(width - margin * 2.0).max(1.0);
                let h = size.h.min(height - margin * 2.0).max(1.0);

                let cross_x = match anchor {
                    Anchor::TopLeft | Anchor::BottomLeft => margin,
                    Anchor::TopRight | Anchor::BottomRight => width - margin - w,
                    Anchor::TopCenter | Anchor::BottomCenter => (width - w) * 0.5,
                    Anchor::LeftCenter | Anchor::RightCenter => (width - w) * 0.5,
                };
                let cross_y = match anchor {
                    Anchor::LeftCenter | Anchor::RightCenter => (height - h) * 0.5,
                    _ => 0.0,
                };

                let (rx, ry) = match anchor {
                    Anchor::TopLeft | Anchor::TopCenter | Anchor::TopRight => (cross_x, cursor),
                    Anchor::BottomLeft | Anchor::BottomCenter | Anchor::BottomRight => {
                        (cross_x, cursor - h)
                    }
                    Anchor::LeftCenter => (cursor, cross_y),
                    Anchor::RightCenter => (cursor - w, cross_y),
                };
                let mut rect = Rect::new(rx, ry, w, h);

                // Collision push: advance the cursor past the colliding
                // overlay along the stacking axis, then clamp inside bounds.
                let mut attempts = 0;
                while let Some(other) = placed.iter().copied().find(|r| r.intersects(rect)) {
                    attempts += 1;
                    if attempts > 64 {
                        break;
                    }
                    match anchor {
                        Anchor::TopLeft | Anchor::TopCenter | Anchor::TopRight => {
                            cursor = other.bottom() + gap;
                            rect.y = cursor;
                        }
                        Anchor::BottomLeft | Anchor::BottomCenter | Anchor::BottomRight => {
                            cursor = other.y - gap;
                            rect.y = cursor - h;
                        }
                        Anchor::LeftCenter => {
                            cursor = other.right() + gap;
                            rect.x = cursor;
                        }
                        Anchor::RightCenter => {
                            cursor = other.x - gap;
                            rect.x = cursor - w;
                        }
                    }
                }

                // Clamp inside the window.
                let max_x = (width - w).max(margin);
                let max_y = (height - h).max(margin);
                rect.x = rect.x.clamp(margin, max_x);
                rect.y = rect.y.clamp(margin, max_y);

                self.entries[index].rect = rect;
                placed.push(rect);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Palette helpers (mirrors the engine dark/light theme)
// ---------------------------------------------------------------------------

fn rgba(r: u8, g: u8, b: u8, a: u8) -> [f32; 4] {
    [
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b) / 255.0,
        f32::from(a) / 255.0,
    ]
}

struct Pal {
    text: [f32; 4],
    muted: [f32; 4],
    accent: [f32; 4],
    accent2: [f32; 4],
    card: [f32; 4],
    border: [f32; 4],
    ghost: [f32; 4],
    on_accent: [f32; 4],
}

fn pal(state: &UiState) -> Pal {
    if state.dark {
        Pal {
            text: rgba(232, 238, 252, 255),
            muted: rgba(156, 170, 198, 255),
            accent: rgba(91, 157, 255, 255),
            accent2: rgba(61, 219, 160, 255),
            card: rgba(255, 255, 255, 18),
            border: rgba(255, 255, 255, 34),
            ghost: rgba(255, 255, 255, 16),
            on_accent: rgba(8, 16, 32, 255),
        }
    } else {
        Pal {
            text: rgba(20, 28, 48, 255),
            muted: rgba(84, 98, 128, 255),
            accent: rgba(37, 110, 230, 255),
            accent2: rgba(16, 158, 114, 255),
            card: rgba(255, 255, 255, 150),
            border: rgba(120, 140, 180, 72),
            ghost: rgba(20, 40, 90, 16),
            on_accent: rgba(255, 255, 255, 255),
        }
    }
}

/// Pushes a short toast message into the shared state (also rendered by the
/// built-in overlay).
fn push_toast(state: &mut UiState, message: String) {
    state.toast = Some(message);
    state.toast_until = state.time + 2.6;
}

// ---------------------------------------------------------------------------
// Built-in 1: floating ball with satellite buttons
// ---------------------------------------------------------------------------

/// Floating action ball: a main circle that fans out satellite buttons when
/// expanded. Anchor: bottom-right.
pub struct FloatingBall {
    expanded: bool,
    satellites: [(&'static str, [f32; 4]); 3],
}

impl FloatingBall {
    /// Creates a collapsed floating ball.
    #[must_use]
    pub fn new() -> Self {
        Self {
            expanded: false,
            satellites: [
                ("菜单", rgba(91, 157, 255, 255)),
                ("通知", rgba(61, 219, 160, 255)),
                ("主题", rgba(255, 176, 92, 255)),
            ],
        }
    }

    /// Whether the ball currently shows its satellites.
    #[must_use]
    pub fn is_expanded(&self) -> bool {
        self.expanded
    }
}

impl Default for FloatingBall {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for FloatingBall {
    fn name(&self) -> &str {
        "orb"
    }

    fn anchor(&self) -> Anchor {
        Anchor::BottomRight
    }

    fn size(&self) -> Size {
        Size::new(56.0, 56.0)
    }

    fn draw(&mut self, cx: &mut PluginCtx<'_>) {
        let pal = pal(cx.state);
        let seat = cx.rect_seat();
        let center = (seat.x + seat.w * 0.5, seat.y + seat.h * 0.5);
        let main_radius = 24.0;

        let main_rect = Rect::new(
            center.0 - main_radius,
            center.1 - main_radius,
            main_radius * 2.0,
            main_radius * 2.0,
        );
        if cx.hit(main_rect) {
            self.expanded = !self.expanded;
        }

        // Satellite fan above-left of the main ball.
        let satellite_radius = 18.0;
        let directions: [(f32, f32); 3] = [(-0.72, -0.72), (0.0, -1.0), (0.72, -0.72)];
        if self.expanded {
            for (index, (label, color)) in self.satellites.iter().enumerate() {
                let (dx, dy) = directions[index];
                let sx = center.0 + dx * (main_radius + satellite_radius + 6.0);
                let sy = center.1 + dy * (main_radius + satellite_radius + 6.0);
                let sat_rect = Rect::new(
                    sx - satellite_radius,
                    sy - satellite_radius,
                    satellite_radius * 2.0,
                    satellite_radius * 2.0,
                );
                let hovered = cx.hover(sat_rect);
                cx.painter.rect(
                    sat_rect.x,
                    sat_rect.y,
                    sat_rect.w,
                    sat_rect.h,
                    satellite_radius,
                    if hovered { pal.ghost } else { *color },
                );
                let px = 11u32;
                let text_w = cx.painter.text_width(label, px, true);
                cx.painter.text(
                    sx - text_w * 0.5,
                    sy - px as f32 * 0.55,
                    label,
                    px,
                    true,
                    pal.on_accent,
                );
                if cx.hit(sat_rect) {
                    push_toast(cx.state, format!("悬浮球 · {label}"));
                }
            }
        }

        // Main ball on top of the satellites.
        cx.painter.rect(
            main_rect.x,
            main_rect.y,
            main_rect.w,
            main_rect.h,
            main_radius,
            pal.accent,
        );
        let glyph = if self.expanded { "×" } else { "+" };
        let px = 22u32;
        let glyph_w = cx.painter.text_width(glyph, px, true);
        cx.painter.text(
            center.0 - glyph_w * 0.5,
            center.1 - px as f32 * 0.55,
            glyph,
            px,
            true,
            pal.on_accent,
        );
    }
}

// ---------------------------------------------------------------------------
// Built-in 2: dock
// ---------------------------------------------------------------------------

/// Bottom-centre dock with five icon buttons. Hover enlarges the icon; click
/// raises a toast.
pub struct Dock {
    items: [(&'static str, &'static str); 5],
}

impl Dock {
    /// Creates a dock with the default five entries.
    #[must_use]
    pub fn new() -> Self {
        Self {
            items: [
                ("首页", "⌂"),
                ("文件", "▤"),
                ("搜索", "⌕"),
                ("收藏", "☆"),
                ("设置", "⚙"),
            ],
        }
    }
}

impl Default for Dock {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for Dock {
    fn name(&self) -> &str {
        "dock"
    }

    fn anchor(&self) -> Anchor {
        Anchor::BottomCenter
    }

    fn size(&self) -> Size {
        Size::new(300.0, 56.0)
    }

    fn draw(&mut self, cx: &mut PluginCtx<'_>) {
        let pal = pal(cx.state);
        let seat = cx.rect_seat();
        let count = self.items.len();
        let slot_w = seat.w / count as f32;
        let icon_radius = 18.0;

        for (index, (label, glyph)) in self.items.iter().enumerate() {
            let cx_center = seat.x + slot_w * (index as f32 + 0.5);
            let cy_center = seat.y + seat.h * 0.5;
            let hovered = cx.hover(Rect::new(
                cx_center - slot_w * 0.5,
                seat.y,
                slot_w,
                seat.h,
            ));
            let radius = if hovered { icon_radius * 1.22 } else { icon_radius };
            let rect = Rect::new(cx_center - radius, cy_center - radius, radius * 2.0, radius * 2.0);
            cx.painter.rect(rect.x, rect.y, rect.w, rect.h, radius, pal.ghost);
            let px = 18u32;
            let glyph_w = cx.painter.text_width(glyph, px, false);
            cx.painter.text(
                cx_center - glyph_w * 0.5,
                cy_center - px as f32 * 0.55,
                glyph,
                px,
                false,
                pal.text,
            );
            if hovered {
                let label_w = cx.painter.text_width(label, 11, true);
                let tip_w = label_w + 16.0;
                let tip_x = (cx_center - tip_w * 0.5).clamp(seat.x, seat.x + seat.w - tip_w);
                let tip_y = seat.y - 30.0;
                cx.painter.rect(tip_x, tip_y, tip_w, 22.0, 8.0, pal.card);
                cx.painter.stroke(tip_x, tip_y, tip_w, 22.0, 8.0, 1.0, pal.border);
                cx.painter.text(tip_x + 8.0, tip_y + 5.0, label, 11, true, pal.text);
            }
            if cx.hit(Rect::new(cx_center - slot_w * 0.5, seat.y, slot_w, seat.h)) {
                push_toast(cx.state, format!("Dock · {label}"));
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Built-in 3: media playback bar
// ---------------------------------------------------------------------------

/// Bottom-left media card: rotating disc, animated equaliser bars and a
/// play/pause button.
pub struct MediaBar {
    playing: bool,
    track: usize,
    elapsed: f32,
    last_time: Option<f32>,
    tracks: [(&'static str, &'static str); 2],
}

impl MediaBar {
    /// Creates a paused media bar on the first track.
    #[must_use]
    pub fn new() -> Self {
        Self {
            playing: false,
            track: 0,
            elapsed: 0.0,
            last_time: None,
            tracks: [("夜航星", "离线 · 3.2 MB"), ("晚风吹", "离线 · 2.8 MB")],
        }
    }

    /// Whether playback is running.
    #[must_use]
    pub fn is_playing(&self) -> bool {
        self.playing
    }
}

impl Default for MediaBar {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for MediaBar {
    fn name(&self) -> &str {
        "media"
    }

    fn anchor(&self) -> Anchor {
        Anchor::BottomLeft
    }

    fn size(&self) -> Size {
        Size::new(264.0, 76.0)
    }

    fn draw(&mut self, cx: &mut PluginCtx<'_>) {
        let pal = pal(cx.state);
        let seat = cx.rect_seat();
        let dt = match self.last_time {
            Some(prev) => (cx.time - prev).max(0.0),
            None => 0.0,
        };
        self.last_time = Some(cx.time);
        if self.playing {
            self.elapsed += dt;
        }

        // Card background.
        cx.painter.rect(seat.x, seat.y, seat.w, seat.h, 16.0, pal.card);
        cx.painter.stroke(seat.x, seat.y, seat.w, seat.h, 16.0, 1.0, pal.border);

        // Rotating disc.
        let disc_radius = 22.0;
        let disc_x = seat.x + 18.0;
        let disc_y = seat.y + seat.h * 0.5;
        let disc_rect = Rect::new(disc_x - disc_radius, disc_y - disc_radius, disc_radius * 2.0, disc_radius * 2.0);
        cx.painter.rect(disc_rect.x, disc_rect.y, disc_rect.w, disc_rect.h, disc_radius, pal.accent);
        cx.painter.rect(disc_x - 6.0, disc_y - 6.0, 12.0, 12.0, 6.0, pal.on_accent);
        if cx.hit(disc_rect) {
            self.track = (self.track + 1) % self.tracks.len();
            self.elapsed = 0.0;
        }

        // Title / artist.
        let (title, artist) = self.tracks[self.track];
        let text_x = disc_x + disc_radius + 12.0;
        cx.painter.text(text_x, seat.y + 16.0, title, 14, true, pal.text);
        cx.painter.text(text_x, seat.y + 38.0, artist, 11, false, pal.muted);

        // Equaliser bars (animated only while playing).
        let bars = 5;
        let bar_w = 4.0;
        let gap = 3.0;
        let bars_y = seat.y + seat.h - 16.0;
        let bars_x = text_x;
        for index in 0..bars {
            let wave = if self.playing {
                (cx.time * 6.0 + index as f32 * 0.9).sin() * 0.5 + 0.5
            } else {
                0.25
            };
            let bar_h = 4.0 + wave * 10.0;
            cx.painter.rect(
                bars_x + index as f32 * (bar_w + gap),
                bars_y + (14.0 - bar_h),
                bar_w,
                bar_h,
                2.0,
                pal.accent2,
            );
        }

        // Play / pause button on the right.
        let btn_radius = 15.0;
        let btn_x = seat.x + seat.w - 26.0;
        let btn_y = seat.y + seat.h * 0.5;
        let btn_rect = Rect::new(btn_x - btn_radius, btn_y - btn_radius, btn_radius * 2.0, btn_radius * 2.0);
        cx.painter.rect(btn_rect.x, btn_rect.y, btn_rect.w, btn_rect.h, btn_radius, pal.ghost);
        if self.playing {
            cx.painter.rect(btn_x - 6.0, btn_y - 7.0, 4.0, 14.0, 2.0, pal.text);
            cx.painter.rect(btn_x + 2.0, btn_y - 7.0, 4.0, 14.0, 2.0, pal.text);
        } else {
            cx.painter.rect(btn_x - 4.0, btn_y - 7.0, 10.0, 14.0, 2.0, pal.text);
        }
        if cx.hit(btn_rect) {
            self.playing = !self.playing;
        }
    }
}

// ---------------------------------------------------------------------------
// Built-in 4: performance HUD
// ---------------------------------------------------------------------------

/// Top-right performance HUD: FPS, per-frame milliseconds and a short frame-time
/// bar chart.
pub struct PerfHud {
    history: Vec<f32>,
    last_time: Option<f32>,
}

impl PerfHud {
    /// Creates an empty HUD.
    #[must_use]
    pub fn new() -> Self {
        Self {
            history: Vec::with_capacity(24),
            last_time: None,
        }
    }

    /// Recorded frame-time samples (ms), newest last.
    #[must_use]
    pub fn history(&self) -> &[f32] {
        &self.history
    }
}

impl Default for PerfHud {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for PerfHud {
    fn name(&self) -> &str {
        "hud"
    }

    fn anchor(&self) -> Anchor {
        Anchor::TopRight
    }

    fn size(&self) -> Size {
        Size::new(196.0, 116.0)
    }

    fn draw(&mut self, cx: &mut PluginCtx<'_>) {
        let pal = pal(cx.state);
        let seat = cx.rect_seat();

        let dt = match self.last_time {
            Some(prev) => (cx.time - prev).max(0.0001),
            None => 0.016,
        };
        self.last_time = Some(cx.time);
        self.history.push(dt * 1000.0);
        if self.history.len() > 24 {
            self.history.remove(0);
        }

        cx.painter.rect(seat.x, seat.y, seat.w, seat.h, 16.0, pal.card);
        cx.painter.stroke(seat.x, seat.y, seat.w, seat.h, 16.0, 1.0, pal.border);

        let fps = 1.0 / dt;
        let max_ms = self.history.iter().copied().fold(0.0f32, f32::max);
        let avg_ms = self.history.iter().copied().sum::<f32>() / self.history.len() as f32;

        cx.painter.text(seat.x + 16.0, seat.y + 14.0, "FPS", 11, true, pal.muted);
        cx.painter.text(seat.x + 56.0, seat.y + 10.0, &format!("{fps:.0}"), 22, true, pal.text);
        cx.painter.text(
            seat.x + 16.0,
            seat.y + 42.0,
            &format!("帧 {avg_ms:.1} ms · 峰值 {max_ms:.1}"),
            11,
            false,
            pal.muted,
        );

        // Frame-time bar chart along the bottom of the card.
        let chart_x = seat.x + 16.0;
        let chart_y = seat.y + seat.h - 26.0;
        let chart_w = seat.w - 32.0;
        let chart_h = 16.0;
        let bars = self.history.len();
        let bar_w = (chart_w / 24.0).max(2.0);
        for (index, sample) in self.history.iter().enumerate() {
            let height = (sample / 16.0).clamp(0.0, 1.0) * chart_h;
            let x = chart_x + index as f32 * bar_w;
            cx.painter.rect(x, chart_y + (chart_h - height), bar_w - 1.0, height, 2.0, pal.accent2);
        }
        let _ = bars;
    }
}

// ---------------------------------------------------------------------------
// Built-in 5: notification centre (toast list)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct Note {
    title: String,
    body: String,
    until: f32,
}

/// Top-centre notification list: cards appended from the shared toast state,
/// kept to a maximum of four and faded out near expiry.
pub struct NotificationCenter {
    notes: Vec<Note>,
    last_toast: Option<String>,
}

impl NotificationCenter {
    /// Creates an empty notification centre.
    #[must_use]
    pub fn new() -> Self {
        Self {
            notes: Vec::new(),
            last_toast: None,
        }
    }

    /// Appends a notification directly (bypassing the shared toast state).
    pub fn push(&mut self, title: impl Into<String>, body: impl Into<String>, now: f32, ttl: f32) {
        self.notes.push(Note {
            title: title.into(),
            body: body.into(),
            until: now + ttl,
        });
        if self.notes.len() > 4 {
            self.notes.remove(0);
        }
    }

    /// Active notification cards.
    #[must_use]
    pub fn notes(&self) -> &[Note] {
        &self.notes
    }
}

impl Default for NotificationCenter {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for NotificationCenter {
    fn name(&self) -> &str {
        "toast"
    }

    fn anchor(&self) -> Anchor {
        Anchor::TopCenter
    }

    fn size(&self) -> Size {
        Size::new(300.0, 170.0)
    }

    fn active_size(&self, state: &UiState) -> Size {
        let card_h = 38.0;
        let gap = 8.0;
        let live = self.notes.iter().filter(|note| note.until > state.time).count();
        let pending = usize::from(
            state.toast.is_some() && self.last_toast.as_deref() != state.toast.as_deref(),
        );
        let total = (live + pending).min(4);
        if total == 0 {
            Size::new(0.0, 0.0)
        } else {
            Size::new(300.0, total as f32 * (card_h + gap) - gap)
        }
    }

    fn draw(&mut self, cx: &mut PluginCtx<'_>) {
        let pal = pal(cx.state);
        let seat = cx.rect_seat();

        // Mirror the shared single toast into the list.
        if let Some(message) = cx.state.toast.clone() {
            if self.last_toast.as_deref() != Some(message.as_str()) {
                self.push("通知", message.clone(), cx.time, 3.6);
            }
            self.last_toast = Some(message);
        } else {
            self.last_toast = None;
        }

        // Drop expired notes.
        self.notes.retain(|note| note.until > cx.time);

        let card_h = 38.0;
        let gap = 8.0;
        for (index, note) in self.notes.iter().enumerate() {
            let y = seat.y + index as f32 * (card_h + gap);
            let remaining = note.until - cx.time;
            let fade = (remaining / 0.35).clamp(0.0, 1.0);
            let previous = cx.painter.alpha;
            cx.painter.alpha = previous * fade;
            cx.painter.rect(seat.x, y, seat.w, card_h, 12.0, pal.card);
            cx.painter.stroke(seat.x, y, seat.w, card_h, 12.0, 1.0, pal.border);
            cx.painter.text(seat.x + 14.0, y + 8.0, &note.title, 12, true, pal.accent);
            cx.painter.text(seat.x + 14.0, y + 23.0, &note.body, 11, false, pal.text);
            cx.painter.alpha = previous;
        }
    }
}

// ---------------------------------------------------------------------------
// Built-in factory map
// ---------------------------------------------------------------------------

fn builtin_factories() -> HashMap<&'static str, fn() -> Box<dyn Plugin>> {
    let mut map: HashMap<&'static str, fn() -> Box<dyn Plugin>> = HashMap::new();
    map.insert("orb", || Box::new(FloatingBall::new()));
    map.insert("dock", || Box::new(Dock::new()));
    map.insert("media", || Box::new(MediaBar::new()));
    map.insert("hud", || Box::new(PerfHud::new()));
    map.insert("toast", || Box::new(NotificationCenter::new()));
    map
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::layout::fire;

    struct TestPlugin {
        name: &'static str,
        anchor: Anchor,
        size: Size,
        slot: usize,
    }

    impl Plugin for TestPlugin {
        fn name(&self) -> &str {
            self.name
        }
        fn anchor(&self) -> Anchor {
            self.anchor
        }
        fn slot(&self) -> usize {
            self.slot
        }
        fn size(&self) -> Size {
            self.size
        }
        fn draw(&mut self, _cx: &mut PluginCtx<'_>) {}
    }

    #[test]
    fn register_and_unregister_roundtrip() {
        let mut registry = Plugins::empty();
        let plugin = Box::new(TestPlugin {
            name: "alpha",
            anchor: Anchor::TopLeft,
            size: Size::new(40.0, 40.0),
            slot: 0,
        });
        registry.register(plugin);
        assert!(registry.is_registered("alpha"));
        assert_eq!(registry.names(), vec!["alpha"]);
        assert!(registry.unregister("alpha"));
        assert!(registry.is_empty());
        assert!(!registry.unregister("alpha"));
    }

    #[test]
    fn duplicate_register_does_not_duplicate() {
        let mut registry = Plugins::empty();
        for _ in 0..2 {
            registry.register(Box::new(TestPlugin {
                name: "alpha",
                anchor: Anchor::TopLeft,
                size: Size::new(40.0, 40.0),
                slot: 0,
            }));
        }
        assert_eq!(registry.len(), 1);
    }

    #[test]
    fn same_anchor_plugins_do_not_overlap() {
        let mut registry = Plugins::empty();
        registry.gap = 12.0;
        registry.register(Box::new(TestPlugin {
            name: "ball",
            anchor: Anchor::BottomRight,
            size: Size::new(56.0, 56.0),
            slot: 0,
        }));
        registry.register(Box::new(TestPlugin {
            name: "panel",
            anchor: Anchor::BottomRight,
            size: Size::new(200.0, 60.0),
            slot: 1,
        }));
        registry.resolve(800.0, 600.0, &UiState::default());
        let ball = registry.rect_of("ball").unwrap();
        let panel = registry.rect_of("panel").unwrap();
        assert!(!ball.intersects(panel));
        // Stacked vertically: panel sits above the ball.
        assert!(panel.bottom() <= ball.y + 1.0);
    }

    #[test]
    fn anchor_resolution_hits_the_edges() {
        let mut registry = Plugins::empty();
        registry.register(Box::new(TestPlugin {
            name: "tl",
            anchor: Anchor::TopLeft,
            size: Size::new(40.0, 40.0),
            slot: 0,
        }));
        registry.register(Box::new(TestPlugin {
            name: "br",
            anchor: Anchor::BottomRight,
            size: Size::new(40.0, 40.0),
            slot: 0,
        }));
        registry.resolve(800.0, 600.0, &UiState::default());
        let tl = registry.rect_of("tl").unwrap();
        let br = registry.rect_of("br").unwrap();
        assert!((tl.x - 16.0).abs() < 0.5 && (tl.y - 16.0).abs() < 0.5);
        assert!((br.right() - 784.0).abs() < 0.5 && (br.bottom() - 584.0).abs() < 0.5);
    }

    #[test]
    fn hit_test_picks_topmost_containing_plugin() {
        let mut registry = Plugins::empty();
        registry.register(Box::new(TestPlugin {
            name: "a",
            anchor: Anchor::TopLeft,
            size: Size::new(100.0, 100.0),
            slot: 0,
        }));
        registry.register(Box::new(TestPlugin {
            name: "b",
            anchor: Anchor::TopLeft,
            size: Size::new(100.0, 100.0),
            slot: 1,
        }));
        registry.resolve(800.0, 600.0, &UiState::default());
        let a = registry.rect_of("a").unwrap();
        let b = registry.rect_of("b").unwrap();
        // Later entry is pushed below the first one; seats do not overlap.
        assert!(!a.intersects(b));
        assert!(b.y >= a.bottom() - 0.5);
        // Hit test returns the seat owning the probe point; the later entry
        // stays on top where seats ever overlap.
        assert_eq!(registry.hit_test(50.0, a.y + 10.0), Some("a"));
        assert_eq!(registry.hit_test(50.0, b.y + 10.0), Some("b"));
        assert_eq!(registry.hit_test(790.0, 590.0), None);
    }

    #[test]
    fn builtin_registry_has_five_plugins() {
        let registry = Plugins::builtin();
        assert_eq!(registry.len(), 5);
        assert_eq!(
            registry.names(),
            vec!["dock", "hud", "media", "orb", "toast"]
        );
    }

    #[test]
    fn register_named_unknown_returns_false() {
        let mut registry = Plugins::builtin();
        assert!(!registry.register_named("nope"));
        assert!(registry.register_named("orb"));
        assert!(registry.is_registered("orb"));
    }

    #[test]
    fn fire_queues_register_and_unregister() {
        let mut state = UiState::default();
        fire(&mut state, "plugin:register=orb");
        assert_eq!(state.plugin_cmds, vec![PluginCmd::Register("orb".into())]);
        fire(&mut state, "plugin:unregister=media");
        assert_eq!(
            state.plugin_cmds,
            vec![
                PluginCmd::Register("orb".into()),
                PluginCmd::Unregister("media".into())
            ]
        );
        fire(&mut state, "plugin:toggle=hud");
        assert_eq!(
            state.plugin_cmds.last(),
            Some(&PluginCmd::Toggle("hud".into()))
        );
    }

    #[test]
    fn pre_pass_consumes_press_for_topmost() {
        let mut registry = Plugins::empty();
        registry.register(Box::new(TestPlugin {
            name: "a",
            anchor: Anchor::TopLeft,
            size: Size::new(100.0, 100.0),
            slot: 0,
        }));
        registry.register(Box::new(TestPlugin {
            name: "b",
            anchor: Anchor::TopLeft,
            size: Size::new(100.0, 100.0),
            slot: 1,
        }));
        registry.resolve(800.0, 600.0, &UiState::default());
        let b = registry.rect_of("b").unwrap();
        let mut state = UiState::default();
        state.pressed = true;
        state.mouse = (b.x + 10.0, b.y + 10.0);
        registry.pre_pass(&mut state);
        assert!(!state.pressed);
        assert!(registry.is_hit("b"));
        assert!(!registry.is_hit("a"));
    }

    #[test]
    fn apply_pending_installs_and_removes() {        let mut registry = Plugins::builtin();
        let mut state = UiState::default();
        state.plugin_cmds.push(PluginCmd::Unregister("orb".into()));
        state.plugin_cmds.push(PluginCmd::Register("dock".into()));
        state.plugin_cmds.push(PluginCmd::Toggle("hud".into()));
        registry.apply_pending(&mut state);
        assert!(!registry.is_registered("orb"));
        assert!(registry.is_registered("dock"));
        assert!(!registry.is_registered("hud"));
        assert!(state.plugin_cmds.is_empty());
    }
    #[test]
    fn empty_notification_seat_does_not_swallow_clicks() {
        let mut registry = Plugins::builtin();
        let mut state = UiState::default();
        registry.resolve(800.0, 600.0, &state);
        // The top-centre seat is empty, so the page underneath stays clickable.
        assert!(registry.hit_test(400.0, 40.0).is_none());
        state.time = 1.0;
        state.toast = Some("hello".to_owned());
        registry.resolve(800.0, 600.0, &state);
        assert_eq!(registry.hit_test(400.0, 40.0), Some("toast"));
        // With a toast the seat hits, consumes the press and is only one card tall.
        state.mouse = (400.0, 40.0);
        state.pressed = true;
        registry.pre_pass(&mut state);
        assert!(!state.pressed);
        let rect = registry.rect_of("toast").expect("toast seat");
        assert_eq!(rect.h, 38.0);
    }

}
