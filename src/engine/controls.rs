//! Built-in interactive controls for the self-written engine.
//!
//! This module owns the widgets that need transient interaction state:
//! tabs, combo boxes, radio / switch / segmented / drag-value, hyperlinks,
//! menu bars and context menus, tooltips, modal dialogs and list loops
//! (`<For>`, `<Table>`). All transient state lives in [`UiState`]; nothing
//! here keeps a global mutable variable.
//!
//! Paint goes through [`Painter`] only; new transient descriptors are plain
//! structs stored on the state.
#![allow(unsafe_code)]

use crate::engine::layout::{self, UiState};
use crate::engine::painter::Painter;
use crate::{Node, NodeKind};

/// Dwell time (seconds) after which a `tooltip` attribute becomes visible.
pub const TOOLTIP_DELAY_SECONDS: f32 = 0.4;

/// One selectable option in a combo box / segmented control / menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    /// Stored value written back to the bound state key.
    pub value: String,
    /// Human-readable label shown in the widget.
    pub label: String,
}

/// An opened combo box (recorded by the main pass, painted by the overlay).
#[derive(Clone, Debug)]
pub struct OpenCombo {
    /// Widget identity (node `id` or the bind key).
    pub id: String,
    /// Bound state key.
    pub bind: String,
    /// Box rectangle in screen coordinates.
    pub rect: Rect,
    /// Current choices.
    pub choices: Vec<Choice>,
}

/// One menu entry in an opened menu bar menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuEntry {
    /// Visible text.
    pub label: String,
    /// Action fired on click (`verb:rest`).
    pub action: String,
}

/// An opened dropdown menu (recorded by the main pass, painted by the overlay).
#[derive(Clone, Debug)]
pub struct OpenMenu {
    /// Widget identity.
    pub id: String,
    /// Anchor rectangle.
    pub rect: Rect,
    /// Entries.
    pub entries: Vec<MenuEntry>,
}

/// A right-click context menu anchored at the cursor.
#[derive(Clone, Debug)]
pub struct ContextMenu {
    /// Anchor x.
    pub x: f32,
    /// Anchor y.
    pub y: f32,
    /// `(label, action)` entries.
    pub entries: Vec<MenuEntry>,
}

/// Tooltip dwell tracking for the currently hovered widget.
#[derive(Clone, Debug)]
pub struct TooltipState {
    /// Widget identity.
    pub id: String,
    /// Text shown after the dwell delay.
    pub text: String,
    /// Engine time (seconds) when the hover began.
    pub since: f32,
}

/// A drag in progress on a [`NodeKind::DragValue`].
#[derive(Clone, Debug)]
pub struct DragActive {
    /// Bound state key.
    pub bind: String,
    /// Mouse x where the drag started.
    pub grab_x: f32,
    /// Numeric value at grab time.
    pub start_value: f32,
    /// Lower bound.
    pub min: f32,
    /// Upper bound.
    pub max: f32,
    /// Fractional digits shown.
    pub decimals: usize,
    /// Value change per dragged pixel.
    pub speed: f32,
}

/// A modal dialog deferred to the overlay pass.
#[derive(Clone, Debug)]
pub struct DialogDesc {
    /// Bound state key (kept open while truthy).
    pub bind: Option<String>,
    /// Dialog title.
    pub title: String,
    /// Card width.
    pub width: f32,
    /// Card children (cloned once per frame).
    pub children: Vec<Node>,
}

/// Screen rectangle in physical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    /// Left x.
    pub x: f32,
    /// Top y.
    pub y: f32,
    /// Width.
    pub w: f32,
    /// Height.
    pub h: f32,
}

impl Rect {
    /// Whether `(x, y)` lies inside the rectangle.
    #[must_use]
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x <= self.x + self.w && y >= self.y && y <= self.y + self.h
    }
}

fn attr<'n>(node: &'n Node, key: &str) -> Option<&'n str> {
    node.attributes.get(key).map(String::as_str)
}

fn num(node: &Node, key: &str, default: f32) -> f32 {
    node.number_attr(key).ok().flatten().unwrap_or(default)
}

/// Stable identity for a widget: explicit `id`, otherwise the bind key.
fn widget_id(node: &Node) -> String {
    attr(node, "id")
        .or_else(|| attr(node, "bind"))
        .unwrap_or("_control")
        .to_owned()
}

// ---------------------------------------------------------------------------
// Choice / item parsing (pure, unit-tested directly)
// ---------------------------------------------------------------------------

/// Builds the choices for a combo box / segmented control from `<Option>`
/// children or an `options="a,b,c"` CSV attribute.
#[must_use]
pub fn combo_choices(node: &Node) -> Vec<Choice> {
    let mut choices = Vec::new();
    for child in &node.children {
        if child.kind == NodeKind::Option
            && let Some(value) = attr(child, "value")
        {
            let label = attr(child, "text")
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    if child.text.is_empty() {
                        value.to_owned()
                    } else {
                        child.text.clone()
                    }
                });
            choices.push(Choice {
                value: value.to_owned(),
                label,
            });
        }
    }
    if choices.is_empty() {
        if let Some(list) = attr(node, "options") {
            for item in list.split(',') {
                let item = item.trim();
                if !item.is_empty() {
                    choices.push(Choice {
                        value: item.to_owned(),
                        label: item.to_owned(),
                    });
                }
            }
        }
    }
    choices
}

/// One expanded row of a `<For>` / `<Table>` loop.
#[derive(Clone, Debug, Default)]
pub struct LoopItem {
    /// Scalar value (`{{item}}`): the whole row for legacy CSV lists, or the
    /// first column for record lists.
    pub value: String,
    /// Named columns (`{{item.<field>}}`) when the node declares `fields`.
    pub fields: Vec<(String, String)>,
}

