//! Declarative layout + painting on the self-written painter, with built-in
//! dark/light palette, `{{var}}` bindings and declarative `on_click` actions
//! (`increment:key`, `set:key=value`, `toast:title|body`, `nav:page`,
//! `theme:toggle`, `bg:next`, …).
//!
//! Layout features added in 0.2 (workstream WS01):
//!
//! * **Scroll containers** (`NodeKind::Scroll`, plus auto-degraded `Column` /
//!   `Row` / page roots): viewport clipping through `Painter::push_clip`
//!   (hardware scissor rects clip both SDF rects and glyph quads), wheel
//!   offset with inertial spring (`engine::scroll`), draggable thin scrollbar.
//! * **Flexible children**: `grow`, `weight`, `shrink`, `min` / `max`
//!   (`min_width`/`min_height`/`max_width`/`max_height` take precedence).
//!   When the window shrinks, `shrink`able children are compressed first down
//!   to their `min`; if they still overflow, the container degrades into a
//!   scrollable viewport so nothing becomes unreachable.
//! * **Responsive scaling**: root attributes `scale`, `font_scale` and
//!   `responsive="true"` (with optional `base_width` / `base_height`,
//!   default 1180×784) scale text, control heights, padding and spacing.
//!   `RSUI_CORE_SCALE` and the DPI scale multiply the result.
#![allow(unsafe_code)]

use crate::engine::anim;
use crate::engine::controls;
use crate::engine::input;
use crate::engine::painter::Painter;
use crate::engine::plugin::PluginCmd;
use crate::engine::scroll::{ScrollStore, BAR_WIDTH};
use crate::window_fx::Backdrop;
use crate::{Node, NodeKind};
use std::borrow::Cow;
use std::collections::HashMap;

/// Design viewport used by `responsive="true"` when `base_width` is absent.
pub const DESIGN_WIDTH: f32 = 1180.0;
/// Design viewport used by `responsive="true"` when `base_height` is absent.
pub const DESIGN_HEIGHT: f32 = 784.0;

/// Mutable UI state owned by the engine loop (cheap to clone per frame).
#[derive(Clone, Debug)]
pub struct UiState {
    pub vars: HashMap<String, String>,
    pub mouse: (f32, f32),
    /// Mouse went down and no widget consumed the click yet.
    pub pressed: bool,
    /// True between WM_LBUTTONDOWN and WM_LBUTTONUP (scrollbar drags).
    pub pointer_down: bool,
    pub wheel: f32,
    pub toast: Option<String>,
    /// Animation clock at which the toast disappears.
    pub toast_until: f32,
    /// Animation clock at which the toast appeared (drives the slide-in effect).
    pub toast_started: f32,
    /// Page requested by a `nav:<name>` action; consumed by the app host.
    pub nav: Option<String>,
    /// Parsed `sys:*` actions waiting for the app host to dispatch on the next
    /// frame (background thread by default).
    pub pending_sys: Vec<crate::engine::system::SysRequest>,
    /// Seconds since the app started.
    pub time: f32,
    /// Seconds since the previous frame (clamped to 0.1 s).
    pub dt: f32,
    /// Effective layout scale for this frame: root `scale` × `font_scale` ×
    /// `responsive` ratio × DPI scale × `RSUI_CORE_SCALE`.
    pub scale: f32,
    /// Window DPI / 96 (updated from WM_DPICHANGED / `GetDpiForWindow`).
    pub dpi_scale: f32,
    /// Physical client-area size of the window in px.
    pub viewport: (f32, f32),
    /// Scroll offsets / physics of every scroll container, keyed by node.
    pub scrolls: ScrollStore,
    /// Built-in dark/light mode (toggled by `theme:toggle`).
    pub dark: bool,
    /// Automatic inverse thin outline behind all text (on by default).
    pub auto_contrast: bool,
    /// Background variant: 0 aurora, 1 plain, 2 dusk (`bg:next` cycles).
    pub bg_variant: u8,
    /// Background spec request raised by a `bg:<...>` action; consumed by the
    /// app host each frame (see `media::parse_bg_spec`).
    pub bg_request: Option<String>,
    pub hovers: u32,
    pub clicks: u32,
    pub transitions: u32,
    /// Bind key of the currently focused text field (`None` = body focus).
    pub focus: Option<String>,
    /// Bind keys of editable fields in layout order, rebuilt every frame so
    /// Tab / Shift+Tab can cycle focus deterministically.
    pub focusables: Vec<String>,
    /// Per-field editor state (caret / selection), keyed by `bind`.
    pub edits: HashMap<String, input::Editor>,
    /// Opened combo box (id / bind / rect / choices). `None` when closed.
    pub open_combo: Option<controls::OpenCombo>,
    /// Opened menu bar dropdown.
    pub open_menu: Option<controls::OpenMenu>,
    /// Right-click context menu anchored at the cursor.
    pub context_menu: Option<controls::ContextMenu>,
    /// Tooltip dwell tracking for the currently hovered widget.
    pub tooltip: Option<controls::TooltipState>,
    /// Pending right press `(x, y)` awaiting a hit-tested context node.
    pub right_pending: Option<(f32, f32)>,
    /// Active drag on a [`NodeKind::DragValue`].
    pub drag: Option<controls::DragActive>,
    /// Modal dialogs deferred to the overlay pass.
    pub deferred_dialogs: Vec<controls::DialogDesc>,
    /// Pending plugin register/unregister/toggle commands, drained by the app
    /// host at the start of each frame.
    pub plugin_cmds: Vec<PluginCmd>,
}

impl Default for UiState {
    fn default() -> Self {
        let mut vars = HashMap::new();
        vars.insert("load".into(), "55".into());
        vars.insert("clicks".into(), "0".into());
        vars.insert("query".into(), "".into());
        vars.insert("auto_apply".into(), "true".into());
        Self {
            vars,
            mouse: (-1.0, -1.0),
            pressed: false,
            pointer_down: false,
            wheel: 0.0,
            toast: None,
            toast_until: 0.0,
            toast_started: 0.0,
            nav: None,
            pending_sys: Vec::new(),
            time: 0.0,
            dt: 0.0,
            scale: 1.0,
            dpi_scale: 1.0,
            viewport: (DESIGN_WIDTH, DESIGN_HEIGHT),
            scrolls: ScrollStore::default(),
            dark: true,
            auto_contrast: true,
            bg_variant: 0,
            bg_request: None,
            hovers: 0,
            clicks: 0,
            transitions: 0,
            focus: None,
            focusables: Vec::new(),
            edits: HashMap::new(),
            open_combo: None,
            open_menu: None,
            context_menu: None,
            tooltip: None,
            right_pending: None,
            drag: None,
            deferred_dialogs: Vec::new(),
            plugin_cmds: Vec::new(),
        }
    }
}

fn rgba(r: u8, g: u8, b: u8, a: u8) -> [f32; 4] {
    [
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b) / 255.0,
        f32::from(a) / 255.0,
    ]
}

/// Theme palette selected from [`UiState::dark`].
pub(crate) struct Palette {
    pub(crate) text: [f32; 4],
    pub(crate) muted: [f32; 4],
    pub(crate) accent: [f32; 4],
    pub(crate) accent_hover: [f32; 4],
    pub(crate) accent2: [f32; 4],
    pub(crate) line: [f32; 4],
    pub(crate) card: [f32; 4],
    pub(crate) card_border: [f32; 4],
    pub(crate) ghost: [f32; 4],
    pub(crate) ghost_hover: [f32; 4],
    pub(crate) track: [f32; 4],
    pub(crate) input_bg: [f32; 4],
    pub(crate) knob: [f32; 4],
    pub(crate) on_accent: [f32; 4],
    pub(crate) chip_bg: [f32; 4],
}

pub(crate) fn palette(state: &UiState) -> Palette {
    if state.dark {
        Palette {
            text: rgba(232, 238, 252, 255),
            muted: rgba(156, 170, 198, 255),
            accent: rgba(91, 157, 255, 255),
            accent_hover: rgba(124, 178, 255, 255),
            accent2: rgba(61, 219, 160, 255),
            line: rgba(52, 66, 98, 255),
            card: rgba(255, 255, 255, 18),
            card_border: rgba(255, 255, 255, 34),
            ghost: rgba(255, 255, 255, 16),
            ghost_hover: rgba(255, 255, 255, 40),
            track: rgba(42, 53, 80, 255),
            input_bg: rgba(10, 15, 26, 255),
            knob: rgba(232, 238, 252, 255),
            on_accent: rgba(8, 16, 32, 255),
            chip_bg: rgba(91, 157, 255, 66),
        }
    } else {
        Palette {
            text: rgba(20, 28, 48, 255),
            muted: rgba(84, 98, 128, 255),
            accent: rgba(37, 110, 230, 255),
            accent_hover: rgba(60, 130, 245, 255),
            accent2: rgba(16, 158, 114, 255),
            line: rgba(180, 194, 220, 255),
            card: rgba(255, 255, 255, 150),
            card_border: rgba(120, 140, 180, 72),
            ghost: rgba(20, 40, 90, 16),
            ghost_hover: rgba(20, 40, 90, 36),
            track: rgba(196, 208, 230, 255),
            input_bg: rgba(255, 255, 255, 225),
            knob: rgba(255, 255, 255, 255),
            on_accent: rgba(255, 255, 255, 255),
            chip_bg: rgba(37, 110, 230, 48),
        }
    }
}

/// Named palette colours and `#rrggbb[aa]` literals. Named colours follow the
/// active dark/light theme; hex literals stay literal.
pub fn color(spec: &str) -> Option<[f32; 4]> {
    let hex = spec.strip_prefix('#');
    if let Some(hex) = hex {
        let value = u32::from_str_radix(hex, 16).ok()?;
        return match hex.len() {
            6 => Some(rgba(
                (value >> 16) as u8,
                (value >> 8) as u8,
                value as u8,
                255,
            )),
            8 => Some(rgba(
                (value >> 24) as u8,
                (value >> 16) as u8,
                (value >> 8) as u8,
                value as u8,
            )),
            _ => None,
        };
    }
    Some(match spec {
        "accent" => rgba(91, 157, 255, 255),
        "accent2" => rgba(61, 219, 160, 255),
        "surface" => rgba(255, 255, 255, 28),
        "muted" => rgba(156, 170, 198, 255),
        "text" => rgba(232, 238, 252, 255),
        "danger" => rgba(255, 107, 122, 255),
        "transparent" | "none" => rgba(0, 0, 0, 0),
        _ => return None,
    })
}

pub(crate) fn attr<'n>(node: &'n Node, key: &str) -> Option<&'n str> {
    node.attributes.get(key).map(String::as_str)
}

pub(crate) fn num(node: &Node, key: &str, default: f32) -> f32 {
    // `number_attr` keeps a per-node OnceLock cache, so hot numeric attributes
    // are parsed once instead of every frame.
    node.number_attr(key).ok().flatten().unwrap_or(default)
}

/// Numeric attribute multiplied by the current UI scale.
fn snum(state: &UiState, node: &Node, key: &str, default: f32) -> f32 {
    num(node, key, default) * state.scale
}

fn has_class(node: &Node, class: &str) -> bool {
    attr(node, "class").is_some_and(|classes| classes.split_whitespace().any(|item| item == class))
}

fn is_true(node: &Node, key: &str) -> bool {
    attr(node, key).is_some_and(|value| matches!(value.trim(), "true" | "1" | "yes" | "on"))
}

/// Declared `height="..."` in px, scaled. `None` when absent / non-numeric.
fn declared_height(state: &UiState, node: &Node) -> Option<f32> {
    node.number_attr("height")
        .ok()
        .flatten()
        .filter(|value| *value >= 0.0 && value.is_finite())
        .map(|value| value * state.scale)
}

