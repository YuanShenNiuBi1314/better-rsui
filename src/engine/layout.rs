//! Basic declarative layout + painting directly on the self-written painter.
//! It understands the core widget set of a page (Column/Row/Card/Grid/Text/
//! Button/Chip/Slider/Progress/TextInput/Checkbox/Separator/Spacer/Scroll)
//! and resolves `{{var}}` bindings plus declarative `on_click` actions.
#![allow(unsafe_code)]

use crate::engine::painter::Painter;
use crate::{Node, NodeKind};
use std::collections::HashMap;

/// Mutable UI state owned by the engine loop.
pub struct UiState {
    pub vars: HashMap<String, String>,
    pub mouse: (f32, f32),
    /// Mouse went down and no widget consumed the click yet.
    pub pressed: bool,
    pub toast: Option<String>,
    pub hovers: u32,
    pub clicks: u32,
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
            toast: None,
            hovers: 0,
            clicks: 0,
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

/// Named palette colours and `#rrggbb[aa]` literals.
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
        "muted" => rgba(139, 154, 184, 255),
        "text" => rgba(232, 238, 252, 255),
        "danger" => rgba(255, 107, 122, 255),
        "transparent" | "none" => rgba(0, 0, 0, 0),
        _ => return None,
    })
}

const TEXT_COLOR: [f32; 4] = [0.91, 0.933, 0.988, 1.0];
const MUTED: [f32; 4] = [0.545, 0.604, 0.722, 1.0];
const ACCENT: [f32; 4] = [0.357, 0.616, 1.0, 1.0];
const ACCENT2: [f32; 4] = [0.239, 0.859, 0.627, 1.0];
const LINE: [f32; 4] = [0.165, 0.208, 0.314, 1.0];

fn attr<'n>(node: &'n Node, key: &str) -> Option<&'n str> {
    node.attributes.get(key).map(String::as_str)
}

fn num(node: &Node, key: &str, default: f32) -> f32 {
    attr(node, key)
        .and_then(|value| value.trim().parse::<f32>().ok())
        .unwrap_or(default)
}

fn has_class(node: &Node, class: &str) -> bool {
    attr(node, "class").is_some_and(|classes| classes.split_whitespace().any(|item| item == class))
}

/// Resolves `{{var}}` placeholders against the live state.
fn resolve(text: &str, state: &UiState) -> String {
    if !text.contains("{{") {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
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
    out
}

/// Applies declarative actions (`increment:key`, `set:key=value`, `toast:…`).
pub fn fire(state: &mut UiState, action: &str) {
    state.clicks += 1;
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
        "toast" => {
            let message = rest.split_once('|').map_or(rest, |(_, body)| body);
            state.toast = Some(message.to_owned());
        }
        "nav" => {
            state.toast = Some(format!("导航 → {rest}（自研内核 v0：仅演示动作）"));
        }
        "bg" | "theme" | "plugin" => {
            state.toast = Some(format!("动作：{action}"));
        }
        _ => {}
    }
}

fn hit(state: &mut UiState, x: f32, y: f32, w: f32, h: f32, action: Option<&str>) -> bool {
    let inside = state.mouse.0 >= x
        && state.mouse.0 <= x + w
        && state.mouse.1 >= y
        && state.mouse.1 <= y + h;
    if inside {
        state.hovers += 1;
    }
    if inside && state.pressed {
        state.pressed = false;
        if let Some(action) = action {
            fire(state, action);
        }
    }
    inside
}