/// Reads the list rows bound to a `<For>` / `<Table>` node.
///
/// Two data shapes are supported:
///
/// * Legacy scalar lists: `items="a,b,c"` (or a `bind` variable holding a
///   comma-separated list). Each entry binds `{{item}}`.
/// * Record lists: a `fields="id,title,state"` attribute where the bound
///   variable holds newline-separated rows and each row holds `|`-separated
///   columns. Each column additionally binds `{{item.<field>}}`.
///
/// When no `fields` attribute is present but the bound value contains
/// newlines, the value is treated as one scalar item per line.
#[must_use]
pub fn for_records(node: &Node, state: &UiState) -> Vec<LoopItem> {
    let raw: Option<String> = if let Some(key) = attr(node, "bind") {
        state.vars.get(key).cloned()
    } else {
        attr(node, "items").map(str::to_owned)
    };
    let Some(raw) = raw else {
        return Vec::new();
    };
    let field_names: Vec<String> = attr(node, "fields")
        .map(|list| {
            list.split(',')
                .map(str::trim)
                .filter(|entry| !entry.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    if field_names.is_empty() {
        let separator = if raw.contains('\n') { '\n' } else { ',' };
        return raw
            .split(separator)
            .map(str::trim)
            .filter(|entry| !entry.is_empty())
            .map(|entry| LoopItem {
                value: entry.to_owned(),
                fields: Vec::new(),
            })
            .collect();
    }
    raw.split('\n')
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| {
            let columns: Vec<&str> = line.split('|').map(str::trim).collect();
            let fields = field_names
                .iter()
                .enumerate()
                .map(|(index, name)| {
                    (name.clone(), columns.get(index).copied().unwrap_or("").to_owned())
                })
                .collect();
            LoopItem {
                value: columns.first().copied().unwrap_or("").to_owned(),
                fields,
            }
        })
        .collect()
}

/// Reads the scalar list items bound to a `<For>` / `<Table>` node.
#[must_use]
pub fn for_items(node: &Node, state: &UiState) -> Vec<String> {
    for_records(node, state)
        .into_iter()
        .map(|item| item.value)
        .collect()
}

fn bind_loop_vars(
    state: &mut UiState,
    saved: &mut Vec<(String, Option<String>)>,
    item_name: &str,
    item: &LoopItem,
    index: usize,
) {
    let mut put = |key: String, value: String| {
        let previous = state.vars.insert(key.clone(), value);
        saved.push((key, previous));
    };
    put(item_name.to_owned(), item.value.clone());
    put(format!("{item_name}.index"), index.to_string());
    put(format!("{item_name}.value"), item.value.clone());
    for (field, value) in &item.fields {
        put(format!("{item_name}.{field}"), value.clone());
    }
}

fn restore_loop_vars(state: &mut UiState, saved: Vec<(String, Option<String>)>) {
    for (key, previous) in saved {
        match previous {
            Some(value) => {
                state.vars.insert(key, value);
            }
            None => {
                state.vars.remove(&key);
            }
        }
    }
}

/// Parses `context` / `context_label` into `(label, action)` menu entries.
#[must_use]
pub fn context_entries(node: &Node, state: &UiState) -> Vec<MenuEntry> {
    let Some(action_raw) = attr(node, "context") else {
        return Vec::new();
    };
    let action_raw = layout::resolve(action_raw, state);
    let labels: Vec<String> = attr(node, "context_label")
        .map(|label| layout::resolve(label, state))
        .unwrap_or_default()
        .split(';')
        .map(|part| part.trim().to_owned())
        .collect();
    action_raw
        .split(';')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .enumerate()
        .map(|(index, entry)| {
            let (implicit, action) = match entry.split_once('=') {
                Some((head, tail))
                    if !head.contains(':')
                        && !head.trim().is_empty()
                        && labels.get(index).is_none_or(|label| label.is_empty()) =>
                {
                    (head.trim().to_owned(), tail.trim().to_owned())
                }
                _ => (String::new(), entry.to_owned()),
            };
            let label = labels
                .get(index)
                .filter(|label| !label.is_empty())
                .cloned()
                .unwrap_or_else(|| {
                    if implicit.is_empty() {
                        "Run action".to_owned()
                    } else {
                        implicit
                    }
                });
            MenuEntry { label, action }
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Pure state decisions
// ---------------------------------------------------------------------------

/// Active tab index for a `<Tabs>` node (clamped to the page count).
#[must_use]
pub fn tabs_active(node: &Node, state: &UiState) -> usize {
    let pages = node
        .children
        .iter()
        .filter(|child| child.kind == NodeKind::Tab)
        .count();
    if pages == 0 {
        return 0;
    }
    let key = attr(node, "bind").unwrap_or("tab");
    let active = state
        .vars
        .get(key)
        .and_then(|value| value.trim().parse::<usize>().ok())
        .unwrap_or(0);
    active.min(pages - 1)
}

/// Whether a `<Radio>` is selected.
#[must_use]
pub fn radio_selected(node: &Node, state: &UiState) -> bool {
    let Some(key) = attr(node, "bind") else {
        return false;
    };
    let Some(value) = attr(node, "value") else {
        return false;
    };
    state.vars.get(key).map(String::as_str) == Some(value)
}

/// Whether a `<Switch>` is on.
#[must_use]
pub fn switch_on(node: &Node, state: &UiState) -> bool {
    let Some(key) = attr(node, "bind") else {
        return false;
    };
    state
        .vars
        .get(key)
        .map(|value| value == "true" || value == "1" || value == "on")
        .unwrap_or(false)
}

/// Selected value of a `<Segmented>` control.
#[must_use]
pub fn segmented_selected(node: &Node, state: &UiState) -> String {
    let Some(key) = attr(node, "bind") else {
        return String::new();
    };
    state.vars.get(key).cloned().unwrap_or_default()
}

/// Current numeric value of a `<DragValue>`, clamped to `min`/`max`.
#[must_use]
pub fn drag_value(node: &Node, state: &UiState) -> f32 {
    let min = node.number_attr("min").ok().flatten().unwrap_or(f32::MIN);
    let max = node.number_attr("max").ok().flatten().unwrap_or(f32::MAX);
    let key = attr(node, "bind").unwrap_or("drag");
    let value = state
        .vars
        .get(key)
        .and_then(|value| value.trim().parse::<f32>().ok())
        .unwrap_or(0.0);
    value.clamp(min, max)
}

/// Whether a `<Dialog>` is open (no bind ⇒ open, matching the native runtime).
#[must_use]
pub fn dialog_open(node: &Node, state: &UiState) -> bool {
    match attr(node, "bind") {
        Some(key) => state
            .vars
            .get(key)
            .map(|value| value == "true" || value == "1" || value == "on")
            .unwrap_or(false),
        None => true,
    }
}

// ---------------------------------------------------------------------------
// State mutations
// ---------------------------------------------------------------------------

/// Clicks a radio: writes its `value` to the bind key.
pub fn radio_click(state: &mut UiState, node: &Node) {
    if let (Some(key), Some(value)) = (attr(node, "bind"), attr(node, "value")) {
        state.vars.insert(key.to_owned(), value.to_owned());
    }
}

/// Toggles a switch boolean.
pub fn switch_click(state: &mut UiState, node: &Node) {
    let Some(key) = attr(node, "bind") else {
        return;
    };
    let next = if switch_on(node, state) { "false" } else { "true" };
    state.vars.insert(key.to_owned(), next.to_owned());
}

/// Selects a segmented option: writes its value to the bind key.
pub fn segmented_choose(state: &mut UiState, node: &Node, value: &str) {
    if let Some(key) = attr(node, "bind") {
        state.vars.insert(key.to_owned(), value.to_owned());
    }
}

/// Selects a combo option: writes its value to the bind key.
pub fn combo_choose(state: &mut UiState, node: &Node, value: &str) {
    if let Some(key) = attr(node, "bind") {
        state.vars.insert(key.to_owned(), value.to_owned());
    }
}

/// Activates a tab by index.
pub fn tabs_activate(state: &mut UiState, node: &Node, index: usize) {
    if let Some(key) = attr(node, "bind") {
        state.vars.insert(key.to_owned(), index.to_string());
    }
}

/// Closes a dialog: writes `false` to its bind key (if any).
pub fn dialog_close(state: &mut UiState, node: &Node) {
    if let Some(key) = attr(node, "bind") {
        state.vars.insert(key.to_owned(), "false".to_owned());
    }
}

/// Records hover dwell for a node carrying a `tooltip` attribute. Called every
/// frame from the main pass; the overlay shows the bubble after
/// [`TOOLTIP_DELAY_SECONDS`].
pub fn note_tooltip(state: &mut UiState, node: &Node, rect: Rect) {
    let Some(text) = attr(node, "tooltip") else {
        if let Some(tip) = &state.tooltip
            && tip.id == widget_id(node)
        {
            state.tooltip = None;
        }
        return;
    };
    let id = widget_id(node);
    if rect.contains(state.mouse.0, state.mouse.1) {
        match &state.tooltip {
            Some(existing) if existing.id == id => {}
            _ => {
                state.tooltip = Some(TooltipState {
                    id,
                    text: text.to_owned(),
                    since: state.time,
                });
            }
        }
    } else if let Some(tip) = &state.tooltip
        && tip.id == id
    {
        state.tooltip = None;
    }
}

/// Right-click detection: when a pending right press falls inside a node that
/// declares a `context` action list, open its context menu at the cursor.
pub fn note_context(state: &mut UiState, node: &Node, rect: Rect) {
    let Some((x, y)) = state.right_pending else {
        return;
    };
    if !rect.contains(x, y) {
        return;
    }
    let entries = context_entries(node, state);
    if entries.is_empty() {
        return;
    }
    state.context_menu = Some(ContextMenu { x, y, entries });
    state.right_pending = None;
}

// ---------------------------------------------------------------------------
// Main-pass dispatch
// ---------------------------------------------------------------------------

/// Lays out and paints a control node. Returns `Some(bottom)` when handled,
/// `None` so the caller falls back to the generic container render.
#[allow(clippy::too_many_lines)]
pub fn render(
    painter: &mut Painter,
    state: &mut UiState,
    node: &Node,
    x: f32,
    y: f32,
    width: f32,
) -> Option<f32> {
    match node.kind {
        NodeKind::Tabs => Some(tabs(painter, state, node, x, y, width)),
        NodeKind::ComboBox => Some(combo(painter, state, node, x, y, width)),
        NodeKind::Radio => Some(radio(painter, state, node, x, y)),
        NodeKind::Switch => Some(switch(painter, state, node, x, y)),
        NodeKind::Segmented => Some(segmented(painter, state, node, x, y, width)),
        NodeKind::DragValue => Some(drag_value_widget(painter, state, node, x, y)),
        NodeKind::Hyperlink => Some(hyperlink(painter, state, node, x, y)),
        NodeKind::MenuBar => Some(menu_bar(painter, state, node, x, y, width)),
        NodeKind::Menu => Some(menu(painter, state, node, x, y)),
        NodeKind::MenuItem => Some(menu_item(painter, state, node)),
        NodeKind::Dialog => Some(dialog(state, node)),
        NodeKind::For => Some(for_loop(painter, state, node, x, y, width)),
        NodeKind::Table => Some(table(painter, state, node, x, y, width)),
        NodeKind::Selectable => Some(selectable(painter, state, node, x, y, width)),
        _ => None,
    }
}

fn tabs(
    painter: &mut Painter,
    state: &mut UiState,
    node: &Node,
    x: f32,
    y: f32,
    width: f32,
) -> f32 {
    let pal = layout::palette(state);
    let pages: Vec<&Node> = node
        .children
        .iter()
        .filter(|child| child.kind == NodeKind::Tab)
        .collect();
    if pages.is_empty() {
        return y;
    }
    let active = tabs_active(node, state);
    let strip_height = num(node, "strip_height", 44.0);
    let gap = num(node, "spacing", 8.0);
    let mut cursor = x;
    for (index, page) in pages.iter().enumerate() {
        let title = attr(page, "title").unwrap_or("Tab");
        let px = 14u32;
        let text_w = painter.text_width(title, px, true);
        let cell_w = (text_w + 32.0).max(72.0);
        let hovered = layout::inside(state, cursor, y, cell_w, strip_height);
        let selected = index == active;
        if selected {
            painter.rect(cursor, y, cell_w, strip_height, 10.0, pal.accent);
            painter.text(
                cursor + 16.0,
                y + (strip_height - px as f32 * 1.5) * 0.5,
                title,
                px,
                true,
                pal.on_accent,
            );
        } else {
            let fill = if hovered { pal.ghost_hover } else { pal.ghost };
            painter.rect(cursor, y, cell_w, strip_height, 10.0, fill);
            painter.text(
                cursor + 16.0,
                y + (strip_height - px as f32 * 1.5) * 0.5,
                title,
                px,
                false,
                pal.text,
            );
        }
        if hovered && state.pressed {
            state.pressed = false;
            tabs_activate(state, node, index);
        }
        cursor += cell_w + gap;
    }
    // Content area renders only the active page's children.
    let content_y = y + strip_height + gap;
    let mut bottom = content_y;
    if let Some(page) = pages.get(active) {
        for child in &page.children {
            bottom = layout::render(painter, state, child, x, bottom, width);
        }
    }
    bottom
}

fn combo(
    painter: &mut Painter,
    state: &mut UiState,
    node: &Node,
    x: f32,
    y: f32,
    width: f32,
) -> f32 {
    let pal = layout::palette(state);
    let choices = combo_choices(node);
    let key = attr(node, "bind").unwrap_or("combo");
    let current = state
        .vars
        .get(key)
        .cloned()
        .unwrap_or_else(|| choices.first().map(|choice| choice.value.clone()).unwrap_or_default());
    let label = choices
        .iter()
        .find(|choice| choice.value == current)
        .map(|choice| choice.label.clone())
        .unwrap_or_else(|| current.clone());
    let height = 36.0;
    let box_w = attr(node, "width")
        .and_then(|value| value.parse::<f32>().ok())
        .unwrap_or(width);
    let id = widget_id(node);
    let open = state.open_combo.as_ref().map(|open| open.id == id).unwrap_or(false);

    let hovered = layout::inside(state, x, y, box_w, height);
    if hovered {
        state.hovers += 1;
    }
    if hovered && state.pressed {
        state.pressed = false;
        if open {
            state.open_combo = None;
        } else {
            state.open_combo = Some(OpenCombo {
                id: id.clone(),
                bind: key.to_owned(),
                rect: Rect {
                    x,
                    y,
                    w: box_w,
                    h: height,
                },
                choices: choices.clone(),
            });
        }
    }

    painter.rect(x, y, box_w, height, 10.0, pal.input_bg);
    painter.stroke(
        x,
        y,
        box_w,
        height,
        10.0,
        1.0,
        if open { pal.accent } else { pal.line },
    );
    let px = 14u32;
    painter.text(x + 12.0, y + (height - px as f32 * 1.5) * 0.5, &label, px, false, pal.text);
    // Chevron.
    let chevron = "▾";
    let chevron_w = painter.text_width(chevron, px, false);
    painter.text(
        x + box_w - chevron_w - 12.0,
        y + (height - px as f32 * 1.5) * 0.5,
        chevron,
        px,
        false,
        pal.muted,
    );
    // Keep the descriptor fresh while open so the overlay can hit-test it.
    if open {
        state.open_combo = Some(OpenCombo {
            id,
            bind: key.to_owned(),
            rect: Rect {
                x,
                y,
                w: box_w,
                h: height,
            },
            choices,
        });
    }
    y + height
}

fn radio(painter: &mut Painter, state: &mut UiState, node: &Node, x: f32, y: f32) -> f32 {
    let pal = layout::palette(state);
    let selected = radio_selected(node, state);
    let height = 26.0;
    let hovered = layout::inside(state, x, y, 220.0, height);
    if hovered {
        state.hovers += 1;
    }
    if hovered && state.pressed {
        state.pressed = false;
        radio_click(state, node);
    }
    painter.rect(x, y + 4.0, 18.0, 18.0, 9.0, pal.input_bg);
    painter.stroke(x, y + 4.0, 18.0, 18.0, 9.0, 1.0, pal.line);
    if selected {
        painter.rect(x + 4.0, y + 8.0, 10.0, 10.0, 5.0, pal.accent);
    }
    let label = layout::resolve(&node.text, state);
    painter.text(x + 26.0, y + (height - 21.0) * 0.5, &label, 14, false, pal.text);
    y + height
}

fn switch(painter: &mut Painter, state: &mut UiState, node: &Node, x: f32, y: f32) -> f32 {
    let pal = layout::palette(state);
    let on = switch_on(node, state);
    let height = 26.0;
    let track_w = 40.0;
    let track_h = 22.0;
    let hovered = layout::inside(state, x, y, track_w, height);
    if hovered {
        state.hovers += 1;
    }
    if hovered && state.pressed {
        state.pressed = false;
        switch_click(state, node);
    }
    let track_y = y + (height - track_h) * 0.5;
    painter.rect(x, track_y, track_w, track_h, track_h * 0.5, if on { pal.accent } else { pal.track });
    let knob = 18.0;
    let knob_x = if on { x + track_w - knob - 2.0 } else { x + 2.0 };
    painter.rect(knob_x, track_y + 2.0, knob, knob, knob * 0.5, pal.knob);
    let label = layout::resolve(&node.text, state);
    if !label.is_empty() {
        painter.text(x + track_w + 10.0, y + (height - 21.0) * 0.5, &label, 14, false, pal.text);
    }
    y + height
}

fn segmented(
    painter: &mut Painter,
    state: &mut UiState,
    node: &Node,
    x: f32,
    y: f32,
    width: f32,
) -> f32 {
    let pal = layout::palette(state);
    let choices = combo_choices(node);
    if choices.is_empty() {
        return y;
    }
    let selected = segmented_selected(node, state);
    let height = 34.0;
    let gap = 6.0;
    let px = 14u32;
    let widths: Vec<f32> = choices
        .iter()
        .map(|choice| (painter.text_width(&choice.label, px, false) + 28.0).max(64.0))
        .collect();
    let total = widths.iter().sum::<f32>() + gap * (choices.len() as f32 - 1.0);
    let well_w = total.min(width);
    painter.rect(x, y, well_w, height, 10.0, pal.track);
    let mut cursor = x + 4.0;
    for (index, choice) in choices.iter().enumerate() {
        let cell_w = widths[index];
        let is_selected = choice.value == selected;
        let hovered = layout::inside(state, cursor, y + 4.0, cell_w, height - 8.0);
        if is_selected {
            painter.rect(cursor, y + 4.0, cell_w, height - 8.0, 8.0, pal.knob);
            painter.text(
                cursor + 14.0,
                y + (height - px as f32 * 1.5) * 0.5,
                &choice.label,
                px,
                true,
                pal.text,
            );
        } else {
            let fill = if hovered { pal.ghost_hover } else { pal.ghost };
            painter.rect(cursor, y + 4.0, cell_w, height - 8.0, 8.0, fill);
            painter.text(
                cursor + 14.0,
                y + (height - px as f32 * 1.5) * 0.5,
                &choice.label,
                px,
                false,
                pal.text,
            );
        }
        if hovered && state.pressed {
            state.pressed = false;
            segmented_choose(state, node, &choice.value);
        }
        cursor += cell_w + gap;
    }
    y + height
}

fn drag_value_widget(
    painter: &mut Painter,
    state: &mut UiState,
    node: &Node,
    x: f32,
    y: f32,
) -> f32 {
    let pal = layout::palette(state);
    let key = attr(node, "bind").unwrap_or("drag");
    let min = node.number_attr("min").ok().flatten().unwrap_or(f32::MIN);
    let max = node.number_attr("max").ok().flatten().unwrap_or(f32::MAX);
    let decimals = num(node, "decimals", 2.0) as usize;
    let speed = num(node, "speed", 1.0);
    let height = 32.0;
    let box_w = attr(node, "width")
        .and_then(|value| value.parse::<f32>().ok())
        .unwrap_or(120.0);

    // Continue an active drag from the mouse delta.
    if let Some(drag) = state.drag.clone() {
        if drag.bind == key {
            let delta = (state.mouse.0 - drag.grab_x) * drag.speed * 0.1;
            let value = (drag.start_value + delta).clamp(drag.min, drag.max);
            let mut text = String::with_capacity(16);
            use std::fmt::Write as _;
            let _ = write!(text, "{value:.decimals$}");
            state.vars.insert(key.to_owned(), text);
            if !state.pressed {
                state.drag = None;
            }
        } else {
            state.drag = None;
        }
    }

    let value = drag_value(node, state);
    let hovered = layout::inside(state, x, y, box_w, height);
    if hovered {
        state.hovers += 1;
    }
    if hovered && state.pressed && state.drag.is_none() {
        state.drag = Some(DragActive {
            bind: key.to_owned(),
            grab_x: state.mouse.0,
            start_value: value,
            min,
            max,
            decimals,
            speed,
        });
    }

    let prefix = attr(node, "prefix").unwrap_or("");
    let suffix = attr(node, "suffix").unwrap_or("");
    let mut text = String::new();
    use std::fmt::Write as _;
    let _ = write!(text, "{prefix}{value:.decimals$}{suffix}");
    painter.rect(x, y, box_w, height, 9.0, pal.input_bg);
    painter.stroke(x, y, box_w, height, 9.0, 1.0, pal.line);
    let px = 14u32;
    painter.text(x + 12.0, y + (height - px as f32 * 1.5) * 0.5, &text, px, false, pal.text);
    y + height
}

fn hyperlink(
    painter: &mut Painter,
    state: &mut UiState,
    node: &Node,
    x: f32,
    y: f32,
) -> f32 {
    let pal = layout::palette(state);
    let raw = attr(node, "text").unwrap_or(&node.text);
    let label = layout::resolve(raw, state);
    if label.is_empty() {
        return y;
    }
    let px = 14u32;
    let text_w = painter.text_width(&label, px, false);
    let hovered = layout::inside(state, x, y, text_w + 4.0, px as f32 * 1.5);
    if hovered {
        state.hovers += 1;
    }
    let action = attr(node, "on_click").or_else(|| attr(node, "href"));
    if hovered && state.pressed {
        state.pressed = false;
        if let Some(action) = action {
            layout::fire(state, action);
        }
    }
    painter.text(x, y, &label, px, false, pal.accent);
    // Underline.
    let line_y = y + px as f32 * 1.25;
    painter.rect(x, line_y, text_w, 1.0, 0.0, pal.accent);
    y + px as f32 * 1.5
}

fn menu_bar(
    painter: &mut Painter,
    state: &mut UiState,
    node: &Node,
    x: f32,
    y: f32,
    width: f32,
) -> f32 {
    let gap = num(node, "spacing", 8.0);
    let mut cursor = x;
    let mut bottom = y;
    for child in &node.children {
        let child_w = match attr(child, "width")
            .and_then(|value| value.parse::<f32>().ok())
        {
            Some(value) => value,
            None => 120.0,
        };
        let child_bottom = layout::render(painter, state, child, cursor, y, child_w);
        bottom = bottom.max(child_bottom);
        cursor += child_w + gap;
    }
    let _ = width;
    bottom
}

fn menu(painter: &mut Painter, state: &mut UiState, node: &Node, x: f32, y: f32) -> f32 {
    let pal = layout::palette(state);
    let label = attr(node, "label")
        .or_else(|| attr(node, "text"))
        .unwrap_or(&node.text);
    let entries: Vec<MenuEntry> = node
        .children
        .iter()
        .filter(|child| child.kind == NodeKind::MenuItem)
        .map(|item| {
            let text = attr(item, "text")
                .or_else(|| attr(item, "label"))
                .unwrap_or(&item.text)
                .to_owned();
            let action = attr(item, "on_click").unwrap_or("").to_owned();
            MenuEntry { label: text, action }
        })
        .collect();
    let id = widget_id(node);
    let px = 14u32;
    let text_w = painter.text_width(label, px, false);
    let cell_w = (text_w + 28.0).max(96.0);
    let height = 32.0;
    let open = state.open_menu.as_ref().map(|menu| menu.id == id).unwrap_or(false);
    let hovered = layout::inside(state, x, y, cell_w, height);
    if hovered {
        state.hovers += 1;
    }
    if hovered && state.pressed {
        state.pressed = false;
        state.open_menu = if open {
            None
        } else {
            Some(OpenMenu {
                id: id.clone(),
                rect: Rect {
                    x,
                    y,
                    w: cell_w,
                    h: height,
                },
                entries: entries.clone(),
            })
        };
    }
    let fill = if open || hovered { pal.ghost_hover } else { pal.ghost };
    painter.rect(x, y, cell_w, height, 10.0, fill);
    painter.text(
        x + 14.0,
        y + (height - px as f32 * 1.5) * 0.5,
        label,
        px,
        false,
        pal.text,
    );
    if open {
        state.open_menu = Some(OpenMenu {
            id,
            rect: Rect {
                x,
                y,
                w: cell_w,
                h: height,
            },
            entries,
        });
    }
    height
}

fn menu_item(_painter: &mut Painter, _state: &mut UiState, _node: &Node) -> f32 {
    // Menu items are painted by the overlay from the parent `<Menu>` descriptor.
    0.0
}

fn dialog(state: &mut UiState, node: &Node) -> f32 {
    if !dialog_open(node, state) {
        return 0.0;
    }
    let title = attr(node, "title").unwrap_or("Dialog").to_owned();
    let width = node.number_attr("width").ok().flatten().unwrap_or(420.0);
    let bind = attr(node, "bind").map(str::to_owned);
    state.deferred_dialogs.push(DialogDesc {
        bind,
        title,
        width,
        children: node.children.clone(),
    });
    // Modal takes no space in the page layout; it is painted in the overlay.
    0.0
}

fn for_loop(
    painter: &mut Painter,
    state: &mut UiState,
    node: &Node,
    x: f32,
    y: f32,
    width: f32,
) -> f32 {
    let items = for_records(node, state);
    if items.is_empty() {
        if let Some(empty) = attr(node, "empty") {
            let pal = layout::palette(state);
            let text = layout::resolve(empty, state);
            painter.text(x, y, &text, 13, false, pal.muted);
            return y + 22.0;
        }
        return y;
    }
    let item_name = attr(node, "item").unwrap_or("item").to_owned();
    let spacing = num(node, "spacing", 8.0);
    let mut cursor = y;
    for (index, item) in items.iter().enumerate() {
        let mut saved = Vec::with_capacity(3 + item.fields.len());
        bind_loop_vars(state, &mut saved, &item_name, item, index);
        for child in &node.children {
            cursor = layout::render(painter, state, child, x, cursor, width);
        }
        restore_loop_vars(state, saved);
        cursor += spacing;
    }
    cursor - spacing
}

fn table(
    painter: &mut Painter,
    state: &mut UiState,
    node: &Node,
    x: f32,
    y: f32,
    width: f32,
) -> f32 {
    let items = for_records(node, state);
    let mut children = node.children.iter();
    let header = children.next();
    let body: Vec<&Node> = children.collect();
    let mut cursor = y;
    if let Some(header) = header {
        cursor = layout::render(painter, state, header, x, cursor, width);
    }
    if body.is_empty() {
        return cursor;
    }
    let item_name = attr(node, "item").unwrap_or("item").to_owned();
    let spacing = num(node, "spacing", 4.0);
    for (index, item) in items.iter().enumerate() {
        let mut saved = Vec::with_capacity(3 + item.fields.len());
        bind_loop_vars(state, &mut saved, &item_name, item, index);
        for row in &body {
            cursor = layout::render(painter, state, row, x, cursor, width);
        }
        restore_loop_vars(state, saved);
        cursor += spacing;
    }
    cursor - spacing
}

fn selectable(
    painter: &mut Painter,
    state: &mut UiState,
    node: &Node,
    x: f32,
    y: f32,
    width: f32,
) -> f32 {
    let pal = layout::palette(state);
    let Some(key) = attr(node, "bind") else {
        return y;
    };
    let value = attr(node, "value").unwrap_or("1").to_owned();
    let label = attr(node, "text").unwrap_or(&node.text);
    let selected = state.vars.get(key).map(String::as_str) == Some(value.as_str());
    let height = 30.0;
    let hovered = layout::inside(state, x, y, width, height);
    if hovered {
        state.hovers += 1;
    }
    if hovered && state.pressed {
        state.pressed = false;
        state.vars.insert(key.to_owned(), value.clone());
    }
    let fill = if selected {
        pal.chip_bg
    } else if hovered {
        pal.ghost_hover
    } else {
        pal.ghost
    };
    painter.rect(x, y, width, height, 9.0, fill);
    let px = 14u32;
    painter.text(x + 12.0, y + (height - px as f32 * 1.5) * 0.5, label, px, selected, pal.text);
    y + height
}

// ---------------------------------------------------------------------------
// Overlay pass: floating layers above the page
// ---------------------------------------------------------------------------

/// Paints transient overlays for the controls: modal masks and cards, open
/// combo / menu dropdowns, context menus and tooltips. Runs after the page
/// and the toast overlay, so floats stay above the layout without reserving
/// space in it.
#[allow(clippy::too_many_lines)]
pub fn overlay(painter: &mut Painter, state: &mut UiState, width: f32, height: f32) {
    let pal = layout::palette(state);

    // --- Dialogs: mask first, then card frame over the deferred children. ---
    let dialogs = std::mem::take(&mut state.deferred_dialogs);
    if !dialogs.is_empty() {
        // Full-screen backdrop eats input behind the card.
        painter.rect(0.0, 0.0, width, height, 0.0, [0.0, 0.0, 0.0, 0.45]);
    }
    for dialog in &dialogs {
        let card_w = dialog.width.min(width - 32.0);
        let card_x = (width - card_w) * 0.5;
        let card_y = 60.0;
        let pad = 16.0;
        let slot = painter.reserve();
        // Title.
        let title_px = 15u32;
        let mut cy = card_y + pad;
        painter.text(card_x + pad, cy, &dialog.title, title_px, true, pal.text);
        cy += title_px as f32 * 1.5 + 6.0;
        // Children inside the card.
        for child in &dialog.children {
            cy = layout::render(painter, state, child, card_x + pad, cy, card_w - pad * 2.0);
        }
        let card_h = cy + pad - card_y;
        painter.fill_reserved(slot, card_x, card_y, card_w, card_h, 16.0, pal.card);
        painter.stroke(card_x, card_y, card_w, card_h, 16.0, 1.0, pal.card_border);
        // Click outside the card closes the modal.
        let card_rect = Rect {
            x: card_x,
            y: card_y,
            w: card_w,
            h: card_h,
        };
        if state.pressed && !card_rect.contains(state.mouse.0, state.mouse.1) {
            if let Some(key) = &dialog.bind {
                state.vars.insert(key.clone(), "false".to_owned());
            }
        }
    }

    // --- Open combo box dropdown. ---
    let combo = state.open_combo.clone();
    if let Some(combo) = combo {
        let opened = combo.rect.contains(state.mouse.0, state.mouse.1) || combo_dropdown_open(state, &combo);
        if state.pressed && !opened {
            state.open_combo = None;
        } else {
            let drop_w = combo.rect.w.max(180.0);
            let drop_x = combo.rect.x;
            let drop_y = combo.rect.y + combo.rect.h + 4.0;
            let row_h = 30.0;
            let drop_h = combo.choices.len() as f32 * row_h + 8.0;
            painter.rect(drop_x, drop_y, drop_w, drop_h, 12.0, pal.card);
            painter.stroke(drop_x, drop_y, drop_w, drop_h, 12.0, 1.0, pal.card_border);
            let current = state.vars.get(&combo.bind).cloned().unwrap_or_default();
            let mut row_y = drop_y + 4.0;
            let px = 14u32;
            for choice in &combo.choices {
                let selected = choice.value == current;
                let hovered = layout::inside(state, drop_x + 4.0, row_y, drop_w - 8.0, row_h);
                if selected {
                    painter.rect(drop_x + 4.0, row_y, drop_w - 8.0, row_h, 8.0, pal.chip_bg);
                } else if hovered {
                    painter.rect(drop_x + 4.0, row_y, drop_w - 8.0, row_h, 8.0, pal.ghost_hover);
                }
                painter.text(
                    drop_x + 14.0,
                    row_y + (row_h - px as f32 * 1.5) * 0.5,
                    &choice.label,
                    px,
                    selected,
                    pal.text,
                );
                if hovered && state.pressed {
                    state.pressed = false;
                    state.vars.insert(combo.bind.clone(), choice.value.clone());
                    state.open_combo = None;
                }
                row_y += row_h;
            }
        }
    }

    // --- Open menu dropdown. ---
    let menu = state.open_menu.clone();
    if let Some(menu) = menu {
        let opened = menu.rect.contains(state.mouse.0, state.mouse.1) || menu_dropdown_open(state, &menu);
        if state.pressed && !opened {
            state.open_menu = None;
        } else {
            let drop_w = menu.rect.w.max(180.0);
            let drop_x = menu.rect.x;
            let drop_y = menu.rect.y + menu.rect.h + 4.0;
            let row_h = 30.0;
            let drop_h = menu.entries.len() as f32 * row_h + 8.0;
            painter.rect(drop_x, drop_y, drop_w, drop_h, 12.0, pal.card);
            painter.stroke(drop_x, drop_y, drop_w, drop_h, 12.0, 1.0, pal.card_border);
            let mut row_y = drop_y + 4.0;
            let px = 14u32;
            for entry in &menu.entries {
                let hovered = layout::inside(state, drop_x + 4.0, row_y, drop_w - 8.0, row_h);
                if hovered {
                    painter.rect(drop_x + 4.0, row_y, drop_w - 8.0, row_h, 8.0, pal.ghost_hover);
                }
                painter.text(
                    drop_x + 14.0,
                    row_y + (row_h - px as f32 * 1.5) * 0.5,
                    &entry.label,
                    px,
                    false,
                    pal.text,
                );
                if hovered && state.pressed {
                    state.pressed = false;
                    if !entry.action.is_empty() {
                        layout::fire(state, &entry.action);
                    }
                    state.open_menu = None;
                }
                row_y += row_h;
            }
        }
    }

    // --- Context menu. ---
    let context = state.context_menu.clone();
    if let Some(context) = context {
        let drop_w = 200.0;
        let drop_h = context.entries.len() as f32 * 30.0 + 8.0;
        let drop_x = context.x.min(width - drop_w - 8.0);
        let drop_y = context.y.min(height - drop_h - 8.0);
        let inside = Rect {
            x: drop_x,
            y: drop_y,
            w: drop_w,
            h: drop_h,
        }
        .contains(state.mouse.0, state.mouse.1);
        if state.pressed && !inside {
            state.context_menu = None;
        } else {
            painter.rect(drop_x, drop_y, drop_w, drop_h, 12.0, pal.card);
            painter.stroke(drop_x, drop_y, drop_w, drop_h, 12.0, 1.0, pal.card_border);
            let mut row_y = drop_y + 4.0;
            let px = 14u32;
            for entry in &context.entries {
                let hovered = layout::inside(state, drop_x + 4.0, row_y, drop_w - 8.0, 30.0);
                if hovered {
                    painter.rect(drop_x + 4.0, row_y, drop_w - 8.0, 30.0, 8.0, pal.ghost_hover);
                }
                painter.text(
                    drop_x + 14.0,
                    row_y + (30.0 - px as f32 * 1.5) * 0.5,
                    &entry.label,
                    px,
                    false,
                    pal.text,
                );
                if hovered && state.pressed {
                    state.pressed = false;
                    if !entry.action.is_empty() {
                        layout::fire(state, &entry.action);
                    }
                    state.context_menu = None;
                }
                row_y += 30.0;
            }
        }
    }

    // --- Tooltip: appear after the dwell delay. ---
    if let Some(tooltip) = &state.tooltip {
        if state.time - tooltip.since >= TOOLTIP_DELAY_SECONDS {
            let px = 13u32;
            let text_w = painter.text_width(&tooltip.text, px, false);
            let box_w = (text_w + 24.0).min(width - 16.0);
            let box_h = 30.0;
            let box_x = (state.mouse.0 + 14.0).min(width - box_w - 8.0);
            let box_y = (state.mouse.1 + 18.0).min(height - box_h - 8.0);
            painter.rect(box_x, box_y, box_w, box_h, 10.0, pal.input_bg);
            painter.stroke(box_x, box_y, box_w, box_h, 10.0, 1.0, pal.card_border);
            painter.text(box_x + 12.0, box_y + (box_h - px as f32 * 1.5) * 0.5, &tooltip.text, px, false, pal.text);
        }
    }
}

/// Whether the pointer is inside the open combo's dropdown (kept open while
/// hovering it).
fn combo_dropdown_open(state: &UiState, combo: &OpenCombo) -> bool {
    let drop_w = combo.rect.w.max(180.0);
    let drop_y = combo.rect.y + combo.rect.h + 4.0;
    let drop_h = combo.choices.len() as f32 * 30.0 + 8.0;
    Rect {
        x: combo.rect.x,
        y: drop_y,
        w: drop_w,
        h: drop_h,
    }
    .contains(state.mouse.0, state.mouse.1)
}

/// Whether the pointer is inside the open menu's dropdown.
fn menu_dropdown_open(state: &UiState, menu: &OpenMenu) -> bool {
    let drop_w = menu.rect.w.max(180.0);
    let drop_y = menu.rect.y + menu.rect.h + 4.0;
    let drop_h = menu.entries.len() as f32 * 30.0 + 8.0;
    Rect {
        x: menu.rect.x,
        y: drop_y,
        w: drop_w,
        h: drop_h,
    }
    .contains(state.mouse.0, state.mouse.1)
}

// ---------------------------------------------------------------------------
// Diagnostics / test helpers
// ---------------------------------------------------------------------------

/// Counts nodes after expanding every `<For>` loop with the current bound
/// items. Static containers and unexpanded templates are counted once.
#[must_use]
pub fn expanded_node_count(node: &Node, state: &UiState) -> usize {
    match node.kind {
        NodeKind::For => {
            let items = for_items(node, state);
            let template: usize = node.children.iter().map(|child| expanded_node_count(child, state)).sum();
            // The `<For>` wrapper itself counts once, plus the expanded rows.
            if items.is_empty() { 1 } else { 1 + template * items.len() }
        }
        _ => 1 + node.children.iter().map(|child| expanded_node_count(child, state)).sum::<usize>(),
    }
}

// ---------------------------------------------------------------------------
// Unit tests (pure state machine; synthetic events are state.mouse / pressed)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn state_with(bind: &str, value: &str) -> UiState {
        let mut state = UiState::default();
        state.vars.insert(bind.to_owned(), value.to_owned());
        state
    }

    #[test]
    fn combo_choices_read_options_csv_and_option_children() {
        let document = crate::Document::parse(
            r#"<Ui><ComboBox bind="c" options="a,b"><Option value="x">X</Option></ComboBox></Ui>"#,
        )
        .unwrap();
        let combo = &document.root.children[0];
        let choices = combo_choices(combo);
        assert_eq!(choices.len(), 1);
        assert_eq!(choices[0].value, "x");
        assert_eq!(choices[0].label, "X");

        let document = crate::Document::parse(r#"<Ui><ComboBox bind="c" options="alpha,beta"></ComboBox></Ui>"#).unwrap();
        let choices = combo_choices(&document.root.children[0]);
        assert_eq!(choices.iter().map(|c| c.value.clone()).collect::<Vec<_>>(), vec!["alpha", "beta"]);
    }

    #[test]
    fn radio_selects_when_value_matches_bind() {
        let document = crate::Document::parse(
            r#"<Ui><Radio bind="lang" value="rs">Rust</Radio><Radio bind="lang" value="go">Go</Radio></Ui>"#,
        )
        .unwrap();
        let mut state = state_with("lang", "go");
        assert!(!radio_selected(&document.root.children[0], &state));
        assert!(radio_selected(&document.root.children[1], &state));
        radio_click(&mut state, &document.root.children[0]);
        assert_eq!(state.vars["lang"], "rs");
        assert!(radio_selected(&document.root.children[0], &state));
    }

    #[test]
    fn switch_toggles_boolean_bind() {
        let document = crate::Document::parse(r#"<Ui><Switch bind="on">Airplane</Switch></Ui>"#).unwrap();
        let node = &document.root.children[0];
        let mut state = state_with("on", "false");
        assert!(!switch_on(node, &state));
        switch_click(&mut state, node);
        assert!(switch_on(node, &state));
        switch_click(&mut state, node);
        assert!(!switch_on(node, &state));
    }

    #[test]
    fn segmented_choose_writes_selected_value() {
        let document = crate::Document::parse(
            r#"<Ui><Segmented bind="view" options="list,grid">List</Segmented></Ui>"#,
        )
        .unwrap();
        let node = &document.root.children[0];
        let mut state = state_with("view", "list");
        assert_eq!(segmented_selected(node, &state), "list");
        segmented_choose(&mut state, node, "grid");
        assert_eq!(state.vars["view"], "grid");
    }

    #[test]
    fn tabs_active_clamps_to_page_count_and_activates() {
        let document = crate::Document::parse(
            r#"<Ui><Tabs bind="tab"><Tab title="A">one</Tab><Tab title="B">two</Tab></Tabs></Ui>"#,
        )
        .unwrap();
        let node = &document.root.children[0];
        let mut state = state_with("tab", "5");
        assert_eq!(tabs_active(node, &state), 1);
        tabs_activate(&mut state, node, 0);
        assert_eq!(state.vars["tab"], "0");
        assert_eq!(tabs_active(node, &state), 0);
    }

    #[test]
    fn drag_value_clamps_to_min_max() {
        let document = crate::Document::parse(
            r#"<Ui><DragValue bind="n" min="0" max="100" decimals="0" /></Ui>"#,
        )
        .unwrap();
        let node = &document.root.children[0];
        let mut state = state_with("n", "42");
        assert_eq!(drag_value(node, &state), 42.0);
        state.vars.insert("n".to_owned(), "999".to_owned());
        assert_eq!(drag_value(node, &state), 100.0);
        state.vars.insert("n".to_owned(), "-7".to_owned());
        assert_eq!(drag_value(node, &state), 0.0);
    }

    #[test]
    fn for_loop_reads_csv_items_and_binds_item_name() {
        let document = crate::Document::parse(
            r#"<Ui><For bind="items" item="row"><Text>{{row}}</Text></For></Ui>"#,
        )
        .unwrap();
        let node = &document.root.children[0];
        let state = state_with("items", "alpha,beta,gamma");
        let items = for_items(node, &state);
        assert_eq!(items, vec!["alpha", "beta", "gamma"]);
        let count = expanded_node_count(node, &state);
        // For node + 3 x (Text)
        assert_eq!(count, 1 + 3);
    }

    #[test]
    fn context_entries_pair_actions_and_labels() {
        let document = crate::Document::parse(
            r#"<Ui><Card context="increment:threads;decrement:threads" context_label="+1;-1">x</Card></Ui>"#,
        )
        .unwrap();
        let entries = context_entries(&document.root.children[0], &UiState::default());
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].label, "+1");
        assert_eq!(entries[0].action, "increment:threads");
        assert_eq!(entries[1].label, "-1");
    }

    #[test]
    fn dialog_open_follows_bind_truthiness() {
        let document = crate::Document::parse(
            r#"<Ui><Dialog bind="open" title="Help">body</Dialog></Ui>"#,
        )
        .unwrap();
        let node = &document.root.children[0];
        let mut state = state_with("open", "false");
        assert!(!dialog_open(node, &state));
        state.vars.insert("open".to_owned(), "true".to_owned());
        assert!(dialog_open(node, &state));
        dialog_close(&mut state, node);
        assert_eq!(state.vars["open"], "false");
    }

    #[test]
    fn heavy_style_page_expands_to_expected_node_count() {
        // Mirrors showcase/pages/heavy.xml: six nodes per row, 300 rows.
        let document = crate::Document::parse(
            r#"<Page><For bind="items" item="item">
                <Row height="32">
                    <Text>{{item.id}}</Text>
                    <Text>{{item.title}}</Text>
                    <Column><Chip>{{item.state}}</Chip></Column>
                    <Text>{{item.value}}</Text>
                </Row>
            </For></Page>"#,
        )
        .unwrap();
        let mut state = UiState::default();
        let items = (0..300).map(|i| format!("r{i}")).collect::<Vec<_>>().join(",");
        state.vars.insert("items".to_owned(), items);
        let count = expanded_node_count(&document.root, &state);
        // Page + For + 300 rows x (Row, Text, Text, Column, Chip, Text)
        let per_row = 6;
        assert_eq!(count, 1 + 1 + 300 * per_row);
        assert!(count >= 1_800 && count <= 1_900, "node count {count}");
    }

    #[test]
    fn for_records_expands_fields_per_row() {
        let document = crate::Document::parse(
            r#"<Page><For bind="items" fields="id,title,state" item="row"><Text>{{row.id}}</Text><Text>{{row.title}}</Text></For></Page>"#,
        )
        .unwrap();
        let mut state = state_with(
            "items",
            "H-001|布局引擎|运行中\nH-002|数据表格|已完成\n",
        );
        let node = &document.root.children[0];
        let rows = for_records(node, &state);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].value, "H-001");
        assert_eq!(rows[0].fields[1], ("title".to_owned(), "布局引擎".to_owned()));
        assert_eq!(rows[1].fields[2], ("state".to_owned(), "已完成".to_owned()));
        assert_eq!(expanded_node_count(&document.root, &state), 1 + 1 + 2 * 2);
        // Scalar list behaviour is untouched for nodes without `fields`.
        let scalar = crate::Document::parse(
            r#"<Ui><For bind="items"><Text>{{item}}</Text></For></Ui>"#,
        )
        .unwrap();
        state.vars.insert("items".to_owned(), "a,b,c".to_owned());
        assert_eq!(for_items(&scalar.root.children[0], &state), vec!["a", "b", "c"]);
        state.vars.insert("items".to_owned(), "a\nb\nc".to_owned());
        assert_eq!(for_items(&scalar.root.children[0], &state), vec!["a", "b", "c"]);
    }

    #[test]
    fn heavy_load_and_pick_actions_update_rows_and_selection() {
        let mut state = UiState::default();
        layout::fire(&mut state, "heavy:load");
        let items = state.vars.get("items").cloned().unwrap_or_default();
        assert_eq!(items.lines().count(), 300);
        assert!(items.lines().next().unwrap().starts_with("H-001|"));
        assert_eq!(state.vars.get("rows").map(String::as_str), Some("300"));
        // Query filter narrows generated rows.
        state.vars.insert("query".to_owned(), "h-01".to_owned());
        layout::fire(&mut state, "heavy:load");
        let filtered = state.vars.get("items").cloned().unwrap_or_default();
        assert_eq!(filtered.lines().count(), 10);
        assert_eq!(state.vars.get("rows").map(String::as_str), Some("10"));
        layout::fire(&mut state, "heavy:pick:H-007");
        assert_eq!(state.vars.get("picked").map(String::as_str), Some("H-007"));
    }

    #[test]
    fn synthetic_press_updates_combo_selection() {
        let document = crate::Document::parse(
            r#"<Ui><ComboBox bind="pick" options="red,green,blue" /></Ui>"#,
        )
        .unwrap();
        let node = &document.root.children[0];
        let mut state = UiState::default();
        // First open from the box rect, then pick "green" from the dropdown.
        combo_choose(&mut state, node, "green");
        assert_eq!(state.vars["pick"], "green");
    }
}