/// Declared `width="..."` in px (no `%` suffix), scaled.
fn declared_width(state: &UiState, node: &Node) -> Option<f32> {
    node.number_attr("width")
        .ok()
        .flatten()
        .filter(|value| *value >= 0.0 && value.is_finite())
        .map(|value| value * state.scale)
}

/// Flex grow weight from `grow` (`true` → 1, or a positive number) and
/// `weight="N"` (the larger wins; `0` / absent → no growth).
fn grow_weight(node: &Node) -> f32 {
    let mut weight = 0.0f32;
    if let Some(raw) = attr(node, "grow") {
        let parsed = match raw.trim() {
            "true" | "yes" | "on" => 1.0,
            "false" | "no" | "off" | "" => 0.0,
            other => other.parse::<f32>().unwrap_or(0.0),
        };
        if parsed > 0.0 {
            weight = weight.max(parsed);
        }
    }
    if let Some(parsed) = attr(node, "weight").and_then(|raw| raw.trim().parse::<f32>().ok()) {
        if parsed > 0.0 {
            weight = weight.max(parsed);
        }
    }
    weight
}

/// Flex shrink factor from `shrink` (`true` → 1, or a positive number).
fn shrink_factor(node: &Node) -> f32 {
    match attr(node, "shrink") {
        Some(raw) => match raw.trim() {
            "true" | "yes" | "on" => 1.0,
            "false" | "no" | "off" | "" => 0.0,
            other => other.parse::<f32>().unwrap_or(0.0).max(0.0),
        },
        None => 0.0,
    }
}

/// Minimum main-axis size (`min_width` / `min_height`, falling back to `min`),
/// scaled; `0` when undeclared.
fn axis_min(state: &UiState, node: &Node, horizontal: bool) -> f32 {
    let specific = if horizontal { "min_width" } else { "min_height" };
    let mut value = num(node, specific, f32::NAN);
    if !value.is_finite() {
        value = num(node, "min", f32::NAN);
    }
    if value.is_finite() {
        value.max(0.0) * state.scale
    } else {
        0.0
    }
}

/// Maximum main-axis size (`max_width` / `max_height`, falling back to `max`),
/// scaled; infinite when undeclared.
fn axis_max(state: &UiState, node: &Node, horizontal: bool) -> f32 {
    let specific = if horizontal { "max_width" } else { "max_height" };
    let mut value = num(node, specific, f32::NAN);
    if !value.is_finite() {
        value = num(node, "max", f32::NAN);
    }
    if value.is_finite() && value > 0.0 {
        value * state.scale
    } else {
        f32::INFINITY
    }
}

/// Stable per-node key for scroll state: `<prefix>:<id>` or `<prefix>:#<line>`.
fn node_key(prefix: &str, node: &Node) -> String {
    match attr(node, "id") {
        Some(id) if !id.is_empty() => format!("{prefix}:{id}"),
        _ => format!("{prefix}:#{}", node.line),
    }
}

/// Effective UI scale declared on a page root for a `width x height` viewport:
///
/// * `scale="1.25"` — explicit multiplier for every size (text + controls),
/// * `font_scale="1.2"` — same effect (kept as a separate declaration),
/// * `responsive="true"` — `min(width / base_width, height / base_height)`
///   clamped to `[0.5, 2.0]` (`base_width` default 1180, `base_height` 784),
/// * multiplied by `dpi_scale` (DPI / 96).
pub fn responsive_scale(root: &Node, width: f32, height: f32, dpi_scale: f32) -> f32 {
    let mut scale = 1.0f32;
    if let Some(value) = attr(root, "scale").and_then(|raw| raw.trim().parse::<f32>().ok()) {
        if value > 0.05 {
            scale *= value;
        }
    }
    if let Some(value) = attr(root, "font_scale").and_then(|raw| raw.trim().parse::<f32>().ok()) {
        if value > 0.05 {
            scale *= value;
        }
    }
    if is_true(root, "responsive") {
        let base_width = num(root, "base_width", DESIGN_WIDTH).max(1.0);
        let base_height = num(root, "base_height", DESIGN_HEIGHT).max(1.0);
        let ratio = (width / base_width).min(height / base_height);
        scale *= ratio.clamp(0.5, 2.0);
    }
    (scale * dpi_scale.clamp(0.25, 4.0)).clamp(0.25, 4.0)
}

/// Resolves `{{var}}` placeholders against the live state. Borrows the input
/// untouched (no allocation) when there is nothing to substitute.
pub(crate) fn resolve<'a>(text: &'a str, state: &UiState) -> Cow<'a, str> {
    if !text.contains("{{") {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len() + 16);
    let mut rest = text;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        if let Some(end) = after.find("}}") {
            let key = after[..end].trim();
            out.push_str(state.vars.get(key).map(String::as_str).unwrap_or(""));
            rest = &after[end + 2..];
        } else {
            out.push_str("{{");
            rest = after;
            break;
        }
    }
    out.push_str(rest);
    Cow::Owned(out)
}

fn toast(state: &mut UiState, message: String) {
    state.toast = Some(message);
    state.toast_until = state.time + 2.6;
    state.toast_started = state.time;
}

/// Applies declarative actions.
pub fn fire(state: &mut UiState, action: &str) {
    state.clicks += 1;
    if let Some(request) = crate::engine::system::parse(action) {
        state.pending_sys.push(request);
        return;
    }
    let (verb, rest) = action.split_once(':').unwrap_or((action, ""));
    match verb {
        "increment" => {
            let current: i64 = state.vars.get(rest).and_then(|v| v.parse().ok()).unwrap_or(0);
            state.vars.insert(rest.to_owned(), (current + 1).to_string());
        }
        "set" => {
            if let Some((key, value)) = rest.split_once('=') {
                state.vars.insert(key.to_owned(), value.to_owned());
            }
        }
        "toggle" => {
            let current = state
                .vars
                .get(rest)
                .map(|value| value == "true" || value == "1" || value == "on")
                .unwrap_or(false);
            state
                .vars
                .insert(rest.to_owned(), if current { "false" } else { "true" }.to_owned());
        }
        "toast" => {
            let message = rest.split_once('|').map_or(rest, |(_, body)| body);
            toast(state, message.to_owned());
        }
        "nav" => {
            state.nav = Some(rest.to_owned());
        }
        "theme" => match rest {
            "light" => state.dark = false,
            "dark" => state.dark = true,
            _ => state.dark = !state.dark,
        },
        "bg" => {
            let req = match rest {
                "next" | "" => {
                    state.bg_variant = (state.bg_variant + 1) % 3;
                    match state.bg_variant {
                        0 => "aurora",
                        1 => "plain",
                        _ => "dusk",
                    }
                    .to_owned()
                }
                "aurora" => "aurora".to_owned(),
                "plain" => "plain".to_owned(),
                "dusk" => "dusk".to_owned(),
                other => other.to_owned(),
            };
            state.bg_request = Some(req.clone());
            let name = match req.as_str() {
                "aurora" => "aurora 流光",
                "plain" => "plain 纯色",
                "dusk" => "dusk 暮色",
                "image" => "图片",
                "svg" => "SVG 矢量",
                "video" => "视频循环",
                "gradient" => "渐变",
                "custom" => "自定义",
                _ => "背景",
            };
            toast(state, format!("背景 → {name}"));
        }
        "plugin" => {
            let (verb, rest) = rest.split_once('=').unwrap_or((rest, ""));
            match verb {
                "register" => state.plugin_cmds.push(PluginCmd::Register(rest.to_owned())),
                "unregister" => state.plugin_cmds.push(PluginCmd::Unregister(rest.to_owned())),
                "toggle" => state.plugin_cmds.push(PluginCmd::Toggle(rest.to_owned())),
                _ => toast(state, format!("动作：{action}")),
            }
        }
        "backdrop" => {
            let parsed = Backdrop::parse(rest);
            state.vars.insert("backdrop".into(), parsed.name().into());
            toast(state, format!("背景材质 → {}", parsed.name()));
        }
        "heavy" => {
            let (verb, arg) = rest.split_once(':').unwrap_or((rest, ""));
            match verb {
                "load" => {
                    let query = state
                        .vars
                        .get("query")
                        .map(|value| value.trim().to_lowercase())
                        .unwrap_or_default();
                    let titles = [
                        "布局引擎 / 行式缓存",
                        "矢量图标 / 动态加载",
                        "数据表格 / 虚拟滚动",
                        "输入控件 / 中文预编辑",
                        "暗色主题 / 自动对比度",
                        "转场动画 / 旋转缩放",
                        "脚本动作 / 条件绑定",
                        "插件席位 / 通知中心",
                        "GPU 上传 / 环形缓冲",
                        "字体图集 / 自动淘汰",
                    ];
                    let states = ["运行中", "已完成", "排队中", "暂停"];
                    let tones = ["#4ade80", "#60a5fa", "#fbbf24", "#f472b6"];
                    let mut rows = String::new();
                    let mut count = 0usize;
                    for index in 1..=300usize {
                        let title = format!("{} #{index:03}", titles[index % titles.len()]);
                        if !query.is_empty()
                            && !title.to_lowercase().contains(&query)
                            && !format!("h-{index:03}").contains(&query)
                        {
                            continue;
                        }
                        let state_name = states[index % states.len()];
                        let tone = tones[index % tones.len()];
                        if count > 0 {
                            rows.push('\n');
                        }
                        rows.push_str(&format!(
                            "H-{index:03}|{title}|{state_name}|{tone}|{:.1} ms",
                            (index as f32 * 1.7) % 24.0 + 0.4
                        ));
                        count += 1;
                    }
                    state.vars.insert("items".to_owned(), rows);
                    state.vars.insert("rows".to_owned(), count.to_string());
                    state.vars.insert("rows_total".to_owned(), "300".to_owned());
                    toast(state, format!("已生成 {count} 行"));
                }
                "pick" => {
                    state.vars.insert("picked".to_owned(), arg.to_owned());
                    toast(state, format!("已选中 {arg}"));
                }
                _ => {}
            }
        }
        "glass" => {
            let on = !matches!(rest, "off" | "false" | "0" | "none");
            state.vars.insert("glass".into(), if on { "on" } else { "off" }.into());
            toast(state, format!("毛玻璃 → {}", if on { "开" } else { "关" }));
        }
        _ => {}
    }
}

pub(crate) fn inside(state: &UiState, x: f32, y: f32, w: f32, h: f32) -> bool {
    state.mouse.0 >= x && state.mouse.0 <= x + w && state.mouse.1 >= y && state.mouse.1 <= y + h
}

fn hit(state: &mut UiState, x: f32, y: f32, w: f32, h: f32, action: Option<&str>) -> bool {
    let is_inside = inside(state, x, y, w, h);
    if is_inside {
        state.hovers += 1;
        if state.pressed {
            state.pressed = false;
            if let Some(action) = action {
                fire(state, action);
            }
        }
    }
    is_inside
}

/// Counts nodes in a subtree (diagnostics / perf reports).
pub fn node_count(node: &Node) -> usize {
    1 + node.children.iter().map(node_count).sum::<usize>()
}

// ---------------------------------------------------------------------------
// Measurement (used by flexible Row / Column sizing; never paints)
// ---------------------------------------------------------------------------