/// Lays out and draws `node` at `(x, y)` inside `width`; returns the bottom y.
pub fn render(painter: &mut Painter, state: &mut UiState, node: &Node, x: f32, y: f32, width: f32) -> f32 {
    match node.kind {
        NodeKind::Window | NodeKind::Page | NodeKind::Viewport => {
            column(painter, state, node, x, y, width, 0.0)
        }
        NodeKind::Column => column(painter, state, node, x, y, width, num(node, "spacing", 8.0)),
        NodeKind::Scroll => column(painter, state, node, x, y, width, num(node, "spacing", 8.0)),
        NodeKind::Row => row(painter, state, node, x, y, width),
        NodeKind::Card => card(painter, state, node, x, y, width),
        NodeKind::Grid => grid(painter, state, node, x, y, width),
        NodeKind::Text => text_node(painter, state, node, x, y, width),
        NodeKind::Hyperlink => text_node(painter, state, node, x, y, width),
        NodeKind::Button => button(painter, state, node, x, y, width),
        NodeKind::Chip => chip(painter, state, node, x, y),
        NodeKind::Slider => slider(painter, state, node, x, y, width),
        NodeKind::Progress => progress(painter, state, node, x, y, width),
        NodeKind::TextInput | NodeKind::TextArea => input(painter, state, node, x, y, width),
        NodeKind::Checkbox => checkbox(painter, state, node, x, y),
        NodeKind::Separator => {
            painter.rect(x, y + 5.0, width, 1.0, 0.0, LINE);
            y + 11.0
        }
        NodeKind::Spacer => y + num(node, "height", 8.0),
        _ => column(painter, state, node, x, y, width, num(node, "spacing", 8.0)),
    }
}

fn column(painter: &mut Painter, state: &mut UiState, node: &Node, x: f32, y: f32, width: f32, spacing: f32) -> f32 {
    let mut cursor = y;
    for (index, child) in node.children.iter().enumerate() {
        if index > 0 {
            cursor += spacing;
        }
        cursor = render(painter, state, child, x, cursor, width);
    }
    cursor
}

/// Splits a `columns="*,320"` spec into pixel widths for `total`.
fn track_widths(spec: &str, total: f32, gap: f32, count: usize) -> Vec<f32> {
    let parts: Vec<&str> = spec.split(',').map(str::trim).filter(|p| !p.is_empty()).collect();
    if parts.is_empty() {
        let each = (total - gap * (count as f32 - 1.0)) / count.max(1) as f32;
        return vec![each.max(40.0); count];
    }
    let mut fixed = 0.0;
    let mut stars = 0.0;
    for part in &parts {
        if let Ok(value) = part.parse::<f32>() {
            fixed += value;
        } else if part.starts_with('*') {
            stars += part.get(1..).and_then(|s| s.parse::<f32>().ok()).unwrap_or(1.0);
        }
    }
    let free = (total - fixed - gap * (count as f32 - 1.0)).max(40.0);
    parts
        .iter()
        .map(|part| {
            if let Ok(value) = part.parse::<f32>() {
                value
            } else {
                let weight = part.get(1..).and_then(|s| s.parse::<f32>().ok()).unwrap_or(1.0);
                free * weight / stars.max(0.001)
            }
        })
        .collect()
}

fn row(painter: &mut Painter, state: &mut UiState, node: &Node, x: f32, y: f32, width: f32) -> f32 {
    let gap = num(node, "spacing", 8.0);
    let count = node.children.len();
    if count == 0 {
        return y;
    }
    let specs: Vec<String> = node
        .children
        .iter()
        .map(|child| {
            attr(child, "width")
                .filter(|value| !value.is_empty())
                .map_or_else(|| "auto".to_owned(), str::to_owned)
        })
        .collect();
    let auto_count = specs.iter().filter(|s| s.as_str() == "auto").count();
    let specified: f32 = specs
        .iter()
        .filter(|s| s.as_str() != "auto")
        .filter_map(|s| s.parse::<f32>().ok())
        .sum();
    let each_auto = ((width - specified - gap * (count as f32 - 1.0)) / auto_count.max(1) as f32).max(24.0);
    let fixed_height = attr(node, "height").and_then(|v| v.parse::<f32>().ok());
    let mut cursor = x;
    let mut bottom = y;
    for (child, spec) in node.children.iter().zip(specs.iter()) {
        let child_width = if spec == "auto" {
            each_auto
        } else {
            spec.parse::<f32>().unwrap_or(each_auto)
        };
        if fixed_height.is_some() {
            // Centre known-height buttons/chips inside the row band.
            let child_kind = child.kind;
            if matches!(child_kind, NodeKind::Button | NodeKind::Chip) {
                let hint = child_height(child, fixed_height);
                let band = fixed_height.unwrap_or(hint);
                let offset = ((band - hint) * 0.5).max(0.0);
                let _ = render_with_origin(painter, state, child, cursor, y + offset, child_width);
                bottom = bottom.max(y + band);
                cursor += child_width + gap;
                continue;
            }
        }
        let child_bottom = render_with_origin(painter, state, child, cursor, y, child_width);
        bottom = bottom.max(child_bottom);
        cursor += child_width + gap;
    }
    bottom
}