/// Natural width of `node` when it has no declared `width` (intrinsic size).
pub fn measure_width(painter: &mut Painter, state: &UiState, node: &Node) -> f32 {
    if let Some(width) = declared_width(state, node) {
        return width;
    }
    match node.kind {
        NodeKind::Button => {
            let (px, bold, _) = text_style(node, state);
            let label = resolve(&node.text, state);
            (painter.text_width(&label, px, bold) + 28.0 * state.scale).max(88.0 * state.scale)
        }
        NodeKind::Text | NodeKind::Hyperlink => {
            if is_true(node, "wrap") {
                return 0.0;
            }
            let (px, bold, _) = text_style(node, state);
            let content = resolve(&node.text, state);
            painter.text_width(&content, px, bold)
        }
        NodeKind::Chip => {
            let (px, bold, _) = text_style(node, state);
            let label = resolve(&node.text, state);
            painter.text_width(&label, px, bold) + 20.0 * state.scale
        }
        NodeKind::TextInput | NodeKind::TextArea => 220.0 * state.scale,
        NodeKind::Slider => 200.0 * state.scale,
        NodeKind::Checkbox => {
            let (px, bold, _) = text_style(node, state);
            let label = resolve(&node.text, state);
            painter.text_width(&label, px, bold) + 34.0 * state.scale
        }
        NodeKind::Spacer | NodeKind::Separator | NodeKind::Progress => {
            num(node, "width", 0.0) * state.scale
        }
        NodeKind::Column
        | NodeKind::Card
        | NodeKind::Grid
        | NodeKind::Scroll
        | NodeKind::Window
        | NodeKind::Page
        | NodeKind::Viewport => node
            .children
            .iter()
            .map(|child| measure_width(painter, state, child))
            .fold(0.0f32, f32::max),
        NodeKind::Row => {
            let gap = snum(state, node, "spacing", 8.0);
            let sum: f32 = node
                .children
                .iter()
                .map(|child| measure_width(painter, state, child))
                .sum();
            sum + gap * node.children.len().saturating_sub(1) as f32
        }
        _ => 0.0,
    }
}

/// Natural height of `node` when laid out inside `width` (px, already scaled).
pub fn measure_height(painter: &mut Painter, state: &UiState, node: &Node, width: f32) -> f32 {
    match node.kind {
        NodeKind::Window | NodeKind::Page | NodeKind::Viewport => {
            column_measure(painter, state, node, width, 0.0)
        }
        NodeKind::Column => column_measure(painter, state, node, width, snum(state, node, "spacing", 8.0)),
        NodeKind::Scroll => {
            if let Some(height) = declared_height(state, node) {
                height
            } else {
                column_measure(painter, state, node, width, snum(state, node, "spacing", 8.0))
            }
        }
        NodeKind::Row => row_measure(painter, state, node, width),
        NodeKind::Card => {
            if let Some(height) = declared_height(state, node) {
                return height;
            }
            let pad = snum(state, node, "padding", 16.0);
            let spacing = snum(state, node, "spacing", 8.0);
            let inner = column_measure(painter, state, node, (width - pad * 2.0).max(0.0), spacing);
            inner + pad * 2.0
        }
        NodeKind::Grid => grid_measure(painter, state, node, width),
        NodeKind::Text | NodeKind::Hyperlink => text_measure(painter, state, node, width),
        NodeKind::Button => declared_height(state, node).unwrap_or(34.0 * state.scale),
        NodeKind::Chip => 24.0 * state.scale,
        NodeKind::Slider => 30.0 * state.scale,
        NodeKind::Progress => 14.0 * state.scale,
        NodeKind::TextInput | NodeKind::TextArea => {
            declared_height(state, node).unwrap_or(36.0 * state.scale)
        }
        NodeKind::Checkbox => 26.0 * state.scale,
        NodeKind::Separator => 11.0 * state.scale,
        NodeKind::Spacer => declared_height(state, node).unwrap_or(8.0 * state.scale),
        _ => column_measure(painter, state, node, width, snum(state, node, "spacing", 8.0)),
    }
}

fn column_measure(painter: &mut Painter, state: &UiState, node: &Node, width: f32, spacing: f32) -> f32 {
    let mut total = 0.0f32;
    for (index, child) in node.children.iter().enumerate() {
        if index > 0 {
            total += spacing;
        }
        total += measure_height(painter, state, child, width);
    }
    total
}

fn text_measure(painter: &mut Painter, state: &UiState, node: &Node, width: f32) -> f32 {
    let (px, bold, _) = text_style(node, state);
    let content = resolve(&node.text, state);
    if content.is_empty() {
        return 0.0;
    }
    let line_height = (px as f32 * 1.5).ceil();
    if !is_true(node, "wrap") {
        return line_height;
    }
    let mut lines = 1u32;
    let mut line_width = 0.0f32;
    let mut buf = [0u8; 4];
    for character in content.chars() {
        if character == '\n' {
            lines += 1;
            line_width = 0.0;
            continue;
        }
        let advance = painter.text_width(character.encode_utf8(&mut buf), px, bold);
        if line_width > 0.0 && line_width + advance > width {
            lines += 1;
            line_width = 0.0;
        }
        line_width += advance;
    }
    lines as f32 * line_height
}

// ---------------------------------------------------------------------------
// Row layout: grow / weight / shrink / min / max + horizontal scroll fallback
// ---------------------------------------------------------------------------

struct RowPlan {
    widths: Vec<f32>,
    /// Total content width including gaps.
    total: f32,
    overflow: bool,
}

fn row_plan(painter: &mut Painter, state: &UiState, node: &Node, width: f32) -> RowPlan {
    let gap = snum(state, node, "spacing", 8.0);
    let count = node.children.len();
    let gap_total = gap * count.saturating_sub(1) as f32;
    let mut widths = vec![0.0f32; count];
    let mut grow = vec![0.0f32; count];
    let mut shrink = vec![0.0f32; count];
    let mut mins = vec![0.0f32; count];
    let mut maxs = vec![f32::INFINITY; count];
    let mut declared: Vec<Option<f32>> = vec![None; count];
    let mut any_grow = false;
    for (index, child) in node.children.iter().enumerate() {
        declared[index] = declared_width(state, child);
        grow[index] = grow_weight(child);
        shrink[index] = shrink_factor(child);
        mins[index] = axis_min(state, child, true);
        maxs[index] = axis_max(state, child, true);
        if grow[index] > 0.0 {
            any_grow = true;
        }
    }
    if !any_grow {
        // Legacy behaviour preserved: declared widths are fixed, auto cells
        // split the remaining width equally (never below 24 px scaled).
        let mut specified = 0.0f32;
        let mut auto_count = 0usize;
        for index in 0..count {
            match declared[index] {
                Some(value) => specified += value,
                None => auto_count += 1,
            }
        }
        let auto_min = 24.0 * state.scale;
        // Auto cells never shrink below the widest child's intrinsic width;
        // when the row then exceeds `width` it degrades into the horizontal
        // scroll path below instead of overlapping labels.
        let intrinsic_floor = (0..count)
            .filter(|index| declared[*index].is_none())
            .map(|index| measure_width(painter, state, &node.children[index]))
            .fold(0.0f32, f32::max);
        let each_auto = ((width - specified - gap_total) / auto_count.max(1) as f32)
            .max(auto_min)
            .max(intrinsic_floor);
        for index in 0..count {
            match declared[index] {
                Some(value) => {
                    widths[index] = value.clamp(mins[index], maxs[index].max(mins[index]));
                }
                None => {
                    let floor = mins[index].max(auto_min);
                    widths[index] = each_auto.clamp(floor, maxs[index].max(floor));
                }
            }
        }
    } else {
        // At least one growing child: non-grow cells take their declared or
        // intrinsic width, grow cells share the leftover by weight.
        let mut used = 0.0f32;
        let mut total_grow = 0.0f32;
        for index in 0..count {
            if grow[index] > 0.0 {
                total_grow += grow[index];
                widths[index] = declared[index].unwrap_or(0.0);
            } else {
                let base = match declared[index] {
                    Some(value) => value,
                    None => measure_width(painter, state, &node.children[index]),
                };
                widths[index] = base.max(mins[index]).min(maxs[index].max(mins[index]));
            }
            used += widths[index];
        }
        let free = (width - gap_total - used).max(0.0);
        for index in 0..count {
            if grow[index] > 0.0 {
                let floor = mins[index];
                let want = widths[index] + free * grow[index] / total_grow.max(0.001);
                widths[index] = want.clamp(floor, maxs[index].max(floor));
            }
        }
    }
    let mut total: f32 = widths.iter().sum::<f32>() + gap_total;
    if total > width + 0.5 {
        // Shrink flexible children proportionally to `shrink × width`, bounded
        // by their `min`. A few passes settle children that hit their cap.
        let mut deficit = total - width;
        for _ in 0..4 {
            let mut weight_sum = 0.0f32;
            for index in 0..count {
                if shrink[index] > 0.0 && widths[index] > mins[index] {
                    weight_sum += shrink[index] * widths[index];
                }
            }
            if weight_sum <= 0.0 {
                break;
            }
            let mut reduced = 0.0f32;
            for index in 0..count {
                if shrink[index] > 0.0 && widths[index] > mins[index] {
                    let share = deficit * (shrink[index] * widths[index]) / weight_sum;
                    let cut = share.min(widths[index] - mins[index]);
                    widths[index] -= cut;
                    reduced += cut;
                }
            }
            deficit -= reduced;
            if reduced <= 0.01 || deficit <= 0.01 {
                break;
            }
        }
        total = widths.iter().sum::<f32>() + gap_total;
    }
    let overflow = total > width + 0.5;
    RowPlan {
        widths,
        total,
        overflow,
    }
}

fn row_measure(painter: &mut Painter, state: &UiState, node: &Node, width: f32) -> f32 {
    let band = declared_height(state, node);
    if node.children.is_empty() {
        return band.unwrap_or(0.0);
    }
    let plan = row_plan(painter, state, node, width);
    let mut tallest = 0.0f32;
    for (index, child) in node.children.iter().enumerate() {
        let cell_width = plan.widths.get(index).copied().unwrap_or(width);
        tallest = tallest.max(measure_height(painter, state, child, cell_width));
    }
    band.map_or(tallest, |value| tallest.max(value))
}

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

/// Lays out and draws `node` at `(x, y)` inside `width`; returns the bottom y.
pub fn render(painter: &mut Painter, state: &mut UiState, node: &Node, x: f32, y: f32, width: f32) -> f32 {
    render_box(painter, state, node, x, y, width, None)
}

/// Same as [`render`], optionally forcing the node's outer height (used by
/// flexible Column children that grew or shrank).
/// Renders a Row child. Buttons participating in the row's flex distribution
/// (`grow` / `shrink`) fill the width the row assigned to their cell; every
/// other node kind goes through the regular [`render_box`] path.
fn render_flex_child(
    painter: &mut Painter,
    state: &mut UiState,
    node: &Node,
    x: f32,
    y: f32,
    width: f32,
    forced_h: Option<f32>,
) -> f32 {
    if matches!(node.kind, NodeKind::Button) && (grow_weight(node) > 0.0 || shrink_factor(node) > 0.0) {
        button(painter, state, node, x, y, width, forced_h, true)
    } else {
        render_box(painter, state, node, x, y, width, forced_h)
    }
}

fn render_box(
    painter: &mut Painter,
    state: &mut UiState,
    node: &Node,
    x: f32,
    y: f32,
    width: f32,
    forced_h: Option<f32>,
) -> f32 {
    let height = num(node, "height", 30.0);
    let rect = controls::Rect { x, y, w: width, h: height };
    controls::note_context(state, node, rect);
    if let Some(bottom) = controls::render(painter, state, node, x, y, width) {
        controls::note_tooltip(state, node, rect);
        return bottom;
    }
    controls::note_tooltip(state, node, rect);
    match node.kind {
        NodeKind::Window | NodeKind::Page | NodeKind::Viewport => {
            // The page root fills the remaining window height; content taller
            // than that automatically becomes scrollable.
            let available = (state.viewport.1 - y).max(0.0);
            column_box(painter, state, node, x, y, width, 0.0, Some(available), "page")
        }
        NodeKind::Column => {
            let spacing = snum(state, node, "spacing", 8.0);
            let available = forced_h.or_else(|| declared_height(state, node));
            column_box(painter, state, node, x, y, width, spacing, available, "col")
        }
        NodeKind::Scroll => scroll_node(painter, state, node, x, y, width, forced_h),
        NodeKind::Row => row_box(painter, state, node, x, y, width, forced_h),
        NodeKind::Card => card_box(painter, state, node, x, y, width, forced_h),
        NodeKind::Grid => grid(painter, state, node, x, y, width),
        NodeKind::Text | NodeKind::Hyperlink => text_node(painter, state, node, x, y, width),
        NodeKind::Button => button(painter, state, node, x, y, width, forced_h, false),
        NodeKind::Chip => chip(painter, state, node, x, y),
        NodeKind::Slider => slider(painter, state, node, x, y, width),
        NodeKind::Progress => progress(painter, state, node, x, y, width),
        NodeKind::TextInput | NodeKind::TextArea => input(painter, state, node, x, y, width, forced_h),
        NodeKind::Checkbox => checkbox(painter, state, node, x, y),
        NodeKind::Separator => {
            let line = palette(state).line;
            let scale = state.scale;
            painter.rect(x, y + 5.0 * scale, width, 1.0, 0.0, line);
            y + 11.0 * scale
        }
        NodeKind::Spacer => {
            y + forced_h.unwrap_or_else(|| declared_height(state, node).unwrap_or(8.0 * state.scale))
        }
        _ => column_box(
            painter,
            state,
            node,
            x,
            y,
            width,
            snum(state, node, "spacing", 8.0),
            forced_h.or_else(|| declared_height(state, node)),
            "box",
        ),
    }
}