fn render_with_origin(p: &mut Painter, s: &mut UiState, n: &Node, x: f32, y: f32, w: f32) -> f32 {
    render(p, s, n, x, y, w)
}

fn child_height(node: &Node, row_height: Option<f32>) -> f32 {
    match node.kind {
        NodeKind::Button => num(node, "height", row_height.unwrap_or(34.0)),
        NodeKind::Chip => 24.0,
        _ => row_height.unwrap_or(28.0),
    }
}

fn card(painter: &mut Painter, state: &mut UiState, node: &Node, x: f32, y: f32, width: f32) -> f32 {
    let pad = num(node, "padding", 16.0);
    let radius = num(node, "rounding", 16.0);
    let background = attr(node, "background")
        .and_then(color)
        .unwrap_or(rgba(255, 255, 255, 14));
    let border = attr(node, "border").is_some_and(|value| value != "false");
    // Reserve the fill slot before the children so it paints underneath them,
    // then patch in the real height once the children are laid out.
    let slot = painter.reserve();
    let mut cursor = y + pad;
    for (index, child) in node.children.iter().enumerate() {
        if index > 0 {
            cursor += num(node, "spacing", 8.0);
        }
        cursor = render(painter, state, child, x + pad, cursor, width - pad * 2.0);
    }
    let bottom = cursor + pad;
    painter.fill_reserved(slot, x, y, width, bottom - y, radius, background);
    if border {
        painter.stroke(x, y, width, bottom - y, radius, 1.0, rgba(255, 255, 255, 30));
    }
    bottom
}

fn grid(painter: &mut Painter, state: &mut UiState, node: &Node, x: f32, y: f32, width: f32) -> f32 {
    let gap = num(node, "gap", num(node, "spacing", 10.0));
    let columns = attr(node, "columns").unwrap_or("*");
    let count = node.children.len();
    if count == 0 {
        return y;
    }
    let spec_cols = columns.split(',').filter(|p| !p.trim().is_empty()).count().max(1);
    let widths = track_widths(columns, width, gap, spec_cols);
    let mut cursor_y = y;
    for chunk in node.children.chunks(spec_cols) {
        let mut cursor_x = x;
        let mut row_bottom = cursor_y;
        for (index, child) in chunk.iter().enumerate() {
            let cell_w = widths.get(index).copied().unwrap_or(width / spec_cols as f32);
            let bottom = render(painter, state, child, cursor_x, cursor_y, cell_w);
            row_bottom = row_bottom.max(bottom);
            cursor_x += cell_w + gap;
        }
        cursor_y = row_bottom + gap;
    }
    cursor_y - gap
}

fn font_px(node: &Node, default: f32) -> u32 {
    num(node, "font_size", default).round().clamp(6.0, 160.0) as u32
}

fn text_style(node: &Node) -> (u32, bool, [f32; 4]) {
    let default_size = if has_class(node, "h1") {
        30.0
    } else if has_class(node, "tag") {
        11.0
    } else if has_class(node, "h2") {
        13.0
    } else {
        14.0
    };
    let px = font_px(node, default_size);
    let bold = attr(node, "strong").is_some_and(|v| v == "true") || has_class(node, "h1") || has_class(node, "title");
    let tone = if let Some(spec) = attr(node, "color") {
        color(spec).unwrap_or(TEXT_COLOR)
    } else if has_class(node, "h2") || has_class(node, "tag") || has_class(node, "muted") {
        MUTED
    } else {
        TEXT_COLOR
    };
    (px, bold, tone)
}