// ---------------------------------------------------------------------------
// Column layout: grow / weight / shrink / min / max + vertical scroll fallback
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn column_box(
    painter: &mut Painter,
    state: &mut UiState,
    node: &Node,
    x: f32,
    y: f32,
    width: f32,
    spacing: f32,
    available: Option<f32>,
    key_prefix: &str,
) -> f32 {
    let count = node.children.len();
    if count == 0 {
        return y + available.unwrap_or(0.0);
    }
    let Some(available) = available else {
        // Unbounded column: natural stacking; grow / shrink are inert.
        let mut cursor = y;
        for (index, child) in node.children.iter().enumerate() {
            if index > 0 {
                cursor += spacing;
            }
            cursor = render_box(painter, state, child, x, cursor, width, None);
        }
        return cursor;
    };
    let gap_total = spacing * (count as f32 - 1.0);
    let mut heights = vec![0.0f32; count];
    let mut grow = vec![0.0f32; count];
    let mut shrink = vec![0.0f32; count];
    let mut mins = vec![0.0f32; count];
    let mut maxs = vec![f32::INFINITY; count];
    let mut declared = vec![false; count];
    for (index, child) in node.children.iter().enumerate() {
        let intrinsic = measure_height(painter, state, child, width);
        let declared_child = declared_height(state, child);
        declared[index] = declared_child.is_some();
        grow[index] = grow_weight(child);
        // Growing children share the spare space from a zero basis (declared
        // height if any), matching the Row flex rules.
        heights[index] = if grow[index] > 0.0 {
            declared_child.unwrap_or(0.0)
        } else {
            declared_child.unwrap_or(intrinsic)
        };
        shrink[index] = shrink_factor(child);
        mins[index] = axis_min(state, child, false);
        maxs[index] = axis_max(state, child, false);
    }
    let mut total: f32 = heights.iter().sum::<f32>() + gap_total;
    let mut adjusted = vec![false; count];
    if total > available + 0.5 {
        // Compress shrinkable children first, down to their `min`.
        let mut deficit = total - available;
        for _ in 0..4 {
            let mut weight_sum = 0.0f32;
            for index in 0..count {
                if shrink[index] > 0.0 && heights[index] > mins[index] {
                    weight_sum += shrink[index] * heights[index];
                }
            }
            if weight_sum <= 0.0 {
                break;
            }
            let mut reduced = 0.0f32;
            for index in 0..count {
                if shrink[index] > 0.0 && heights[index] > mins[index] {
                    let share = deficit * (shrink[index] * heights[index]) / weight_sum;
                    let cut = share.min(heights[index] - mins[index]);
                    heights[index] -= cut;
                    adjusted[index] = true;
                    reduced += cut;
                }
            }
            deficit -= reduced;
            if reduced <= 0.01 || deficit <= 0.01 {
                break;
            }
        }
        total = heights.iter().sum::<f32>() + gap_total;
    } else if total < available - 0.5 {
        // Spare space goes to `grow` / `weight` children proportionally.
        let total_grow: f32 = grow.iter().sum();
        if total_grow > 0.0 {
            let leftover = available - total;
            for index in 0..count {
                if grow[index] > 0.0 {
                    let floor = mins[index];
                    let want = (heights[index] + leftover * grow[index] / total_grow)
                        .clamp(floor, maxs[index].max(floor));
                    if (want - heights[index]).abs() > 0.01 {
                        heights[index] = want;
                        adjusted[index] = true;
                    }
                }
            }
            total = heights.iter().sum::<f32>() + gap_total;
        }
    }
    let overflow = total > available + 0.5;
    if !overflow {
        let mut cursor = y;
        for index in 0..count {
            if index > 0 {
                cursor += spacing;
            }
            let hint = if adjusted[index] || declared[index] {
                Some(heights[index])
            } else {
                None
            };
            let bottom = render_box(painter, state, &node.children[index], x, cursor, width, hint);
            cursor = if hint.is_some() { cursor + heights[index] } else { bottom };
        }
        // Track metrics even when the content fits, so callers can inspect
        // `scrollable() == false` (and the state survives a later resize).
        state.scrolls.set_metrics(&node_key(key_prefix, node), total, available);
        return cursor;
    }
    // Degrade to a scrollable viewport: compressed children + thin scrollbar,
    // everything stays reachable with the wheel or by dragging the thumb.
    let key = node_key(key_prefix, node);
    scrollbar_interact(state, &key, false, x, y, width, available);
    let offset = state.scrolls.offset(&key);
    painter.push_clip(x, y, width, available);
    let mut cursor = y - offset;
    for index in 0..count {
        if index > 0 {
            cursor += spacing;
        }
        let hint = if adjusted[index] || declared[index] {
            Some(heights[index])
        } else {
            None
        };
        let bottom = render_box(painter, state, &node.children[index], x, cursor, width, hint);
        cursor = if hint.is_some() { cursor + heights[index] } else { bottom };
    }
    if inside(state, x, y, width, available) && state.wheel.abs() > 0.0 {
        if state.scrolls.scroll_by(&key, -state.wheel) {
            state.wheel = 0.0;
        }
    }
    state.scrolls.set_metrics(&key, total, available);
    draw_scrollbar(painter, state, &key, false, x, y, width, available);
    painter.pop_clip();
    y + available
}

// ---------------------------------------------------------------------------
// Scroll node + scrollbar helpers
// ---------------------------------------------------------------------------

fn scroll_node(
    painter: &mut Painter,
    state: &mut UiState,
    node: &Node,
    x: f32,
    y: f32,
    width: f32,
    forced_h: Option<f32>,
) -> f32 {
    let spacing = snum(state, node, "spacing", 8.0);
    let Some(viewport_h) = forced_h.or_else(|| declared_height(state, node)) else {
        // No height declared: behaves like a plain column (nothing to clip).
        return column_box(painter, state, node, x, y, width, spacing, None, "scroll");
    };
    let key = node_key("scroll", node);
    scrollbar_interact(state, &key, false, x, y, width, viewport_h);
    let offset = state.scrolls.offset(&key);
    painter.push_clip(x, y, width, viewport_h);
    let mut cursor = y - offset;
    let mut content = 0.0f32;
    for (index, child) in node.children.iter().enumerate() {
        if index > 0 {
            cursor += spacing;
        }
        cursor = render_box(painter, state, child, x, cursor, width, None);
        content = (cursor - (y - offset)).max(0.0);
    }
    if inside(state, x, y, width, viewport_h) && state.wheel.abs() > 0.0 {
        if state.scrolls.scroll_by(&key, -state.wheel) {
            state.wheel = 0.0;
        }
    }
    state.scrolls.set_metrics(&key, content, viewport_h);
    draw_scrollbar(painter, state, &key, false, x, y, width, viewport_h);
    painter.pop_clip();
    y + viewport_h
}

/// Handles thumb grabbing and dragging for the scrollbar of `key` along its
/// axis (`horizontal = false`: vertical bar on the right edge).
fn scrollbar_interact(state: &mut UiState, key: &str, horizontal: bool, x: f32, y: f32, width: f32, height: f32) {
    let bar = BAR_WIDTH * state.scale;
    let (bx, by, bw, bh, track_start, track_len, pointer) = if horizontal {
        (
            x + 2.0,
            y + height - bar - 2.0,
            (width - 4.0).max(1.0),
            bar,
            x + 2.0,
            (width - 4.0).max(1.0),
            state.mouse.0,
        )
    } else {
        (
            x + width - bar - 2.0,
            y + 2.0,
            bar,
            (height - 4.0).max(1.0),
            y + 2.0,
            (height - 4.0).max(1.0),
            state.mouse.1,
        )
    };
    let pressed_on_bar = state.pressed && inside(state, bx, by, bw, bh);
    if pressed_on_bar {
        let grab = state.scrolls.get(key).and_then(|scroll| {
            let (start, len) = scroll.thumb(track_len)?;
            let thumb_start = track_start + start;
            (pointer >= thumb_start && pointer <= thumb_start + len).then_some(pointer - thumb_start)
        });
        if let Some(grab) = grab {
            let scroll = state.scrolls.state(key);
            scroll.dragging = true;
            scroll.grab = grab;
            scroll.velocity = 0.0;
            state.pressed = false;
        }
    }
    let dragging = state.scrolls.get(key).is_some_and(|scroll| scroll.dragging);
    if dragging {
        let pointer_down = state.pointer_down;
        let dt = state.dt.max(0.001);
        let scroll = state.scrolls.state(key);
        if pointer_down {
            scroll.drag_thumb(pointer, track_start, track_len, dt);
        } else {
            scroll.end_drag();
        }
    }
}

fn draw_scrollbar(
    painter: &mut Painter,
    state: &UiState,
    key: &str,
    horizontal: bool,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
) {
    let Some(scroll) = state.scrolls.get(key) else {
        return;
    };
    let pal = palette(state);
    let bar = BAR_WIDTH * state.scale;
    let (track_start, track_len) = if horizontal {
        (x + 2.0, (width - 4.0).max(1.0))
    } else {
        (y + 2.0, (height - 4.0).max(1.0))
    };
    let Some((start, len)) = scroll.thumb(track_len) else {
        return;
    };
    let track_color = [pal.track[0], pal.track[1], pal.track[2], 0.35];
    let thumb_color = [
        pal.muted[0],
        pal.muted[1],
        pal.muted[2],
        if scroll.dragging { 0.85 } else { 0.5 },
    ];
    if horizontal {
        let ty = y + height - bar - 2.0;
        painter.rect(x + 2.0, ty, width - 4.0, bar, bar * 0.5, track_color);
        painter.rect(track_start + start, ty, len, bar, bar * 0.5, thumb_color);
    } else {
        let tx = x + width - bar - 2.0;
        painter.rect(tx, y + 2.0, bar, height - 4.0, bar * 0.5, track_color);
        painter.rect(tx, track_start + start, bar, len, bar * 0.5, thumb_color);
    }
}

// ---------------------------------------------------------------------------
// Row drawing
// ---------------------------------------------------------------------------

fn row_box(
    painter: &mut Painter,
    state: &mut UiState,
    node: &Node,
    x: f32,
    y: f32,
    width: f32,
    forced_h: Option<f32>,
) -> f32 {
    let gap = snum(state, node, "spacing", 8.0);
    let band = forced_h.or_else(|| declared_height(state, node));
    if node.children.is_empty() {
        return y + band.unwrap_or(0.0);
    }
    let plan = row_plan(painter, state, node, width);
    if plan.overflow {
        // Too wide even after shrinking: clip and allow horizontal scrolling.
        let view_h = band.unwrap_or_else(|| {
            node.children
                .iter()
                .enumerate()
                .map(|(index, child)| {
                    measure_height(painter, state, child, plan.widths.get(index).copied().unwrap_or(width))
                })
                .fold(0.0f32, f32::max)
        });
        let view_h = view_h.max(1.0);
        let key = node_key("row", node);
        scrollbar_interact(state, &key, true, x, y, width, view_h);
        let offset = state.scrolls.offset(&key);
        painter.push_clip(x, y, width, view_h);
        let mut cursor = x - offset;
        for (index, child) in node.children.iter().enumerate() {
            let child_width = plan.widths[index];
            render_flex_child(painter, state, child, cursor, y, child_width, None);
            cursor += child_width + gap;
        }
        if inside(state, x, y, width, view_h) && state.wheel.abs() > 0.0 {
            if state.scrolls.scroll_by(&key, -state.wheel) {
                state.wheel = 0.0;
            }
        }
        state.scrolls.set_metrics(&key, plan.total, width);
        draw_scrollbar(painter, state, &key, true, x, y, width, view_h);
        painter.pop_clip();
        return y + view_h;
    }
    let mut cursor = x;
    let mut bottom = y;
    for (index, child) in node.children.iter().enumerate() {
        let child_width = plan.widths[index];
        if let Some(band) = band {
            if matches!(child.kind, NodeKind::Button | NodeKind::Chip) {
                let hint = child_height(state, child, Some(band));
                let offset_y = ((band - hint) * 0.5).max(0.0);
                render_flex_child(painter, state, child, cursor, y + offset_y, child_width, None);
                bottom = bottom.max(y + band);
                cursor += child_width + gap;
                continue;
            }
        }
        let child_bottom = render_flex_child(painter, state, child, cursor, y, child_width, None);
        bottom = bottom.max(child_bottom);
        cursor += child_width + gap;
    }
    // Non-overflow rows still report their measured extents (not scrollable).
    state.scrolls.set_metrics(&node_key("row", node), plan.total, width);
    match band {
        Some(value) => bottom.max(y + value),
        None => bottom,
    }
}

fn child_height(state: &UiState, node: &Node, row_height: Option<f32>) -> f32 {
    match node.kind {
        NodeKind::Button => {
            declared_height(state, node).unwrap_or_else(|| row_height.unwrap_or(34.0 * state.scale))
        }
        NodeKind::Chip => 24.0 * state.scale,
        _ => row_height.unwrap_or(28.0 * state.scale),
    }
}

// ---------------------------------------------------------------------------
// Card / Grid
// ---------------------------------------------------------------------------

fn card_box(
    painter: &mut Painter,
    state: &mut UiState,
    node: &Node,
    x: f32,
    y: f32,
    width: f32,
    forced_h: Option<f32>,
) -> f32 {
    let pal = palette(state);
    let pad = snum(state, node, "padding", 16.0);
    let radius = snum(state, node, "rounding", 16.0);
    let spacing = snum(state, node, "spacing", 8.0);
    let mut background = attr(node, "background")
        .and_then(color)
        .unwrap_or(pal.card);
    // Glass mode: panels read as frosted sheets, so their fill is kept airy
    // and lets the blurred backdrop show through.
    if state.vars.get("glass").map_or(false, |value| value == "on") {
        background[3] = background[3].min(0.40);
    }
    let border = attr(node, "border").is_some_and(|value| value != "false");
    // 卡片悬停抬升：悬停时上移 4px、微微放大，描边切换为强调色；
    // 动效可由 `animate="…"` 覆盖。
    let hovered = inside(state, x, y, width, 240.0);
    let spec = anim::AnimationSpec::from_node(node);
    let lift_effect = spec.effect.unwrap_or(anim::MotionEffect::CardHoverLift);
    let lift = lift_effect.transform(if hovered { 1.0 } else { 0.0 });
    let lifted_y = y + lift.dy;
    // Reserve the fill slot before the children so it paints underneath them,
    // then patch in the real height once the children are laid out.
    let slot = painter.reserve();
    let mut cursor = lifted_y + pad;
    for (index, child) in node.children.iter().enumerate() {
        if index > 0 {
            cursor += spacing;
        }
        cursor = render_box(
            painter,
            state,
            child,
            x + pad,
            cursor,
            (width - pad * 2.0).max(0.0),
            None,
        );
    }
    let natural = cursor + pad - lifted_y;
    let height = forced_h.map_or(natural, |value| value.max(0.0));
    painter.fill_reserved(slot, x, lifted_y, width, height, radius, background);
    if border {
        let stroke_color = if hovered { pal.accent } else { pal.card_border };
        painter.stroke(x, lifted_y, width, height, radius, 1.0, stroke_color);
    }
    y + height
}

const MAX_GRID_COLUMNS: usize = 16;

/// Fills `out` with pixel track widths for a `columns="*,320"` spec (parsed
/// in place, no intermediate collections) and returns the column count.
fn track_widths(
    spec: &str,
    total: f32,
    gap: f32,
    count: usize,
    out: &mut [f32; MAX_GRID_COLUMNS],
    scale: f32,
) -> usize {
    let mut fixed = 0.0f32;
    let mut stars = 0.0f32;
    let mut cols = 0usize;
    // Pass 1: classify tracks and accumulate totals.
    for part in spec.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        if cols >= MAX_GRID_COLUMNS {
            break;
        }
        if let Ok(value) = part.parse::<f32>() {
            let value = value * scale;
            fixed += value;
            out[cols] = value; // temp store fixed width
        } else {
            let weight = part
                .strip_prefix('*')
                .and_then(|s| s.parse::<f32>().ok())
                .unwrap_or(1.0);
            stars += weight;
            out[cols] = -weight; // negative marks a star track with its weight
        }
        cols += 1;
    }
    if cols == 0 {
        let each = ((total - gap * (count as f32 - 1.0)) / count.max(1) as f32).max(40.0 * scale);
        for slot in out.iter_mut().take(count.min(MAX_GRID_COLUMNS)) {
            *slot = each;
        }
        return count.min(MAX_GRID_COLUMNS);
    }
    let free = (total - fixed - gap * (count as f32 - 1.0)).max(40.0 * scale);
    for slot in out.iter_mut().take(cols) {
        if *slot < 0.0 {
            *slot = free * (-*slot) / stars.max(0.001);
        }
    }
    cols
}

fn grid_tracks(state: &UiState, node: &Node, width: f32, gap: f32) -> (usize, [f32; MAX_GRID_COLUMNS]) {
    let columns = attr(node, "columns").unwrap_or("*");
    let spec_cols = columns.split(',').filter(|part| !part.trim().is_empty()).count().max(1);
    let mut widths = [0.0f32; MAX_GRID_COLUMNS];
    track_widths(columns, width, gap, spec_cols, &mut widths, state.scale);
    (spec_cols, widths)
}

fn grid(painter: &mut Painter, state: &mut UiState, node: &Node, x: f32, y: f32, width: f32) -> f32 {
    let gap = num(node, "gap", num(node, "spacing", 10.0)) * state.scale;
    let count = node.children.len();
    if count == 0 {
        return y;
    }
    let (spec_cols, widths) = grid_tracks(state, node, width, gap);
    let tracks = spec_cols.min(MAX_GRID_COLUMNS).max(1);
    let mut cursor_y = y;
    for chunk in node.children.chunks(spec_cols) {
        let mut cursor_x = x;
        let mut row_bottom = cursor_y;
        for (index, child) in chunk.iter().enumerate() {
            let cell_w = if index < tracks {
                widths[index]
            } else {
                widths[index % tracks]
            };
            let bottom = render_box(painter, state, child, cursor_x, cursor_y, cell_w, None);
            row_bottom = row_bottom.max(bottom);
            cursor_x += cell_w + gap;
        }
        cursor_y = row_bottom + gap;
    }
    cursor_y - gap
}

fn grid_measure(painter: &mut Painter, state: &UiState, node: &Node, width: f32) -> f32 {
    let gap = num(node, "gap", num(node, "spacing", 10.0)) * state.scale;
    let count = node.children.len();
    if count == 0 {
        return 0.0;
    }
    let (spec_cols, widths) = grid_tracks(state, node, width, gap);
    let tracks = spec_cols.min(MAX_GRID_COLUMNS).max(1);
    let mut total = 0.0f32;
    let mut first = true;
    for chunk in node.children.chunks(spec_cols) {
        let mut row_h = 0.0f32;
        for (index, child) in chunk.iter().enumerate() {
            let cell_w = widths[index % tracks];
            row_h = row_h.max(measure_height(painter, state, child, cell_w));
        }
        if !first {
            total += gap;
        }
        first = false;
        total += row_h;
    }
    total
}

// ---------------------------------------------------------------------------
// Leaf widgets (all sizes multiplied by `state.scale`)
// ---------------------------------------------------------------------------

fn text_style(node: &Node, state: &UiState) -> (u32, bool, [f32; 4]) {
    let pal = palette(state);
    // One pass over `class` instead of one scan per class name.
    let (mut h1, mut h2, mut tag, mut title, mut muted) = (false, false, false, false, false);
    if let Some(classes) = attr(node, "class") {
        for item in classes.split_whitespace() {
            match item {
                "h1" => h1 = true,
                "h2" => h2 = true,
                "tag" => tag = true,
                "title" => title = true,
                "muted" => muted = true,
                _ => {}
            }
        }
    }
    let default_size = if h1 {
        30.0
    } else if tag {
        11.0
    } else if h2 {
        13.0
    } else {
        14.0
    };
    let px = (num(node, "font_size", default_size) * state.scale)
        .round()
        .clamp(6.0, 160.0) as u32;
    let bold = attr(node, "strong").is_some_and(|v| v == "true") || h1 || title;
    let tone = if let Some(spec) = attr(node, "color") {
        color(spec).unwrap_or(pal.text)
    } else if h2 || tag || muted {
        pal.muted
    } else {
        pal.text
    };
    (px, bold, tone)
}

fn text_node(painter: &mut Painter, state: &mut UiState, node: &Node, x: f32, y: f32, width: f32) -> f32 {
    let (px, bold, tone) = text_style(node, state);
    let content = resolve(&node.text, state);
    if content.is_empty() {
        return y;
    }
    let line_height = (px as f32 * 1.5).ceil();
    if !is_true(node, "wrap") {
        painter.text(x, y, &content, px, bold, tone);
        return y + line_height;
    }
    // Greedy character wrap (works for CJK and mixed text).
    let mut cursor = y;
    let mut line = String::new();
    let mut line_width = 0.0f32;
    for character in content.chars() {
        if character == '\n' {
            painter.text(x, cursor, &line, px, bold, tone);
            cursor += line_height;
            line.clear();
            line_width = 0.0;
            continue;
        }
        let mut buf = [0u8; 4];
        let advance = painter.text_width(character.encode_utf8(&mut buf), px, bold);
        if line_width + advance > width && !line.is_empty() {
            painter.text(x, cursor, &line, px, bold, tone);
            cursor += line_height;
            line.clear();
            line_width = 0.0;
        }
        line.push(character);
        line_width += advance;
    }
    if !line.is_empty() {
        painter.text(x, cursor, &line, px, bold, tone);
        cursor += line_height;
    }
    cursor
}