fn text_node(painter: &mut Painter, state: &mut UiState, node: &Node, x: f32, y: f32, width: f32) -> f32 {
    let (px, bold, tone) = text_style(node);
    let content = resolve(&node.text, state);
    if content.is_empty() {
        return y;
    }
    let wrap = attr(node, "wrap").is_some_and(|v| v == "true" || v == "1");
    let line_height = (px as f32 * 1.5).ceil();
    if !wrap {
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
        let advance = painter.text_width(&character.to_string(), px, bold);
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

fn button(painter: &mut Painter, state: &mut UiState, node: &Node, x: f32, y: f32, width: f32) -> f32 {
    let height = num(node, "height", 34.0);
    let (px, bold, _) = text_style(node);
    let label = resolve(&node.text, state);
    let text_w = painter.text_width(&label, px, bold);
    let button_w = attr(node, "width")
        .and_then(|v| v.trim().trim_end_matches('%').parse::<f32>().ok())
        .map_or_else(|| (text_w + 28.0).max(88.0), |value| value);
    let button_w = button_w.min(width.max(40.0));
    let radius = num(node, "rounding", 10.0);
    let ghost = has_class(node, "ghost");
    let primary = has_class(node, "primary") || attr(node, "variant") == Some("primary");
    let hovered = hit(state, x, y, button_w, height, attr(node, "on_click"));
    if primary {
        let base = if hovered { rgba(120, 176, 255, 255) } else { ACCENT };
        painter.rect(x, y, button_w, height, radius, base);
        let ty = y + (height - px as f32 * 1.5) * 0.5;
        painter.text(x + (button_w - text_w) * 0.5, ty, &label, px, true, [0.03, 0.06, 0.12, 1.0]);
    } else if ghost {
        painter.rect(
            x,
            y,
            button_w,
            height,
            radius,
            if hovered { rgba(255, 255, 255, 34) } else { rgba(255, 255, 255, 16) },
        );
        painter.stroke(x, y, button_w, height, radius, 1.0, rgba(255, 255, 255, 40));
        let ty = y + (height - px as f32 * 1.5) * 0.5;
        painter.text(x + (button_w - text_w) * 0.5, ty, &label, px, bold, TEXT_COLOR);
    } else {
        painter.rect(x, y, button_w, height, radius, ACCENT);
        let ty = y + (height - px as f32 * 1.5) * 0.5;
        painter.text(x + (button_w - text_w) * 0.5, ty, &label, px, true, [0.03, 0.06, 0.12, 1.0]);
    }
    y + height
}

fn chip(painter: &mut Painter, state: &mut UiState, node: &Node, x: f32, y: f32) -> f32 {
    let label = resolve(&node.text, state);
    let (px, bold, tone) = text_style(node);
    let text_w = painter.text_width(&label, px, bold);
    let chip_w = text_w + 20.0;
    let height = 24.0;
    let background = attr(node, "background")
        .and_then(color)
        .map_or(rgba(91, 157, 255, 60), |color| [color[0], color[1], color[2], 0.28]);
    painter.rect(x, y, chip_w, height, 12.0, background);
    painter.text(x + 10.0, y + (height - px as f32 * 1.5) * 0.5, &label, px, bold, tone);
    y + height
}

fn slider(painter: &mut Painter, state: &mut UiState, node: &Node, x: f32, y: f32, width: f32) -> f32 {
    let min = num(node, "min", 0.0);
    let max = num(node, "max", 100.0);
    let bind = attr(node, "bind").unwrap_or("load").to_owned();
    let value = state
        .vars
        .get(&bind)
        .and_then(|v| v.trim().parse::<f32>().ok())
        .unwrap_or(min);
    let height = 30.0;
    let track_y = y + height * 0.5 - 4.0;
    let knob_x = x + 8.0 + (width - 16.0) * ((value - min) / (max - min).max(0.001)).clamp(0.0, 1.0);
    let inside = state.mouse.0 >= x && state.mouse.0 <= x + width && state.mouse.1 >= y && state.mouse.1 <= y + height;
    if inside && state.pressed {
        let fraction = ((state.mouse.0 - x - 8.0) / (width - 16.0).max(1.0)).clamp(0.0, 1.0);
        let new_value = min + fraction * (max - min);
        state.vars.insert(bind, format!("{new_value:.0}"));
        state.pressed = false;
    }
    painter.rect(x + 8.0, track_y, width - 16.0, 8.0, 4.0, rgba(42, 53, 80, 255));
    painter.rect(x + 8.0, track_y, (knob_x - x - 8.0).max(0.0), 8.0, 4.0, ACCENT);
    painter.rect(knob_x - 9.0, y + height * 0.5 - 9.0, 18.0, 18.0, 9.0, rgba(232, 238, 252, 255));
    y + height
}

fn progress(painter: &mut Painter, state: &mut UiState, node: &Node, x: f32, y: f32, width: f32) -> f32 {
    let raw = attr(node, "value").unwrap_or("0");
    let resolved = resolve(raw, state);
    let value: f32 = resolved.trim().parse().unwrap_or(0.0);
    let fraction = if value > 1.0 { value / 100.0 } else { value };
    let height = 10.0;
    painter.rect(x, y + 4.0, width, 8.0, 4.0, rgba(42, 53, 80, 255));
    painter.rect(x, y + 4.0, width * fraction.clamp(0.0, 1.0), 8.0, 4.0, ACCENT2);
    y + height + 4.0
}

fn input(painter: &mut Painter, state: &mut UiState, node: &Node, x: f32, y: f32, width: f32) -> f32 {
    let height = 36.0;
    let bind = attr(node, "bind").unwrap_or("query").to_owned();
    let value = state.vars.get(&bind).cloned().unwrap_or_default();
    let focused = hit(state, x, y, width, height, None);
    painter.rect(x, y, width, height, 10.0, rgba(10, 15, 26, 255));
    painter.stroke(x, y, width, height, 10.0, 1.0, if focused { ACCENT } else { LINE });
    if value.is_empty() {
        let placeholder = attr(node, "placeholder").unwrap_or("");
        painter.text(x + 10.0, y + (height - 21.0) * 0.5, placeholder, 14, false, MUTED);
    } else {
        painter.text(x + 10.0, y + (height - 21.0) * 0.5, &value, 14, false, TEXT_COLOR);
    }
    y + height
}

fn checkbox(painter: &mut Painter, state: &mut UiState, node: &Node, x: f32, y: f32) -> f32 {
    let height = 26.0;
    let bind = attr(node, "bind").unwrap_or("auto_apply").to_owned();
    let checked = state.vars.get(&bind).map_or(true, |v| v == "true" || v == "1");
    let inside = state.mouse.0 >= x && state.mouse.0 <= x + 220.0 && state.mouse.1 >= y && state.mouse.1 <= y + height;
    if inside {
        state.hovers += 1;
    }
    if inside && state.pressed {
        state.pressed = false;
        let next = if checked { "false" } else { "true" };
        state.vars.insert(bind, next.to_owned());
    }
    painter.rect(x, y + 3.0, 18.0, 18.0, 5.0, if checked { ACCENT } else { rgba(10, 15, 26, 255) });
    if checked {
        painter.rect(x + 3.5, y + 6.5, 11.0, 11.0, 3.0, rgba(8, 16, 32, 255));
    }
    let label = resolve(&node.text, state);
    painter.text(x + 26.0, y + (height - 21.0) * 0.5, &label, 14, false, TEXT_COLOR);
    y + height
}

/// Paints transient overlays (toast) on top of the page.
pub fn overlay(painter: &mut Painter, state: &mut UiState, width: f32, height: f32) {
    if let Some(message) = state.toast.clone() {
        let px = 14u32;
        let text_w = painter.text_width(&message, px, false);
        let box_w = (text_w + 44.0).min(width - 40.0);
        let x = (width - box_w) * 0.5;
        let y = height - 64.0;
        painter.rect(x, y, box_w, 40.0, 12.0, rgba(20, 32, 58, 235));
        painter.stroke(x, y, box_w, 40.0, 12.0, 1.0, rgba(91, 157, 255, 160));
        painter.text(x + 22.0, y + 9.5, &message, px, false, TEXT_COLOR);
    }
}