fn button(
    painter: &mut Painter,
    state: &mut UiState,
    node: &Node,
    x: f32,
    y: f32,
    width: f32,
    forced_h: Option<f32>,
    fill: bool,
) -> f32 {
    let pal = palette(state);
    let scale = state.scale;
    let height = forced_h.unwrap_or_else(|| declared_height(state, node).unwrap_or(34.0 * scale));
    let (px, bold, _) = text_style(node, state);
    let label = resolve(&node.text, state);
    let text_w = painter.text_width(&label, px, bold);
    let button_w = if fill {
        width.max(1.0)
    } else {
        let natural = declared_width(state, node)
            .or_else(|| {
                attr(node, "width")
                    .and_then(|v| v.trim().trim_end_matches('%').parse::<f32>().ok())
                    .map(|value| value * scale)
            })
            .unwrap_or_else(|| (text_w + 28.0 * scale).max(88.0 * scale));
        natural.min(width.max(40.0 * scale))
    };
    let radius = snum(state, node, "rounding", 10.0);
    let ghost = has_class(node, "ghost");
    let primary = has_class(node, "primary") || attr(node, "variant") == Some("primary");
    let hovered = hit(state, x, y, button_w, height, attr(node, "on_click"));
    // 按压动效：可由 `animate="…"` 覆盖，默认按钮按压（缩小 4% 并下沉 1px）。
    let spec = anim::AnimationSpec::from_node(node);
    let press_effect = spec.effect.unwrap_or(anim::MotionEffect::ButtonPress);
    let press = press_effect.transform(if hovered { 1.0 } else { 0.0 });
    let bw = button_w * press.scale;
    let bx = x - (button_w - bw) * 0.5;
    let by = y + press.dy;
    let ty = by + (height - px as f32 * 1.5) * 0.5;
    if primary {
        let base = if hovered { pal.accent_hover } else { pal.accent };
        painter.rect(bx, by, bw, height, radius, base);
        painter.text(bx + (bw - text_w) * 0.5, ty, &label, px, true, pal.on_accent);
    } else if ghost {
        let fill = if hovered { pal.ghost_hover } else { pal.ghost };
        painter.rect(bx, by, bw, height, radius, fill);
        painter.stroke(bx, by, bw, height, radius, 1.0, pal.card_border);
        painter.text(bx + (bw - text_w) * 0.5, ty, &label, px, bold, pal.text);
    } else {
        painter.rect(bx, by, bw, height, radius, pal.accent);
        painter.text(bx + (bw - text_w) * 0.5, ty, &label, px, true, pal.on_accent);
    }
    y + height
}

fn chip(painter: &mut Painter, state: &mut UiState, node: &Node, x: f32, y: f32) -> f32 {
    let pal = palette(state);
    let scale = state.scale;
    let label = resolve(&node.text, state);
    let (px, bold, tone) = text_style(node, state);
    let text_w = painter.text_width(&label, px, bold);
    let chip_w = text_w + 20.0 * scale;
    let height = 24.0 * scale;
    let background = attr(node, "background")
        .and_then(color)
        .map_or(pal.chip_bg, |color| [color[0], color[1], color[2], 0.28]);
    painter.rect(x, y, chip_w, height, 12.0 * scale, background);
    painter.text(
        x + 10.0 * scale,
        y + (height - px as f32 * 1.5) * 0.5,
        &label,
        px,
        bold,
        tone,
    );
    y + height
}

fn slider(painter: &mut Painter, state: &mut UiState, node: &Node, x: f32, y: f32, width: f32) -> f32 {
    let pal = palette(state);
    let scale = state.scale;
    let min = num(node, "min", 0.0);
    let max = num(node, "max", 100.0);
    let bind = attr(node, "bind").unwrap_or("load");
    let value = state
        .vars
        .get(bind)
        .and_then(|v| v.trim().parse::<f32>().ok())
        .unwrap_or(min);
    let height = 30.0 * scale;
    let track_y = y + height * 0.5 - 4.0 * scale;
    let inset = 8.0 * scale;
    let knob_x = x + inset + (width - 2.0 * inset) * ((value - min) / (max - min).max(0.001)).clamp(0.0, 1.0);
    let is_inside = inside(state, x, y, width, height);
    if is_inside {
        state.hovers += 1;
    }
    if is_inside && state.pressed {
        let fraction = ((state.mouse.0 - x - inset) / (width - 2.0 * inset).max(1.0)).clamp(0.0, 1.0);
        let new_value = min + fraction * (max - min);
        let mut formatted = String::with_capacity(8);
        use std::fmt::Write as _;
        let _ = write!(formatted, "{new_value:.0}");
        state.vars.insert(bind.to_owned(), formatted);
        state.pressed = false;
    }
    painter.rect(
        x + inset,
        track_y,
        (width - 2.0 * inset).max(0.0),
        8.0 * scale,
        4.0 * scale,
        pal.track,
    );
    painter.rect(
        x + inset,
        track_y,
        (knob_x - x - inset).max(0.0),
        8.0 * scale,
        4.0 * scale,
        pal.accent,
    );
    // 滑块动效：指针悬停在轨道上时滑块放大 12%；动效可由 `animate="…"` 覆盖。
    let spec = anim::AnimationSpec::from_node(node);
    let knob_effect = spec.effect.unwrap_or(anim::MotionEffect::SliderKnob);
    let knob = knob_effect.transform(if is_inside { 1.0 } else { 0.0 });
    let knob_size = 18.0 * scale * knob.scale;
    painter.rect(
        knob_x - knob_size * 0.5,
        y + height * 0.5 - knob_size * 0.5,
        knob_size,
        knob_size,
        knob_size * 0.5,
        pal.knob,
    );
    y + height
}

fn progress(painter: &mut Painter, state: &mut UiState, node: &Node, x: f32, y: f32, width: f32) -> f32 {
    let pal = palette(state);
    let scale = state.scale;
    let raw = attr(node, "value").unwrap_or("0");
    let resolved = resolve(raw, state);
    let value: f32 = resolved.trim().parse().unwrap_or(0.0);
    let fraction = if value > 1.0 { value / 100.0 } else { value };
    painter.rect(x, y + 4.0 * scale, width, 8.0 * scale, 4.0 * scale, pal.track);
    painter.rect(
        x,
        y + 4.0 * scale,
        width * fraction.clamp(0.0, 1.0),
        8.0 * scale,
        4.0 * scale,
        pal.accent2,
    );
    y + 14.0 * scale
}

fn input(
    painter: &mut Painter,
    state: &mut UiState,
    node: &Node,
    x: f32,
    y: f32,
    width: f32,
    forced_h: Option<f32>,
) -> f32 {
    let pal = palette(state);
    let scale = state.scale;
    let multiline = node.kind == NodeKind::TextArea;
    let bind = attr(node, "bind").unwrap_or("query").to_owned();
    if !state.focusables.contains(&bind) {
        state.focusables.push(bind.clone());
    }
    let px = (14.0 * scale).round().clamp(6.0, 160.0) as u32;
    let line_height = (px as f32 * 1.5).ceil();
    let height = forced_h.unwrap_or_else(|| {
        declared_height(state, node).unwrap_or((if multiline { 96.0 } else { 36.0 }) * scale)
    });
    let pad_x = 10.0 * scale;
    let pad_y = (height - line_height) * 0.5;
    let radius = 10.0 * scale;
    let selection_radius = 2.0 * scale;

    // Pull the external value into the editor (first use or a `set:` action).
    {
        let editor = input::sync_from_vars(state, &bind);
        editor.multiline = multiline;
    }

    // Hit: focus + click-to-position caret, hover accounting stays DPI-scaled.
    let inside = inside(state, x, y, width, height);
    if inside {
        state.hovers += 1;
    }
    if inside && state.pressed {
        state.pressed = false;
        input::focus(state, &bind);
        position_caret(painter, state, &bind, x + pad_x, y + pad_y, line_height, px);
    }

    let focused = state.focus.as_deref() == Some(bind.as_str());

    painter.rect(x, y, width, height, radius, pal.input_bg);
    painter.stroke(
        x,
        y,
        width,
        height,
        radius,
        1.0,
        if focused { pal.accent } else { pal.line },
    );

    let editor = state.edits.get_mut(&bind).expect("input editor registered");
    let text = editor.text.clone();
    let placeholder = attr(node, "placeholder").unwrap_or("");

    if text.is_empty() && !placeholder.is_empty() {
        painter.text(x + pad_x, y + pad_y, placeholder, px, false, pal.muted);
    }

    if !text.is_empty() {
        let lines = input::split_lines(&text);
        let selection = editor.selection();
        for (line_index, line) in lines.iter().enumerate() {
            let ly = y + pad_y + line_index as f32 * line_height;
            // Selection highlight on this line.
            if let Some((start, end)) = selection {
                let line_start = lines[..line_index].iter().map(|l| l.len() + 1).sum::<usize>();
                let line_end = line_start + line.len();
                let a = start.max(line_start);
                let b = end.min(line_end);
                if b > a {
                    let off_a = a - line_start;
                    let off_b = b - line_start;
                    let x1 = x + pad_x + line_x_at(line, off_a, painter, px);
                    let x2 = x + pad_x + line_x_at(line, off_b, painter, px);
                    let mut sel = pal.accent;
                    sel[3] = 0.35;
                    painter.rect(
                        x1,
                        ly,
                        (x2 - x1).max(1.5 * scale),
                        line_height,
                        selection_radius,
                        sel,
                    );
                }
            }
            painter.text(x + pad_x, ly, line, px, false, pal.text);
        }
    }

    // Caret: blink unless the field has an active selection.
    if focused {
        let (line_index, offset) = input::caret_line(&text, editor.cursor);
        let lines = input::split_lines(&text);
        let line_text = lines.get(line_index).copied().unwrap_or("");
        let cx = x + pad_x + line_x_at(line_text, offset, painter, px);
        let blink_on = (state.time * 2.0).floor() as i64 % 2 == 0;
        if blink_on || editor.selection().is_some() {
            painter.rect(
                cx,
                y + pad_y + line_index as f32 * line_height - 1.0,
                (1.5 * scale).max(1.0),
                line_height + 2.0,
                0.0,
                pal.text,
            );
        }
    }

    // Commit the editor text back into `vars[bind]`.
    input::commit(state, &bind);
    y + height
}
/// Pixel x of `offset` chars into `line`, measuring through the painter.
fn line_x_at(line: &str, offset: usize, painter: &mut Painter, px: u32) -> f32 {
    let mut x = 0.0;
    for (index, ch) in line.chars().enumerate() {
        if index >= offset {
            break;
        }
        x += painter.text_width(ch.encode_utf8(&mut [0u8; 4]), px, false);
    }
    x
}

/// Positions the caret at the nearest glyph to the current mouse x/y inside the
/// focused field's editor.
fn position_caret(
    painter: &mut Painter,
    state: &mut UiState,
    bind: &str,
    tx: f32,
    ty: f32,
    line_height: f32,
    px: u32,
) {
    let Some(editor) = state.edits.get_mut(bind) else {
        return;
    };
    let text = editor.text.clone();
    if text.is_empty() {
        editor.cursor = 0;
        editor.anchor = None;
        return;
    }
    let lines = input::split_lines(&text);
    let line_count = lines.len();
    let line_index = (((state.mouse.1 - ty) / line_height).floor() as usize).min(line_count - 1);
    let line_text = lines[line_index];
    let mut pen = 0.0;
    let mut offset = line_text.chars().count();
    for (index, ch) in line_text.chars().enumerate() {
        let width = painter.text_width(ch.encode_utf8(&mut [0u8; 4]), px, false);
        if state.mouse.0 - tx < pen + width * 0.5 {
            offset = index;
            break;
        }
        pen += width;
    }
    let cursor = lines[..line_index]
        .iter()
        .map(|l| l.len() + 1)
        .sum::<usize>()
        + line_text[..offset].len();
    editor.cursor = cursor.min(text.len());
    editor.anchor = None;
}

fn checkbox(painter: &mut Painter, state: &mut UiState, node: &Node, x: f32, y: f32) -> f32 {
    let pal = palette(state);
    let scale = state.scale;
    let height = 26.0 * scale;
    let bind = attr(node, "bind").unwrap_or("auto_apply");
    let checked = state.vars.get(bind).map_or(true, |v| v == "true" || v == "1");
    let is_inside = inside(state, x, y, 220.0 * scale, height);
    if is_inside {
        state.hovers += 1;
    }
    if is_inside && state.pressed {
        state.pressed = false;
        let next = if checked { "false" } else { "true" };
        state.vars.insert(bind.to_owned(), next.to_owned());
    }
    painter.rect(
        x,
        y + 3.0 * scale,
        18.0 * scale,
        18.0 * scale,
        5.0 * scale,
        if checked { pal.accent } else { pal.input_bg },
    );
    if checked {
        painter.rect(
            x + 3.5 * scale,
            y + 6.5 * scale,
            11.0 * scale,
            11.0 * scale,
            3.0 * scale,
            pal.on_accent,
        );
    }
    let label = resolve(&node.text, state);
    let (px, bold, tone) = text_style(node, state);
    painter.text(
        x + 26.0 * scale,
        y + (height - px as f32 * 1.5) * 0.5,
        &label,
        px,
        bold,
        tone,
    );
    y + height
}

/// Paints transient overlays (toast + control floats) on top of the page.
pub fn overlay(painter: &mut Painter, state: &mut UiState, width: f32, height: f32) {
    // Toast: drawn first so control floats (modal/menu/combo) stay above it.
    if let Some(message) = state.toast.clone() {
        let remaining = state.toast_until - state.time;
        if remaining <= 0.0 {
            state.toast = None;
        } else {
            let pal = palette(state);
            let fade = (remaining / 0.35).clamp(0.0, 1.0);
            // Toast 滑入：出现后 260ms 内从下方滑入并淡入（ease-out-back）。
            let entrance = ((state.time - state.toast_started) / 0.26).clamp(0.0, 1.0);
            let lift = anim::MotionEffect::ToastSlideIn.transform(entrance);
            let px = 14u32;
            let previous_alpha = painter.alpha;
            painter.alpha = previous_alpha * fade * entrance;
            let text_w = painter.text_width(&message, px, false);
            let box_w = (text_w + 44.0).min(width - 40.0);
            let x = (width - box_w) * 0.5;
            let y = height - 64.0 + lift.dy;
            painter.rect(x, y, box_w, 40.0, 12.0, pal.card);
            painter.stroke(x, y, box_w, 40.0, 12.0, 1.0, pal.accent);
            painter.text(x + 22.0, y + 9.5, &message, px, false, pal.text);
            painter.alpha = previous_alpha;
        }
    }
    // Control floats: modal masks/cards, open combo/menu dropdowns, context
    // menus and tooltips, painted above the page and the toast. Must run even
    // when there is no toast.
    controls::overlay(painter, state, width, height);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Document;

    struct Headless {
        device: wgpu::Device,
        queue: wgpu::Queue,
        painter: Painter,
    }

    fn headless() -> Option<Headless> {
        // HighPerformance: on this Windows/driver stack requesting a device for
        // the integrated GPU via Vulkan faults; the discrete GPU is stable.
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = crate::engine::gpu::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        }))
        .ok()?;
        let (device, queue) = crate::engine::gpu::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("rsui-ws01-test"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::default(),
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
            memory_hints: wgpu::MemoryHints::default(),
            trace: wgpu::Trace::Off,
        }))
        .ok()?;
        let painter = Painter::new(&device, wgpu::TextureFormat::Bgra8UnormSrgb);
        Some(Headless {
            device,
            queue,
            painter,
        })
    }

    fn page(xml: &str) -> Document {
        Document::parse(xml).expect("test xml parses")
    }

    /// Frame render helper: begins the painter, renders, returns bottom y.
    fn frame(h: &mut Headless, state: &mut UiState, document: &Document, width: f32, height: f32) -> f32 {
        h.painter.begin(&h.queue, width, height);
        state.viewport = (width, height);
        render(&mut h.painter, state, &document.root, 0.0, 0.0, width)
    }

    #[test]
    fn responsive_scale_respects_declarations() {
        let doc = page(r#"<Page responsive="true"><Column><Text>hi</Text></Column></Page>"#);
        assert!((responsive_scale(&doc.root, 1180.0, 784.0, 1.0) - 1.0).abs() < 1e-4);
        let small = responsive_scale(&doc.root, 800.0, 500.0, 1.0);
        assert!((small - 500.0 / 784.0).abs() < 1e-4, "small={small}");
        let large = responsive_scale(&doc.root, 1700.0, 900.0, 1.0);
        assert!((large - 900.0 / 784.0).abs() < 1e-4, "large={large}");
        // DPI multiplies the result.
        assert!((responsive_scale(&doc.root, 1180.0, 784.0, 1.5) - 1.5).abs() < 1e-4);

        let explicit = page(r#"<Page scale="1.25"><Column /></Page>"#);
        assert!((responsive_scale(&explicit.root, 800.0, 500.0, 1.0) - 1.25).abs() < 1e-4);
        let font = page(r#"<Page font_scale="1.4"><Column /></Page>"#);
        assert!((responsive_scale(&font.root, 800.0, 500.0, 1.0) - 1.4).abs() < 1e-4);
        let plain = page(r#"<Page><Column /></Page>"#);
        assert!((responsive_scale(&plain.root, 800.0, 500.0, 1.0) - 1.0).abs() < 1e-4);
        // Clamped to [0.5, 2.0] for the responsive ratio.
        assert!((responsive_scale(&doc.root, 100.0, 100.0, 1.0) - 0.5).abs() < 1e-4);
        assert!((responsive_scale(&doc.root, 5000.0, 5000.0, 1.0) - 2.0).abs() < 1e-4);
    }

    #[test]
    fn responsive_scale_scales_text_and_control_height() {
        let Some(mut h) = headless() else { return; };
        let doc = page(
            r#"<Page responsive="true"><Column><Button id="b">OK</Button><Text font_size="20">Title</Text></Column></Page>"#,
        );
        // 1180x784 -> scale 1.0: button height 34, glyph quad height ~ 30.
        let mut state = UiState::default();
        state.viewport = (1180.0, 784.0);
        state.scale = responsive_scale(&doc.root, 1180.0, 784.0, 1.0);
        h.painter.begin(&h.queue, 1180.0, 784.0);
        render(&mut h.painter, &mut state, &doc.root, 0.0, 0.0, 1180.0);
        let rects = h.painter.rect_bounds();
        assert!((rects[0][3] - 34.0).abs() < 0.01, "base button={:?}", rects[0]);
        let base_glyphs = h.painter.text_bounds();
        assert!(!base_glyphs.is_empty());

        // 800x500 -> scale = 500/784 ≈ 0.638: text and controls shrink together.
        let scale = responsive_scale(&doc.root, 800.0, 500.0, 1.0);
        state.scale = scale;
        state.viewport = (800.0, 500.0);
        h.painter.begin(&h.queue, 800.0, 500.0);
        render(&mut h.painter, &mut state, &doc.root, 0.0, 0.0, 800.0);
        let scaled_rects = h.painter.rect_bounds();
        assert!(
            (scaled_rects[0][3] - 34.0 * scale).abs() < 0.01,
            "scaled button={:?}",
            scaled_rects[0]
        );
        let scaled_glyphs = h.painter.text_bounds();
        assert!(scaled_glyphs[0][3] < base_glyphs[0][3], "glyph quad must shrink with scale");
    }

    #[test]
    fn column_compresses_shrinkable_children_then_scrolls_past_min() {
        let Some(mut h) = headless() else { return; };
        // Three 100 px rows (min 60) inside a 240 px column:
        // total 300 -> shrinkable by 60 -> each becomes 80, no scrollbar.
        let doc = page(
            r#"<Page><Column id="c" height="240" spacing="0">
                 <Button shrink="true" min="60" height="100" on_click="set:a=1">A</Button>
                 <Button shrink="true" min="60" height="100" on_click="set:a=2">B</Button>
                 <Button shrink="true" min="60" height="100" on_click="set:a=3">C</Button>
               </Column></Page>"#,
        );
        let mut state = UiState::default();
        let bottom = frame(&mut h, &mut state, &doc, 400.0, 400.0);
        assert!((bottom - 240.0).abs() < 0.01, "bottom={bottom}");
        let rects = h.painter.rect_bounds();
        // Three button fills at y = 0, 80, 160 with height 80 each.
        for (index, rect) in rects.iter().take(3).enumerate() {
            assert!((rect[1] - 80.0 * index as f32).abs() < 0.5, "rect {index}={rect:?}");
            assert!((rect[3] - 80.0).abs() < 0.5, "rect {index}={rect:?}");
        }
        let scroll = state.scrolls.get("col:c").expect("column scroll state");
        assert!(!scroll.scrollable(), "compressed content fits: {scroll:?}");

        // Now only 150 px tall: min bounds are 3*60=180 > 150, so it degrades
        // to a scrollable viewport instead of pushing C out of the window.
        let doc = page(
            r#"<Page><Column id="c" height="150" spacing="0">
                 <Button shrink="true" min="60" height="100" on_click="set:a=1">A</Button>
                 <Button shrink="true" min="60" height="100" on_click="set:a=2">B</Button>
                 <Button shrink="true" min="60" height="100" on_click="set:a=3">C</Button>
               </Column></Page>"#,
        );
        let mut state = UiState::default();
        state.mouse = (20.0, 20.0);
        frame(&mut h, &mut state, &doc, 400.0, 400.0);
        let scroll = *state.scrolls.get("col:c").expect("column scroll state");
        assert!((scroll.content - 180.0).abs() < 0.5, "content={}", scroll.content);
        assert!((scroll.viewport - 150.0).abs() < 0.5);
        assert!((scroll.max_offset() - 30.0).abs() < 0.5);
        // Buttons were compressed to their min (60) and the viewport is clipped.
        let rects = h.painter.rect_bounds();
        assert!((rects[0][3] - 60.0).abs() < 0.5, "{rects:?}");
        assert!((rects[2][1] - 120.0).abs() < 0.5, "{rects:?}");
        assert!(h.painter.rect_scissors().iter().take(3).all(|s| s[3] == 150));

        // Wheel input inside the viewport scrolls; offset clamps at max.
        state.wheel = -2.0;
        frame(&mut h, &mut state, &doc, 400.0, 400.0);
        assert_eq!(state.wheel, 0.0, "wheel consumed by the column");
        let target = state.scrolls.get("col:c").unwrap().target;
        assert!((target - 30.0).abs() < 0.01, "target={target}");
        for _ in 0..10 {
            state.scrolls.step(0.05);
        }
        frame(&mut h, &mut state, &doc, 400.0, 400.0);
        let offset = state.scrolls.offset("col:c");
        assert!((offset - 30.0).abs() < 0.5, "offset={offset}");
        // With offset 30 the last button sits at 120 - 30 = 90 (fully visible).
        let rects = h.painter.rect_bounds();
        assert!((rects[2][1] - 90.0).abs() < 1.0, "third button={:?}", rects[2]);
    }

    #[test]
    fn column_grows_weighted_children_into_spare_space() {
        let Some(mut h) = headless() else { return; };
        let doc = page(
            r#"<Page><Column id="g" height="400" spacing="0">
                 <Button height="100" on_click="set:x=1">Head</Button>
                 <Button grow="true" weight="1" min="20" on_click="set:x=2">A</Button>
                 <Button grow="true" weight="3" min="20" on_click="set:x=3">B</Button>
               </Column></Page>"#,
        );
        let mut state = UiState::default();
        frame(&mut h, &mut state, &doc, 500.0, 500.0);
        let rects = h.painter.rect_bounds();
        // Spare 300 split 1:3 -> A gets 75 (0 basis), B gets 225.
        assert!((rects[0][1]).abs() < 0.5 && (rects[0][3] - 100.0).abs() < 0.5, "{rects:?}");
        assert!((rects[1][1] - 100.0).abs() < 0.5 && (rects[1][3] - 75.0).abs() < 0.5, "{rects:?}");
        assert!((rects[2][1] - 175.0).abs() < 0.5 && (rects[2][3] - 225.0).abs() < 0.5, "{rects:?}");
    }

    #[test]
    fn row_shrinks_grows_and_scrolls_on_overflow() {
        let Some(mut h) = headless() else { return; };
        // Weighted grow: 100 fixed + weights 1 and 3 inside 500 with 10 gap.
        let doc = page(
            r#"<Page><Row id="r" spacing="10">
                 <Button width="100" on_click="set:x=1">Fix</Button>
                 <Button grow="true" weight="1" on_click="set:x=2">G1</Button>
                 <Button grow="true" weight="3" on_click="set:x=3">G3</Button>
               </Row></Page>"#,
        );
        let mut state = UiState::default();
        frame(&mut h, &mut state, &doc, 500.0, 300.0);
        let rects = h.painter.rect_bounds();
        assert!((rects[0][2] - 100.0).abs() < 0.5, "{rects:?}");
        // Growing cells start from a zero basis: free = 500 - 20 gap - 100 = 380.
        assert!((rects[1][2] - 95.0).abs() < 0.5, "{rects:?}");
        assert!((rects[2][2] - 285.0).abs() < 0.5, "{rects:?}");
        assert!((rects[1][0] - 110.0).abs() < 0.5, "{rects:?}");
        assert!((rects[2][0] - 215.0).abs() < 0.5, "{rects:?}");

        // Shrink: three 150 px buttons in 300 px with shrink -> 100 px each.
        let doc = page(
            r#"<Page><Row id="s" spacing="0">
                 <Button shrink="true" width="150" on_click="set:x=1">A</Button>
                 <Button shrink="true" width="150" on_click="set:x=2">B</Button>
                 <Button shrink="true" width="150" on_click="set:x=3">C</Button>
               </Row></Page>"#,
        );
        let mut state = UiState::default();
        frame(&mut h, &mut state, &doc, 300.0, 300.0);
        let rects = h.painter.rect_bounds();
        for (index, rect) in rects.iter().take(3).enumerate() {
            assert!((rect[2] - 100.0).abs() < 0.5, "button {index}={rect:?}");
            assert!((rect[0] - 100.0 * index as f32).abs() < 0.5);
        }
        assert!(!state.scrolls.get("row:s").unwrap().scrollable());

        // Min bound: three 150 px buttons with min 120 in 300 px -> 360 total,
        // overflow degrades into a horizontally scrollable row.
        let doc = page(
            r#"<Page><Row id="s" spacing="0">
                 <Button shrink="true" min="120" width="150" on_click="set:x=1">A</Button>
                 <Button shrink="true" min="120" width="150" on_click="set:x=2">B</Button>
                 <Button shrink="true" min="120" width="150" on_click="set:x=3">C</Button>
               </Row></Page>"#,
        );
        let mut state = UiState::default();
        state.mouse = (50.0, 15.0);
        frame(&mut h, &mut state, &doc, 300.0, 300.0);
        let scroll = *state.scrolls.get("row:s").expect("row scroll state");
        assert!((scroll.content - 360.0).abs() < 0.5, "content={}", scroll.content);
        assert!((scroll.viewport - 300.0).abs() < 0.5);
        assert!((scroll.max_offset() - 60.0).abs() < 0.5);
        let rects = h.painter.rect_bounds();
        assert!((rects[2][2] - 120.0).abs() < 0.5, "{rects:?}");
        assert!((rects[2][0] - 240.0).abs() < 0.5, "{rects:?}");
        // All row rects are clipped to the row viewport width.
        assert!(h.painter.rect_scissors().iter().take(3).all(|s| s[2] <= 300));

        // Wheel scrolls the row horizontally.
        state.wheel = -3.0;
        frame(&mut h, &mut state, &doc, 300.0, 300.0);
        assert!((state.scrolls.get("row:s").unwrap().target - 60.0).abs() < 0.01);
    }

    #[test]
    fn scroll_node_clips_children_and_applies_offset() {
        let Some(mut h) = headless() else { return; };
        let doc = page(
            r#"<Page><Scroll id="list" height="120" spacing="0">
                 <Button height="40" on_click="set:x=1">row0</Button>
                 <Button height="40" on_click="set:x=2">row1</Button>
                 <Button height="40" on_click="set:x=3">row2</Button>
                 <Button height="40" on_click="set:x=4">row3</Button>
                 <Button height="40" on_click="set:x=5">row4</Button>
               </Scroll></Page>"#,
        );
        let mut state = UiState::default();
        // Pointer inside the scroll viewport (so the wheel targets it) but to
        // the right of the rows, so WS08 hover/press motion does not offset the
        // measured button geometry.
        state.mouse = (350.0, 30.0);
        // First frame measures content (5*40 = 200) against the 120 px viewport.
        frame(&mut h, &mut state, &doc, 400.0, 400.0);
        let scroll = *state.scrolls.get("scroll:list").expect("scroll state");
        assert!((scroll.content - 200.0).abs() < 0.5, "content={}", scroll.content);
        assert!((scroll.viewport - 120.0).abs() < 0.5);
        assert!((scroll.max_offset() - 80.0).abs() < 0.5);
        // Rows and glyphs recorded inside the viewport carry the 120 px scissor.
        let scissors = h.painter.rect_scissors();
        let clipped: Vec<[u32; 4]> = scissors.iter().copied().filter(|s| s[3] <= 120).collect();
        assert!(clipped.len() >= 5, "button rects clipped: {scissors:?}");
        assert!(clipped.iter().any(|s| s[3] == 120), "viewport scissor: {scissors:?}");
        let text_scissors = h.painter.text_scissors();
        assert!(!text_scissors.is_empty());
        assert!(text_scissors.iter().all(|s| s[3] <= 120), "glyphs clipped: {text_scissors:?}");

        // Wheel: 2 notches down -> target = 112 clamped to 80.
        state.wheel = -2.0;
        frame(&mut h, &mut state, &doc, 400.0, 400.0);
        assert_eq!(state.wheel, 0.0);
        assert!((state.scrolls.get("scroll:list").unwrap().target - 80.0).abs() < 0.01);
        for _ in 0..60 {
            state.scrolls.step(1.0 / 60.0);
        }
        frame(&mut h, &mut state, &doc, 400.0, 400.0);
        let offset = state.scrolls.offset("scroll:list");
        assert!((offset - 80.0).abs() < 0.5, "offset={offset}");
        // With offset 80 rows sit at 40*k - 80: row2 at 0, row3 at 40, row4 at 80.
        let rects = h.painter.rect_bounds();
        assert!((rects[2][1] - 0.0).abs() < 0.5, "row2={:?}", rects[2]);
        assert!((rects[3][1] - 40.0).abs() < 0.5, "row3={:?}", rects[3]);
        assert!((rects[4][1] - 80.0).abs() < 0.5, "row4={:?}", rects[4]);
        // Scrollbar geometry: thumb length = 116 * 120/200 ≈ 69.6.
        let (_, thumb_len) = state.scrolls.get("scroll:list").unwrap().thumb(116.0).unwrap();
        assert!((thumb_len - 69.6).abs() < 0.5, "thumb_len={thumb_len}");

        // Scrolling up past the top clamps at 0.
        state.wheel = 5.0;
        frame(&mut h, &mut state, &doc, 400.0, 400.0);
        assert_eq!(state.scrolls.get("scroll:list").unwrap().target, 0.0);
    }

    #[test]
    fn page_root_degrades_to_scroll_when_taller_than_viewport() {
        let Some(mut h) = headless() else { return; };
        let doc = page(
            r#"<Page id="tall"><Column spacing="10">
                 <Button height="100" on_click="set:x=1">one</Button>
                 <Button height="100" on_click="set:x=2">two</Button>
                 <Button height="100" on_click="set:x=3">three</Button>
                 <Button height="100" on_click="set:x=4">four</Button>
                 <Button height="100" on_click="set:x=5">five</Button>
                 <Button height="100" on_click="set:x=6">six</Button>
               </Column></Page>"#,
        );
        let mut state = UiState::default();
        state.mouse = (40.0, 40.0);
        // 6*100 + 5*10 = 650 px of content inside a 400 px tall viewport.
        frame(&mut h, &mut state, &doc, 600.0, 400.0);
        let scroll = *state.scrolls.get("page:tall").expect("page scroll state");
        assert!((scroll.content - 650.0).abs() < 0.5, "content={}", scroll.content);
        assert!((scroll.viewport - 400.0).abs() < 0.5);
        assert!((scroll.max_offset() - 250.0).abs() < 0.5);
        // Nothing is drawn past the viewport bottom: everything is clipped and
        // reachable by scrolling.
        assert!(h.painter.rect_scissors().iter().all(|s| s[1] + s[3] <= 400));

        state.wheel = -1.0;
        frame(&mut h, &mut state, &doc, 600.0, 400.0);
        assert!(state.scrolls.get("page:tall").unwrap().target > 0.0);
        // Wheel with the pointer outside the viewport is not consumed.
        state.mouse = (-50.0, -50.0);
        state.wheel = -1.0;
        frame(&mut h, &mut state, &doc, 600.0, 400.0);
        assert_eq!(state.wheel, -1.0);
    }

    #[test]
    fn scrollbar_thumb_drag_moves_offset_and_release_flings() {
        let Some(mut h) = headless() else { return; };
        let doc = page(
            r#"<Page><Scroll id="list" height="200" spacing="0">
                 <Button height="100" on_click="set:x=1">a</Button>
                 <Button height="100" on_click="set:x=2">b</Button>
                 <Button height="100" on_click="set:x=3">c</Button>
                 <Button height="100" on_click="set:x=4">d</Button>
                 <Button height="100" on_click="set:x=5">e</Button>
               </Scroll></Page>"#,
        );
        let mut state = UiState::default();
        frame(&mut h, &mut state, &doc, 400.0, 400.0);
        // content 500, viewport 200 -> track 196, thumb len = 196*200/500 = 78.4
        let bar_x = 400.0 - BAR_WIDTH - 2.0 + BAR_WIDTH * 0.5;
        let (start, len) = state.scrolls.get("scroll:list").unwrap().thumb(196.0).unwrap();
        assert!(len > 70.0 && len < 85.0, "len={len}");
        // Grab the thumb near its top.
        state.mouse = (bar_x, 2.0 + start + 5.0);
        state.pressed = true;
        state.pointer_down = true;
        state.dt = 1.0 / 60.0;
        frame(&mut h, &mut state, &doc, 400.0, 400.0);
        assert!(state.scrolls.get("scroll:list").unwrap().dragging);
        // Drag down by 60 px along the 117.6 px travel -> ~51% of max offset.
        state.mouse.1 = 2.0 + start + 5.0 + 60.0;
        frame(&mut h, &mut state, &doc, 400.0, 400.0);
        let dragged = state.scrolls.offset("scroll:list");
        let travel = 196.0 - len;
        assert!(dragged > 100.0, "dragged={dragged}");
        assert!((dragged - 60.0 / travel * 300.0).abs() < 2.0, "dragged={dragged} travel={travel}");
        // Release: the drag stops and momentum is projected into the target.
        state.pointer_down = false;
        frame(&mut h, &mut state, &doc, 400.0, 400.0);
        assert!(!state.scrolls.get("scroll:list").unwrap().dragging);
        state.scrolls.step(0.05);
        let _ = state.scrolls.offset("scroll:list");
    }

    #[test]
    fn controls_overlay_runs_without_an_active_toast() {
        let Some(mut h) = headless() else { return; };
        let doc = page(
            r#"<Page><Column><Button on_click="set:x=1">x</Button></Column>
                 <Dialog bind="modal" title="M"><Text>body</Text></Dialog></Page>"#,
        );
        let mut state = UiState::default();
        state.vars.insert("modal".into(), "true".into());
        h.painter.begin(&h.queue, 400.0, 300.0);
        state.viewport = (400.0, 300.0);
        render(&mut h.painter, &mut state, &doc.root, 0.0, 0.0, 400.0);
        assert_eq!(state.deferred_dialogs.len(), 1);
        assert!(state.toast.is_none());
        // Even with no toast active, the modal/menu/combo overlay pass must run.
        overlay(&mut h.painter, &mut state, 400.0, 300.0);
        assert!(state.deferred_dialogs.is_empty());
    }
}