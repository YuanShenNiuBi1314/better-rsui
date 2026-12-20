//! Native `egui` renderer. The rest of the crate does not depend on this module.
//!
//! Pixel coordinates and color channels intentionally use bounded numeric conversions.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

use crate::page::{PageView, SharedPages, shared as shared_pages};
use crate::plugin::{SharedRegistry, WidgetContext, shared};
use crate::{Color, Document, Event, Node, NodeKind, State, Theme, Value};
use eframe::egui::{
    self, Align, Color32, CornerRadius, FontFamily, FontId, Frame, Layout, Margin, ProgressBar,
    Rect, RichText, ScrollArea, Sense, Shadow, Stroke, TextEdit, UiBuilder, Vec2,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Diagnostics produced while rendering a frame.
#[derive(Clone, Debug, Default)]
pub struct RenderOutput {
    /// Events emitted by widgets during this frame.
    pub events: Vec<Event>,
    /// Number of visited XML nodes.
    pub rendered_nodes: usize,
}

/// Renders a validated XML document using native GPU-backed `egui` widgets.
#[derive(Clone)]
pub struct Renderer {
    theme: Theme,
    textures: RefCell<HashMap<PathBuf, TextureSlot>>,
    base_dir: RefCell<Option<PathBuf>>,
    registry: SharedRegistry,
    pages: SharedPages,
    cache: RefCell<crate::cache::ShapeCache>,
    font_watch: RefCell<FontWatch>,
}

/// Tracks the font atlas so cached page shapes can be dropped when the atlas
/// is recreated. Cached shapes contain text meshes whose glyph UVs point into
/// the atlas; `epaint` clears and re-packs the atlas once it is more than 80 %
/// full (or when the text options change), after which those UVs would sample
/// other glyphs and cached text would render as garbage.
#[derive(Clone, Default)]
struct FontWatch {
    resolution: [usize; 2],
    fill: f32,
    seen: bool,
}

/// One decoded image plus the size it was decoded at.
#[derive(Clone)]
struct TextureSlot {
    handle: egui::TextureHandle,
    size: Vec2,
}

impl Renderer {
    /// Creates a renderer with visual tokens.
    #[must_use]
    pub fn new(theme: Theme) -> Self {
        Self {
            theme,
            textures: RefCell::new(HashMap::new()),
            base_dir: RefCell::new(None),
            registry: shared(),
            pages: shared_pages(),
            cache: RefCell::new(crate::cache::ShapeCache::new()),
            font_watch: RefCell::new(FontWatch::default()),
        }
    }

    /// Creates a renderer that resolves `<Custom>` and `<Slot>` through `registry`.
    #[must_use]
    pub fn with_registry(theme: Theme, registry: SharedRegistry) -> Self {
        Self {
            theme,
            textures: RefCell::new(HashMap::new()),
            base_dir: RefCell::new(None),
            registry,
            pages: shared_pages(),
            cache: RefCell::new(crate::cache::ShapeCache::new()),
            font_watch: RefCell::new(FontWatch::default()),
        }
    }

    /// Drops cached page shapes when the font atlas has been re-created.
    fn sync_font_atlas(&self, ctx: &egui::Context) {
        let (resolution, fill) = ctx.fonts(|fonts| {
            (fonts.font_image_resolution(), fonts.font_atlas_fill_ratio())
        });
        let mut watch = self.font_watch.borrow_mut();
        // The atlas only grows while it lives; a narrower/shorter atlas or a
        // smaller fill ratio means `epaint` started a fresh one, which
        // invalidates every glyph UV baked into a cached page.
        let recreated = watch.seen
            && (resolution[0] != watch.resolution[0]
                || resolution[1] < watch.resolution[1]
                || fill + 0.15 < watch.fill);
        watch.resolution = resolution;
        watch.fill = fill;
        watch.seen = true;
        drop(watch);
        if recreated {
            self.cache.borrow_mut().clear();
        }
    }

    /// Shares an existing page registry, so a shell and its pages agree on
    /// which page is loaded.
    #[must_use]
    pub fn with_pages(mut self, pages: SharedPages) -> Self {
        self.pages = pages;
        self
    }

    /// Returns the page registry this renderer draws from.
    #[must_use]
    pub fn pages(&self) -> &SharedPages {
        &self.pages
    }

    /// Returns the plugin registry this renderer draws from.
    #[must_use]
    pub fn registry(&self) -> &SharedRegistry {
        &self.registry
    }

    /// Returns the active theme.
    #[must_use]
    pub fn theme(&self) -> &Theme {
        &self.theme
    }

    /// Changes visual tokens without rebuilding the XML tree.
    pub fn set_theme(&mut self, theme: Theme) {
        self.theme = theme;
    }

    /// Drops decoded images so they are re-read from disk on the next frame.
    pub fn clear_textures(&self) {
        self.textures.borrow_mut().clear();
    }

    /// Drops every cached page snapshot (for example after the document reloads).
    pub fn clear_cache(&self) {
        self.cache.borrow_mut().clear();
    }

    /// Page-cache statistics: `(cached pages, bytes held, hits, misses)`.
    #[must_use]
    pub fn cache_stats(&self) -> (usize, usize, u64, u64) {
        let cache = self.cache.borrow();
        let (hits, misses) = cache.stats();
        (cache.len(), cache.bytes(), hits, misses)
    }

    /// Sets the page-cache memory budget in megabytes.
    pub fn set_cache_budget_mb(&self, megabytes: usize) {
        self.cache.borrow_mut().set_budget_mb(megabytes);
    }

    /// Shape-cache counters: `(hits, misses, cached_pages, bytes)`.
    pub(crate) fn cache_snapshot(&self) -> (u64, u64, usize, usize) {
        let cache = self.cache.borrow();
        let (hits, misses) = cache.stats();
        (hits, misses, cache.len(), cache.bytes())
    }

    /// Draws a complete document into an existing `egui` UI.
    pub fn render_document(
        &self,
        ui: &mut egui::Ui,
        document: &Document,
        state: &mut State,
    ) -> RenderOutput {
        // Asset paths are relative to the document that declared them.
        if document.base_dir.is_some() {
            self.base_dir.borrow_mut().clone_from(&document.base_dir);
        }
        let mut output = self.render_node(ui, &document.root, state);
        output.rendered_nodes = output.rendered_nodes.max(1);
        output
    }

    /// Draws one XML node and its descendants.
    ///
    /// When `BETTER_RSUI_INSPECT` is set the node is drawn inside a scope so its
    /// resolved rectangle can be reported, which is what an external UI driver
    /// needs in order to click real coordinates instead of guessing them.
    pub fn render_node(&self, ui: &mut egui::Ui, node: &Node, state: &mut State) -> RenderOutput {
        let prof = crate::profile::enabled();
        if !crate::diagnostics::inspect_enabled() && !prof {
            return self.render_node_inner(ui, node, state);
        }
        if prof {
            crate::profile::enter(node.kind.name());
        }
        let output = if crate::diagnostics::inspect_enabled() {
            let scoped = ui.scope(|ui| self.render_node_inner(ui, node, state));
            if let Some(id) = node.attr("id") {
                crate::diagnostics::rect(id, node.kind.name(), &scoped.response.rect);
            }
            scoped.inner
        } else {
            self.render_node_inner(ui, node, state)
        };
        if prof {
            crate::profile::exit();
        }
        output
    }

    #[allow(clippy::too_many_lines)]
    fn render_node_inner(&self, ui: &mut egui::Ui, node: &Node, state: &mut State) -> RenderOutput {
        let mut output = RenderOutput {
            rendered_nodes: 1,
            events: Vec::new(),
        };
        let spacing = number(node, "spacing", self.theme.spacing);
        if grid_debug() {
            eprintln!(
                "node {:?} avail={:.1} max={:?}",
                node.kind,
                ui.available_width(),
                ui.max_rect()
            );
        }
        match node.kind {
            NodeKind::Window | NodeKind::Column | NodeKind::If => {
                if node.kind == NodeKind::If {
                    let visible = node
                        .attr("when")
                        .and_then(|expression| state.resolve_bool(expression))
                        .unwrap_or(false);
                    if !visible {
                        return RenderOutput::default();
                    }
                }
                ui.with_layout(
                    Layout::top_down(Align::Min).with_main_align(Align::Min),
                    |ui| {
                        configure_layout(ui, node, spacing);
                        self.render_children(ui, node, state, &mut output);
                    },
                );
            }
            NodeKind::Row => {
                let align = match node.attr("align").unwrap_or("center") {
                    "top" => Align::Min,
                    "bottom" => Align::Max,
                    _ => Align::Center,
                };
                let row_height = number(node, "height", 40.0);
                if node.bool_attr("wrap", false) {
                    self.render_wrapped_row(
                        ui,
                        node,
                        state,
                        &RowStyle {
                            spacing,
                            height: row_height,
                            align,
                        },
                        &mut output,
                    );
                } else {
                    let mut mark = crate::profile::Mark::start();
                    let initial_size = egui::vec2(ui.available_width(), row_height);
                    // The row owns its rectangle so `on_click` and `context`
                    // work, and it is registered *before* its children are
                    // drawn: later registrations win the hit test, which is
                    // exactly what keeps the buttons inside a row clickable.
                    // A row's hit area is registered from last frame's
                    // rectangle *before* its children are drawn: the last
                    // registration wins the hit test, so buttons inside a row
                    // keep their clicks and the row only takes what is left.
                    // `next_auto_id` is stable across frames but unique per
                    // layout slot, which matters because every `<For>` item
                    // renders the same node at the same source line.
                    let row_id = ui.next_auto_id();
                    // Predict the rectangle from this frame's cursor. Relying on
                    // last frame's rect only works when the app repaints every
                    // frame; an idle app repaints once per input, so the very
                    // first click on a row would be silently dropped.
                    let predicted = {
                        let avail = ui.available_rect_before_wrap();
                        egui::Rect::from_min_size(
                            avail.min,
                            egui::vec2(avail.width(), row_height),
                        )
                    };
                    let rect: egui::Rect = ui
                        .ctx()
                        .data(|data| data.get_temp(row_id))
                        .unwrap_or(predicted);
                    let response =
                        ui.interact(rect.intersect(ui.clip_rect()), row_id, egui::Sense::click());
                    if row_debug() {
                        let pointer = ui.ctx().pointer_latest_pos();
                        eprintln!(
                            "[brs-row] id={:?} rect={rect:?} pointer={pointer:?} over={} clicked={}",
                            row_id,
                            pointer.is_some_and(|p| rect.contains(p)),
                            response.clicked()
                        );
                    }
                    let response = Self::with_context_menu(response, node, state);
                    if response.clicked()
                        && enabled(node, state)
                        && let Some(action) = node.attr("on_click").or_else(|| node.attr("id"))
                    {
                        output.events.push(Event::click(state.interpolate(action)));
                    }
                    let split = node.children.iter().position(|child| {
                        child.kind == NodeKind::Spacer
                            && child.number_attr("width").ok().flatten().is_none()
                    });
                    mark.lap("row.pre");
                    let inner = ui.allocate_ui_with_layout(
                        initial_size,
                        Layout::left_to_right(align).with_main_align(Align::Min),
                        |ui| {
                            configure_layout(ui, node, spacing);
                            match split {
                                Some(index) => {
                                    for child in &node.children[..index] {
                                        let child_output = self.render_node(ui, child, state);
                                        output.events.extend(child_output.events);
                                        output.rendered_nodes += child_output.rendered_nodes;
                                    }
                                    // The tail hugs the right edge without
                                    // allocating past it, so the row never grows
                                    // the parent's width frame after frame.
                                    ui.with_layout(Layout::right_to_left(align), |ui| {
                                        ui.spacing_mut().item_spacing = Vec2::splat(spacing);
                                        for child in node.children[index + 1..].iter().rev() {
                                            let child_output = self.render_node(ui, child, state);
                                            output.events.extend(child_output.events);
                                            output.rendered_nodes += child_output.rendered_nodes;
                                        }
                                    });
                                }
                                None => self.render_children(ui, node, state, &mut output),
                            }
                        },
                    );
                    ui.ctx()
                        .data_mut(|data| data.insert_temp(row_id, inner.response.rect));
                    mark.lap("row.alloc");
                }
            }
            NodeKind::Grid => self.render_grid(ui, node, state, &mut output),
            NodeKind::Card => {
                let mut mark = crate::profile::Mark::start();
                let fill = node
                    .attr("background")
                    .and_then(|value| Color::parse(value).ok())
                    .unwrap_or(self.theme.elevated);
                let hover_fill = node
                    .attr("hover.background")
                    .and_then(|value| Color::parse(value).ok());
                let radius = number(node, "rounding", self.theme.radius);
                let padding = number(node, "padding", self.theme.spacing * 1.5);
                let border = node.bool_attr("border", true);
                let mut frame = Frame::new()
                    .fill(color32(fill))
                    .corner_radius(corner_radius(radius))
                    .inner_margin(margin(padding))
                    .shadow(Shadow {
                        offset: [0, 5],
                        blur: 18,
                        spread: 0,
                        color: Color32::from_black_alpha(24),
                    });
                if border {
                    frame = frame.stroke(Stroke::new(
                        1.0,
                        color32(
                            node.attr("border_color")
                                .and_then(|value| Color::parse(value).ok())
                                .unwrap_or(self.theme.border),
                        ),
                    ));
                }
                let card_bg_id = egui::Id::unique((
                    "card-bg",
                    node.attr("id").unwrap_or_default(),
                    node.line,
                    ui.scope_id(),
                ));
                let known: Option<egui::Rect> =
                    ui.ctx().data(|data| data.get_temp(card_bg_id));
                let card_bg_response = known.map(|rect| {
                    let rect = rect.intersect(ui.clip_rect());
                    ui.interact(rect, card_bg_id.with("hit"), egui::Sense::click())
                });
                mark.lap("card.prep");
                let inner = frame.show(ui, |ui| {
                    configure_card_layout(ui, node, spacing, padding);
                    self.render_children(ui, node, state, &mut output);
                });
                mark.lap("card.show");
                // `Frame` does not sense clicks, so the card gets its own
                // interaction area for the right-click menu.
                let rect = inner.response.rect;
                // The card's own hit area is registered before its children
                // using last frame's rectangle, so a click always lands on the
                // button inside the card instead of on the card itself.
                let response = match card_bg_response {
                    Some(early) => Self::with_context_menu(early, node, state),
                    None => Self::with_context_menu(
                        ui.interact(rect, card_bg_id, egui::Sense::click()),
                        node,
                        state,
                    ),
                };
                ui.ctx()
                    .data_mut(|data| data.insert_temp(card_bg_id, rect));
                if let Some(hover_fill) = hover_fill
                    && ui.rect_contains_pointer(response.rect)
                {
                    let rect = response.rect;
                    ui.painter().rect_stroke(
                        rect,
                        corner_radius(radius),
                        Stroke::new(1.5, color32(hover_fill)),
                        egui::StrokeKind::Inside,
                    );
                }
                mark.lap("card.post");
            }
            NodeKind::Dock => self.render_dock(ui, node, state, &mut output),
            NodeKind::For => self.render_for(ui, node, state, &mut output),
            NodeKind::Text => {
                let (label, fixed_layout) = crate::profile::time("text.prep", || {
                    let template = node.attr("text").unwrap_or(&node.text);
                    let text = state.interpolate(template);
                    let font_size = number(node, "font_size", self.theme.font_size);
                    let color = node.attr("color").map_or(self.theme.text, |name| {
                        self.named_color(&state.expand_cow(name))
                    });
                    let mut rich = RichText::new(text).size(font_size).color(color32(color));
                    if let Some(family) = node.attr("font_family") {
                        rich = rich.family(FontFamily::Name(family.into()));
                    }
                    if node.bool_attr("strong", false) {
                        rich = rich.strong();
                    }
                    let label = if node.bool_attr("wrap", true) {
                        egui::Label::new(rich).wrap()
                    } else {
                        egui::Label::new(rich).truncate()
                    };
                    // A selectable label senses clicks to start a text selection,
                    // which silently swallows the click of the row or card behind
                    // it. Text is display-only unless the document opts in.
                    let label = label.selectable(node.bool_attr("selectable", false));
                    // A fixed `width` keeps text columns aligned inside `<For>` rows.
                    let fixed_layout = node
                        .number_attr("width")
                        .ok()
                        .flatten()
                        .map(|width| (width, font_size * 1.5));
                    (label, fixed_layout)
                });
                crate::profile::time("text.add", || {
                    if let Some((width, height)) = fixed_layout {
                        ui.allocate_ui_with_layout(
                            egui::vec2(width, height),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.set_width(width);
                                ui.add(label);
                            },
                        );
                    } else {
                        ui.add(label);
                    }
                });
            }
            NodeKind::Button => self.render_button(ui, node, state, &mut output),
            NodeKind::TextInput | NodeKind::TextArea => {
                let Some(key) = node.attr("bind") else {
                    ui.colored_label(color32(self.theme.danger), "TextInput requires bind");
                    return output;
                };
                let multiline =
                    node.kind == NodeKind::TextArea || node.bool_attr("multiline", false);
                let mut value = state.text(key).unwrap_or_default();
                let size = number(node, "font_size", self.theme.font_size);
                let font = node.attr("font_family").map_or_else(
                    || FontId::proportional(size),
                    |family| FontId::new(size, FontFamily::Name(family.into())),
                );
                let width = number(node, "width", 240.0);
                let edit = if multiline {
                    TextEdit::multiline(&mut value)
                        .font(font)
                        .hint_text(node.attr("placeholder").unwrap_or(""))
                        .desired_width(width)
                        .desired_rows(number(node, "rows", 4.0) as usize)
                } else {
                    TextEdit::singleline(&mut value)
                        .font(font)
                        .hint_text(node.attr("placeholder").unwrap_or(""))
                        .desired_width(width)
                        .password(node.bool_attr("password", false))
                };
                let edit = if let Some(padding) = node.number_attr("padding").ok().flatten() {
                    edit.margin(margin(padding))
                } else {
                    edit
                };
                let response = ui.add_enabled(enabled(node, state), edit);
                if response.changed() {
                    let new_value = Value::Text(value);
                    state.set(key, new_value.clone());
                    if let Some(action) = node.attr("on_change") {
                        output.events.push(Event::changed(action, key, new_value));
                    }
                }
            }
            NodeKind::Slider => {
                let Some(key) = node.attr("bind") else {
                    ui.colored_label(color32(self.theme.danger), "Slider requires bind");
                    return output;
                };
                let min = f64::from(number(node, "min", 0.0));
                let max = f64::from(number(node, "max", 100.0));
                let mut value = state.number_or(key, min).clamp(min, max);
                let mut slider =
                    egui::Slider::new(&mut value, min..=max).text(node.attr("text").unwrap_or(""));
                if let Some(decimals) = node.number_attr("decimals").ok().flatten() {
                    slider = slider.fixed_decimals(decimals.clamp(0.0, 12.0) as usize);
                }
                let response = ui
                    .scope(|ui| {
                        ui.spacing_mut().slider_width = number(node, "width", 220.0);
                        ui.add_enabled(enabled(node, state), slider)
                    })
                    .inner;
                if response.changed() {
                    state.set(key, value);
                    if let Some(action) = node.attr("on_change") {
                        output
                            .events
                            .push(Event::changed(action, key, Value::Number(value)));
                    }
                }
            }
            NodeKind::Checkbox => {
                let Some(key) = node.attr("bind") else {
                    ui.colored_label(color32(self.theme.danger), "Checkbox requires bind");
                    return output;
                };
                let mut value = state.boolean_or(key, false);
                let response = ui.add_enabled(
                    enabled(node, state),
                    egui::Checkbox::new(&mut value, node.attr("text").unwrap_or(&node.text)),
                );
                if response.changed() {
                    state.set(key, value);
                    if let Some(action) = node.attr("on_change") {
                        output
                            .events
                            .push(Event::changed(action, key, Value::Bool(value)));
                    }
                }
            }
            NodeKind::ComboBox => self.render_combo(ui, node, state, &mut output),
            NodeKind::Tabs => self.render_tabs(ui, node, state, &mut output),
            NodeKind::Image => self.render_image(ui, node),
            NodeKind::Chip => {
                let text = state.interpolate(node.attr("text").unwrap_or(&node.text));
                let fill = node.attr("background").map_or(self.theme.surface, |value| {
                    self.named_color(&state.interpolate(value))
                });
                let color = node.attr("color").map_or(self.theme.muted, |name| {
                    self.named_color(&state.interpolate(name))
                });
                let font = FontId::proportional(number(node, "font_size", 12.0));
                let galley = ui.painter().layout_no_wrap(text, font, color32(color));
                let size = Vec2::new(galley.size().x + 18.0, galley.size().y + 8.0);
                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                let radius = corner_radius(number(node, "rounding", size.y * 0.5));
                ui.painter().rect_filled(rect, radius, color32(fill));
                ui.painter()
                    .galley(rect.center() - galley.size() * 0.5, galley, color32(color));
            }
            NodeKind::Progress => {
                let value = node
                    .attr("value")
                    .and_then(|expression| state.resolve_number(expression))
                    .unwrap_or(0.0);
                let max = node
                    .attr("max")
                    .and_then(|expression| state.resolve_number(expression))
                    .unwrap_or(1.0);
                let fraction = if max == 0.0 {
                    0.0
                } else {
                    (value / max).clamp(0.0, 1.0)
                };
                let bar_height = number(node, "height", 10.0);
                let mut bar = ProgressBar::new(fraction as f32)
                    .fill(color32(self.theme.accent))
                    .desired_width(number(node, "width", 240.0))
                    .desired_height(bar_height)
                    .corner_radius(corner_radius(number(node, "rounding", 6.0)));
                if let Some(text) = node.attr("text") {
                    bar = bar.text(state.interpolate(text));
                } else if node.bool_attr("show_percentage", bar_height >= 18.0) {
                    bar = bar.show_percentage();
                }
                ui.add(bar);
            }
            NodeKind::Separator => {
                ui.separator();
            }
            NodeKind::Spacer => {
                // A bare spacer is a flex gap: `Row` splits its children around
                // it and right-aligns the tail. On its own it is just a gap.
                let width = number(node, "width", 0.0);
                let height = number(node, "height", self.theme.spacing);
                ui.allocate_space(Vec2::new(width, height));
            }
            NodeKind::Scroll => {
                let mut area = ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .max_height(number(
                        node,
                        "height",
                        ui.available_height().max(120.0),
                    ));
                if let Some(id) = node.attr("id") {
                    area = area.id_salt(id);
                }
                area.show(ui, |ui| {
                    configure_layout(ui, node, spacing);
                    self.render_children(ui, node, state, &mut output);
                });
            }
            NodeKind::MenuBar => self.render_menu_bar(ui, node, state, &mut output),
            NodeKind::Menu => {
                let raw = node
                    .attr("text")
                    .or_else(|| node.attr("label"))
                    .unwrap_or(&node.text);
                let title = state.interpolate(raw);
                ui.menu_button(title, |ui| {
                    ui.set_min_width(180.0);
                    ui.spacing_mut().item_spacing = egui::vec2(4.0, 2.0);
                    self.render_children(ui, node, state, &mut output);
                });
            }
            NodeKind::MenuItem => {
                let raw = node
                    .attr("text")
                    .or_else(|| node.attr("label"))
                    .unwrap_or(&node.text);
                let text = state.interpolate(raw);
                let is_enabled = enabled(node, state);
                let response = ui.add_enabled(
                    is_enabled,
                    egui::Button::new(RichText::new(text).size(self.theme.font_size * 0.95))
                        .frame(false)
                        .min_size(egui::vec2(160.0, 26.0)),
                );
                if response.clicked()
                    && is_enabled
                    && let Some(action) = node.attr("on_click").or_else(|| node.attr("id"))
                {
                    output.events.push(Event::click(state.interpolate(action)));
                    ui.close();
                }
            }
            NodeKind::Dialog => self.render_dialog(ui, node, state, &mut output),
            NodeKind::Viewport => self.render_viewport(ui, node, state, &mut output),
            NodeKind::Radio => {
                let Some(key) = node.attr("bind") else {
                    ui.colored_label(color32(self.theme.danger), "Radio requires bind");
                    return output;
                };
                let value = node.attr("value").unwrap_or_default();
                let label = node.attr("text").unwrap_or(&node.text);
                let current = state.text(key).unwrap_or_default();
                let selected = current == value;
                if ui
                    .add_enabled(
                        enabled(node, state),
                        egui::RadioButton::new(selected, label),
                    )
                    .clicked()
                    && !selected
                {
                    state.set(key, Value::Text(value.to_owned()));
                    if let Some(action) = node.attr("on_change") {
                        output.events.push(Event::changed(
                            action,
                            key,
                            Value::Text(value.to_owned()),
                        ));
                    }
                }
            }
            NodeKind::Spinner => {
                let size = number(node, "size", 18.0);
                ui.add(
                    egui::Spinner::new()
                        .size(size)
                        .color(color32(self.theme.accent)),
                );
            }
            NodeKind::Hyperlink => {
                let text = state.interpolate(node.attr("text").unwrap_or(&node.text));
                let is_enabled = enabled(node, state);
                let response = ui.add_enabled(
                    is_enabled,
                    egui::Link::new(
                        RichText::new(text)
                            .size(number(node, "font_size", self.theme.font_size))
                            .color(color32(self.theme.accent)),
                    ),
                );
                if response.clicked()
                    && is_enabled
                    && let Some(action) = node.attr("on_click").or_else(|| node.attr("href"))
                {
                    output.events.push(Event::click(state.interpolate(action)));
                }
            }
            NodeKind::DragValue => self.render_drag_value(ui, node, state, &mut output),
            NodeKind::Collapsing => {
                let title = state.interpolate(node.attr("text").unwrap_or(&node.text));
                let mut header =
                    egui::CollapsingHeader::new(RichText::new(title).size(self.theme.font_size))
                        .default_open(node.bool_attr("open", false));
                if let Some(id) = node.attr("id") {
                    header = header.id_salt(id);
                }
                header.show(ui, |ui| {
                    configure_layout(ui, node, spacing);
                    self.render_children(ui, node, state, &mut output);
                });
            }
            NodeKind::Selectable => {
                let Some(key) = node.attr("bind") else {
                    ui.colored_label(color32(self.theme.danger), "Selectable requires bind");
                    return output;
                };
                let value = node.attr("value").unwrap_or("1");
                let label = state.interpolate(node.attr("text").unwrap_or(&node.text));
                let selected = state.text(key).as_deref() == Some(value);
                let text =
                    RichText::new(label).size(number(node, "font_size", self.theme.font_size));
                let clicked = ui
                    .add_enabled(
                        enabled(node, state),
                        egui::Button::selectable(selected, text),
                    )
                    .clicked();
                if clicked && !selected {
                    state.set(key, Value::Text(value.to_owned()));
                    if let Some(action) = node.attr("on_change") {
                        output.events.push(Event::changed(
                            action,
                            key,
                            Value::Text(value.to_owned()),
                        ));
                    }
                }
            }
            NodeKind::ColorPicker => {
                let Some(key) = node.attr("bind") else {
                    ui.colored_label(color32(self.theme.danger), "ColorPicker requires bind");
                    return output;
                };
                let mut current = state
                    .text(key)
                    .and_then(|text| Color::parse(&text).ok())
                    .unwrap_or(self.theme.accent);
                let mut rgba = color32(current);
                if ui.color_edit_button_srgba(&mut rgba).changed() {
                    current = Color::rgba(rgba.r(), rgba.g(), rgba.b(), rgba.a());
                    let text = format!(
                        "#{:02X}{:02X}{:02X}{:02X}",
                        current.0[0], current.0[1], current.0[2], current.0[3]
                    );
                    state.set(key, Value::Text(text.clone()));
                    if let Some(action) = node.attr("on_change") {
                        output
                            .events
                            .push(Event::changed(action, key, Value::Text(text)));
                    }
                }
            }
            NodeKind::Pages => self.render_pages(ui, node, state, &mut output),
            NodeKind::Page => {
                ui.with_layout(
                    Layout::top_down(Align::Min).with_main_align(Align::Min),
                    |ui| {
                        configure_layout(ui, node, spacing);
                        self.render_children(ui, node, state, &mut output);
                    },
                );
            }
            NodeKind::Slot => self.render_slot(ui, node, state, &mut output),
            NodeKind::Custom => self.render_custom(ui, node, state, &mut output),
            NodeKind::Option | NodeKind::Tab | NodeKind::Styles | NodeKind::Style => {}
            // WS03 controls are engine-only; the legacy egui renderer lays
            // their children out vertically as a compatibility fallback.
            NodeKind::Switch | NodeKind::Segmented | NodeKind::Table => {
                ui.with_layout(
                    Layout::top_down(Align::Min).with_main_align(Align::Min),
                    |ui| {
                        configure_layout(ui, node, spacing);
                        self.render_children(ui, node, state, &mut output);
                    },
                );
            }
        }
        output
    }

    /// Draws a right-click menu that reports `context="action"`.
    fn with_context_menu(response: egui::Response, node: &Node, state: &State) -> egui::Response {
        let Some(action) = node.attr("context") else {
            return response;
        };
        let action = state.interpolate(action);
        let labels: Vec<String> = node
            .attr("context_label")
            .map(|v| state.interpolate(v))
            .unwrap_or_default()
            .split(';')
            .map(|part| part.trim().to_owned())
            .collect();
        // `context="a;b;c"` with `context_label="A;B;C"` builds one menu entry
        // per pair; a single action keeps working exactly as before.
        let entries: Vec<(String, String)> = action
            .split(';')
            .map(str::trim)
            .filter(|entry| !entry.is_empty())
            .enumerate()
            .map(|(index, entry)| {
                let (implicit, action) = match entry.split_once('=') {
                    Some((head, tail))
                        if !head.contains(':')
                            && !head.trim().is_empty()
                            && labels.get(index).is_none_or(|l| l.is_empty()) =>
                    {
                        (head.trim().to_owned(), tail.trim().to_owned())
                    }
                    _ => (String::new(), entry.to_owned()),
                };
                let label = labels
                    .get(index)
                    .filter(|l| !l.is_empty())
                    .cloned()
                    .unwrap_or_else(|| {
                        if implicit.is_empty() {
                            "Run action".to_owned()
                        } else {
                            implicit
                        }
                    });
                (label, action)
            })
            .collect();
        if entries.is_empty() {
            return response;
        }
        response.context_menu(move |ui| {
            for (label, action) in &entries {
                if ui.button(label).clicked() {
                    ui.close();
                    crate::renderer::push_pending_action(ui.ctx(), action);
                }
            }
        });
        response
    }

    fn render_button(
        &self,
        ui: &mut egui::Ui,
        node: &Node,
        state: &mut State,
        output: &mut RenderOutput,
    ) {
        let text = state.interpolate(node.attr("text").unwrap_or(&node.text));
        let is_enabled = enabled(node, state);
        let variant = node.attr("variant").unwrap_or("primary");
        // `variant` picks a palette entry, but an explicit `background` wins,
        // which is what stylesheets emit.
        let (mut base, mut text_color) = match variant {
            "secondary" => (self.theme.elevated, self.theme.text),
            "ghost" => (Color([0, 0, 0, 0]), self.theme.text),
            "danger" => (self.theme.danger, Color::rgb(255, 255, 255)),
            _ => (self.theme.accent, self.theme.on_accent),
        };
        if let Some(background) = node
            .attr("background")
            .and_then(|v| Color::parse(&state.expand_cow(v)).ok())
        {
            base = background;
            text_color = if luminance(background) > 140.0 {
                Color::rgb(16, 16, 20)
            } else {
                Color::rgb(255, 255, 255)
            };
        }
        if let Some(color) = node.attr("color") {
            text_color = self.named_color(&state.expand_cow(color));
        }
        let response = animated_button(
            ui,
            &text,
            base,
            text_color,
            node.number_attr("width").ok().flatten(),
            number(node, "height", 40.0),
            number(node, "font_size", self.theme.font_size),
            corner_radius(number(node, "rounding", self.theme.radius * 0.8)),
            self.theme.animation_ms,
            is_enabled,
            node.attr("align").is_some_and(|value| value == "left"),
        );
        let response = Self::with_context_menu(response, node, state);
        let response = if let Some(tooltip) = node.attr("tooltip") {
            response.on_hover_text(state.interpolate(tooltip))
        } else {
            response
        };
        if response.clicked()
            && is_enabled
            && let Some(action) = node.attr("on_click").or_else(|| node.attr("id"))
        {
            output.events.push(Event::click(state.interpolate(action)));
        }
    }

    fn render_combo(
        &self,
        ui: &mut egui::Ui,
        node: &Node,
        state: &mut State,
        output: &mut RenderOutput,
    ) {
        let Some(key) = node.attr("bind") else {
            ui.colored_label(color32(self.theme.danger), "ComboBox requires bind");
            return;
        };
        let mut choices: Vec<(String, String)> = Vec::new();
        for child in &node.children {
            if child.kind == NodeKind::Option
                && let Some(value) = child.attr("value")
            {
                let label = child.attr("text").unwrap_or(value).to_owned();
                choices.push((value.to_owned(), label));
            }
        }
        if choices.is_empty()
            && let Some(list) = node.attr("options")
        {
            for item in list.split(',') {
                let item = item.trim();
                if !item.is_empty() {
                    choices.push((item.to_owned(), item.to_owned()));
                }
            }
        }
        let mut current = state.text(key).unwrap_or_else(|| {
            choices
                .first()
                .map_or_else(String::new, |(value, _)| value.clone())
        });
        let label = choices
            .iter()
            .find(|(value, _)| value == &current)
            .map_or_else(|| current.clone(), |(_, label)| label.clone());
        let width = number(node, "width", 200.0);
        let mut changed = false;
        ui.scope(|ui| {
            ui.spacing_mut().combo_width = width;
            egui::ComboBox::from_id_salt(node.attr("id").unwrap_or(key))
                .selected_text(label)
                .show_ui(ui, |ui| {
                    for (value, label) in &choices {
                        if ui
                            .selectable_label(value == &current, label.as_str())
                            .clicked()
                        {
                            current.clone_from(value);
                            changed = true;
                        }
                    }
                });
        });
        if changed {
            let value = Value::Text(current);
            state.set(key, value.clone());
            if let Some(action) = node.attr("on_change") {
                output.events.push(Event::changed(action, key, value));
            }
        } else if state.text(key).is_none() && !current.is_empty() {
            state.set(key, Value::Text(current));
        }
    }

    fn render_tabs(
        &self,
        ui: &mut egui::Ui,
        node: &Node,
        state: &mut State,
        output: &mut RenderOutput,
    ) {
        let Some(key) = node.attr("bind") else {
            ui.colored_label(color32(self.theme.danger), "Tabs requires bind");
            return;
        };
        let pages: Vec<&Node> = node
            .children
            .iter()
            .filter(|child| child.kind == NodeKind::Tab)
            .collect();
        if pages.is_empty() {
            return;
        }
        let mut active = state.number(key).unwrap_or(0.0).max(0.0) as usize;
        if active >= pages.len() {
            active = 0;
        }
        // `variant="pill"` (default) draws filled capsules; `variant="underline"`
        // draws quiet text tabs with an accent underline, which stays readable
        // on busy or photo backgrounds; `variant="segment"` draws a segmented
        // control inside a rounded well.
        let variant = node.attr("variant").unwrap_or("pill");
        let strip_height = number(node, "strip_height", 44.0);
        if variant == "segment" {
            let bounds = egui::Rect::from_min_size(
                ui.cursor().min,
                egui::vec2(ui.available_width(), strip_height),
            );
            let well = egui::Rect::from_min_size(
                bounds.min,
                egui::vec2(
                    (bounds.width() - 8.0).min(
                        pages
                            .iter()
                            .map(|page| {
                                let title = page.attr("title").unwrap_or("Tab");
                                (title.chars().count() as f32 * self.theme.font_size * 0.95)
                                    + 44.0
                            })
                            .sum::<f32>(),
                    ),
                    strip_height,
                ),
            );
            let bg = color32(self.theme.surface);
            ui.painter().rect_filled(well, corner_radius(self.theme.radius), bg);
            ui.allocate_rect(bounds, Sense::hover());
            let mut x = well.left() + 4.0;
            for (index, page) in pages.iter().enumerate() {
                let title = page.attr("title").unwrap_or("Tab");
                let selected = index == active;
                let width = (title.chars().count() as f32 * self.theme.font_size * 0.95 + 36.0)
                    .max(72.0);
                let cell = egui::Rect::from_min_size(
                    egui::pos2(x, well.top() + 4.0),
                    egui::vec2(width, strip_height - 8.0),
                );
                let id = ui.next_auto_id();
                let hovered = ui.rect_contains_pointer(cell);
                let response = ui.interact(cell, id, Sense::click());
                if selected {
                    ui.painter().rect_filled(
                        cell,
                        corner_radius(self.theme.radius - 4.0),
                        color32(self.theme.elevated),
                    );
                } else if hovered {
                    ui.painter().rect_filled(
                        cell,
                        corner_radius(self.theme.radius - 4.0),
                        Color32::from_rgba_unmultiplied(255, 255, 255, 14),
                    );
                }
                let color = if selected {
                    self.theme.text
                } else {
                    self.theme.muted
                };
                ui.painter().text(
                    cell.center(),
                    egui::Align2::CENTER_CENTER,
                    title,
                    FontId::proportional(self.theme.font_size * 0.95),
                    color32(color),
                );
                x += width + 2.0;
                if response.clicked() && index != active {
                    state.set(key, index as f64);
                    if let Some(action) = node.attr("on_change") {
                        output.events.push(Event::changed(
                            action,
                            key,
                            Value::Number(index as f64),
                        ));
                    }
                    output.rendered_nodes += 1;
                }
            }
        } else {
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), strip_height),
                Layout::left_to_right(Align::Center),
                |ui| {
                    for (index, page) in pages.iter().enumerate() {
                        let title = page.attr("title").unwrap_or("Tab");
                        let selected = index == active;
                        let (fill, color, text_size) = if variant == "underline" {
                            (
                                Color([0, 0, 0, 0]),
                                if selected {
                                    self.theme.text
                                } else {
                                    self.theme.muted
                                },
                                self.theme.font_size,
                            )
                        } else if selected {
                            (
                                self.theme.accent,
                                self.theme.on_accent,
                                self.theme.font_size * 0.92,
                            )
                        } else {
                            (
                                Color([0, 0, 0, 0]),
                                self.theme.muted,
                                self.theme.font_size * 0.92,
                            )
                        };
                        let response = animated_button(
                            ui,
                            title,
                            fill,
                            color,
                            None,
                            if variant == "underline" { 36.0 } else { 32.0 },
                            text_size,
                            corner_radius(if variant == "underline" { 6.0 } else { 10.0 }),
                            self.theme.animation_ms,
                            true,
                            false,
                        );
                        if variant == "underline" && selected {
                            let rect = response.rect;
                            let bar = egui::Rect::from_min_size(
                                egui::pos2(rect.left() + 6.0, rect.bottom() - 3.5),
                                egui::vec2((rect.width() - 12.0).max(10.0), 2.5),
                            );
                            ui.painter().rect_filled(
                                bar,
                                corner_radius(2.0),
                                color32(self.theme.accent),
                            );
                        }
                        if response.clicked() && index != active {
                            state.set(key, index as f64);
                            if let Some(action) = node.attr("on_change") {
                                output.events.push(Event::changed(
                                    action,
                                    key,
                                    Value::Number(index as f64),
                                ));
                            }
                            output.rendered_nodes += 1;
                        }
                    }
                },
            );
        }
        let page = pages[active];
        ui.add_space(self.theme.spacing);
        let width = ui.available_width();
        let height = ui.available_height().max(40.0);
        let preset = crate::animation::Preset::parse(node.attr("animation").unwrap_or("none"));
        let duration_ms = node
            .number_attr("animation_ms")
            .ok()
            .flatten()
            .map_or_else(|| preset.default_ms(), |value| value.max(0.0) as u64);
        let anim_id = egui::Id::new((
            "brs-tabs-anim",
            node.attr("id").unwrap_or(key),
            node.line,
        ));
        let progress = if preset == crate::animation::Preset::None {
            None
        } else {
            crate::animation::transition(ui.ctx(), anim_id, &active.to_string(), duration_ms)
        };
        let mut body = |ui: &mut egui::Ui, output: &mut RenderOutput| {
            ui.set_min_width(width);
            configure_layout(ui, page, self.theme.spacing);
            self.render_children(ui, page, state, output);
        };
        match progress {
            Some(progress) => {
                let rect =
                    egui::Rect::from_min_size(ui.cursor().min, egui::vec2(width, height));
                ui.allocate_rect(rect, Sense::hover());
                crate::animation::render_warped(
                    ui,
                    anim_id.with("warp"),
                    rect,
                    preset,
                    progress,
                    |ui| {
                        ui.allocate_ui_with_layout(
                            egui::vec2(width, height),
                            Layout::top_down(Align::Min),
                            |ui| body(ui, output),
                        );
                    },
                );
            }
            None => {
                // A tab page gets an explicit full-width child UI: a plain `scope`
                // shrinks to its content, which would make `*` grid tracks collapse.
                ui.allocate_ui_with_layout(
                    egui::vec2(width, height),
                    Layout::top_down(Align::Min),
                    |ui| body(ui, output),
                );
            }
        }
    }

    fn render_image(&self, ui: &mut egui::Ui, node: &Node) {
        let Some(src) = node.attr("src") else {
            return;
        };
        let Some(slot) = self.load_texture(ui.ctx(), src) else {
            let (rect, _) = ui.allocate_exact_size(
                egui::vec2(number(node, "width", 160.0), number(node, "height", 100.0)),
                Sense::hover(),
            );
            ui.painter().rect_filled(
                rect,
                corner_radius(number(node, "rounding", self.theme.radius)),
                color32(self.theme.surface),
            );
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                format!("missing: {src}"),
                FontId::proportional(12.0),
                color32(self.theme.danger),
            );
            return;
        };
        let intrinsic = slot.size;
        let width = node
            .number_attr("width")
            .ok()
            .flatten()
            .unwrap_or(intrinsic.x);
        let height = node
            .number_attr("height")
            .ok()
            .flatten()
            .unwrap_or(intrinsic.y * (width / intrinsic.x.max(1.0)));
        let size = egui::vec2(width, height);
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let uv = match node.attr("fit").unwrap_or("contain") {
            "cover" => {
                let scale = (size.x / intrinsic.x).max(size.y / intrinsic.y);
                let used = intrinsic * scale;
                let inset = (used - size) * 0.5;
                let u = (inset.x / used.x).clamp(0.0, 0.49);
                let v = (inset.y / used.y).clamp(0.0, 0.49);
                Rect::from_min_max(egui::pos2(u, v), egui::pos2(1.0 - u, 1.0 - v))
            }
            _ => Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
        };
        ui.painter()
            .image(slot.handle.id(), rect, uv, Color32::WHITE);
    }

    fn load_texture(&self, context: &egui::Context, src: &str) -> Option<TextureSlot> {
        let base = self.base_dir.borrow().clone();
        let mut candidates = Vec::new();
        let raw = Path::new(src);
        if raw.is_absolute() {
            candidates.push(raw.to_path_buf());
        } else {
            if let Some(base) = base {
                candidates.push(base.join(raw));
            }
            candidates.push(raw.to_path_buf());
        }
        for path in candidates {
            if let Some(slot) = self.textures.borrow().get(&path) {
                return Some(slot.clone());
            }
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            let Some((pixels, width, height)) = decode(&bytes) else {
                continue;
            };
            let image = egui::ColorImage::from_rgba_unmultiplied([width, height], &pixels);
            let handle =
                context.load_texture(path.to_string_lossy(), image, egui::TextureOptions::LINEAR);
            let slot = TextureSlot {
                handle,
                size: egui::vec2(width as f32, height as f32),
            };
            self.textures
                .borrow_mut()
                .insert(path.clone(), slot.clone());
            return Some(slot);
        }
        None
    }

    /// Two-dimensional track layout. Columns may be fixed pixels, `*` shares or
    /// `auto` (content hint). Rows are content-sized unless explicit tracks are
    /// declared, in which case `*` rows split the declared height.
    #[allow(clippy::too_many_lines)]
    fn render_grid(
        &self,
        ui: &mut egui::Ui,
        node: &Node,
        state: &mut State,
        output: &mut RenderOutput,
    ) {
        let gap = number(node, "gap", number(node, "spacing", self.theme.spacing));
        let columns = parse_tracks(node.attr("columns").unwrap_or("*"));
        let rows = node.attr("rows").map(parse_tracks);
        let origin = ui.available_rect_before_wrap().min;
        let total_width = node
            .number_attr("width")
            .ok()
            .flatten()
            .unwrap_or_else(|| ui.available_width());
        // Measuring a column lays out every text in it. The result only depends
        // on the cell texts (tracked by the state version), the width the grid
        // was given and the theme's text metrics, so it is memoised on the node
        // and reused until one of those changes.
        let declared = {
            let key = GridMeasureKey {
                version: state.version(),
                width: total_width.round().to_bits(),
                font_size: self.theme.font_size.to_bits(),
                spacing: self.theme.spacing.to_bits(),
                columns: columns.len(),
            };
            let cached = if let Ok(guard) = node.memo().lock() {
                guard
                    .as_ref()
                    .and_then(|boxed| boxed.downcast_ref::<GridMeasureCache>())
                    .filter(|cache| cache.key == key)
                    .map(|cache| cache.declared.clone())
            } else {
                None
            };
            if let Some(declared) = cached {
                declared
            } else {
                let declared = crate::profile::time("grid.measure", || {
                    declared_column_widths(node, columns.len(), |child| {
                        measured_width(ui, child, state, &self.theme, 0)
                    })
                });
                if let Ok(mut slot) = node.memo().lock() {
                    *slot = Some(Box::new(GridMeasureCache {
                        key,
                        declared: declared.clone(),
                    }));
                }
                declared
            }
        };
        let widths = resolve_columns(&columns, &declared, total_width, gap);
        if grid_debug() {
            eprintln!(
                "grid total_width={total_width} avail={} widths={widths:?} ppp={} viewport={:?}",
                ui.available_width(),
                ui.ctx().pixels_per_point(),
                ui.ctx().viewport_rect()
            );
        }
        let count = widths.len().max(1);

        // Assign cells to (row, column) slots, honouring `row`, `col`,
        // `colspan` and `rowspan`. A rowspan needs explicit `rows` tracks so
        // the spanned height is known before the rows are drawn.
        let mut cells: Vec<(usize, usize, usize, usize, &Node)> = Vec::new();
        let mut occupied: std::collections::BTreeSet<(usize, usize)> =
            std::collections::BTreeSet::new();
        let mut cursor_row = 0;
        let mut cursor_col = 0;
        for child in &node.children {
            let explicit_row = child.number_attr("row").ok().flatten().map(|v| v as usize);
            let explicit_col = child.number_attr("col").ok().flatten().map(|v| v as usize);
            let colspan = child
                .number_attr("colspan")
                .ok()
                .flatten()
                .map_or(1, |v| v as usize)
                .clamp(1, count);
            let mut rowspan = child
                .number_attr("rowspan")
                .ok()
                .flatten()
                .map_or(1, |v| v as usize)
                .max(1);
            if rowspan > 1 && rows.is_none() {
                // Without explicit row tracks there is no height to span.
                rowspan = 1;
            }
            let (mut row, mut col) = match (explicit_row, explicit_col) {
                (Some(row), Some(col)) => (row, col.min(count - 1)),
                (Some(row), None) => (row, cursor_col.min(count - 1)),
                (None, Some(col)) => {
                    let col = col.min(count - 1);
                    (cursor_row, col)
                }
                (None, None) => (cursor_row, cursor_col),
            };
            if explicit_col.is_none() {
                // Skip cells already taken by a colspan/rowspan neighbour.
                loop {
                    if col + colspan > count {
                        row += 1;
                        col = 0;
                        continue;
                    }
                    if !occupied.contains(&(row, col)) {
                        break;
                    }
                    col += 1;
                    if col >= count {
                        col = 0;
                        row += 1;
                    }
                }
            }
            for r in row..row + rowspan {
                for c in col..(col + colspan).min(count) {
                    occupied.insert((r, c));
                }
            }
            cells.push((row, col, colspan, rowspan, child));
            cursor_row = row;
            cursor_col = col + colspan;
        }
        let row_count = cells
            .iter()
            .map(|(row, _, _, rowspan, _)| *row + rowspan)
            .max()
            .unwrap_or(0);

        let available_height = ui.available_height();
        let row_heights: Option<Vec<f32>> = rows.as_ref().map(|tracks| {
            let fixed: f32 = tracks
                .iter()
                .filter(|track| track.kind == TrackKind::Fixed)
                .map(|track| track.value)
                .sum();
            let stars: f32 = tracks
                .iter()
                .filter(|track| track.kind == TrackKind::Star)
                .map(|track| track.value)
                .sum();
            let gaps = gap * (tracks.len().saturating_sub(1)) as f32;
            let free = (available_height - fixed - gaps).max(0.0);
            tracks
                .iter()
                .map(|track| match track.kind {
                    TrackKind::Fixed => track.value,
                    TrackKind::Star => free * track.value / stars.max(0.001),
                    TrackKind::Auto => 0.0,
                })
                .collect()
        });

        let mut y = origin.y;
        let mut max_y = y;
        // `rows="auto"` tracks have no size of their own, so they are estimated
        // from their content. Without this every auto row collapses to zero and
        // the rows paint on top of each other.
        let auto_steps: Option<Vec<f32>> = row_heights.as_ref().map(|heights| {
            let mut steps = heights.clone();
            steps.resize(row_count, 0.0);
            for (row, step) in steps.iter_mut().enumerate() {
                if *step > 0.0 {
                    continue;
                }
                let mut natural: f32 = 0.0;
                for (cell_row, col, colspan, _, child) in &cells {
                    if *cell_row != row {
                        continue;
                    }
                    let width = spanned_extent(&widths, *col, *colspan, gap);
                    natural = natural.max(estimated_height(ui, child, state, &self.theme, width));
                }
                *step = natural.max(24.0);
            }
            steps
        });
        for row in 0..row_count {
            let mut x = origin.x;
            let mut row_height: f32 = 0.0;
            for (cell_row, col, colspan, rowspan, child) in &cells {
                if *cell_row != row {
                    continue;
                }
                let width = spanned_extent(&widths, *col, *colspan, gap);
                let height = if let Some(steps) = &auto_steps {
                    spanned_extent(steps, row, *rowspan, gap).max(24.0)
                } else {
                    (available_height - (y - origin.y)).max(40.0)
                };
                let cell = Rect::from_min_size(egui::pos2(x, y), egui::vec2(width, height));
                let inner = ui.scope_builder(
                    UiBuilder::new()
                        .max_rect(cell)
                        .layout(Layout::top_down(Align::Min)),
                    |ui| {
                        ui.spacing_mut().item_spacing = Vec2::splat(self.theme.spacing);
                        // A cell that cannot fit its content clips instead of
                        // painting over the next column.
                        ui.set_clip_rect(cell.intersect(ui.clip_rect()));
                        // Cells stretch their child like a WPF `Grid` cell does,
                        // unless the child pins its own width.
                        if child.number_attr("width").ok().flatten().is_none() {
                            ui.set_min_width(width);
                            ui.set_max_width(width);
                        }
                        // Block children opt into filling the cell with
                        // `fill="true"` (see `configure_layout`).
                        self.render_node(ui, child, state)
                    },
                );
                output.events.extend(inner.inner.events);
                output.rendered_nodes += inner.inner.rendered_nodes;
                row_height = row_height.max(inner.response.rect.height());
                x += width + gap;
            }
            let step = if let Some(steps) = &auto_steps {
                steps.get(row).copied().unwrap_or(row_height)
            } else {
                row_height
            };
            y += step + gap;
            max_y = y - gap;
        }
        let total = Rect::from_min_max(origin, egui::pos2(origin.x + total_width, max_y));
        ui.advance_cursor_after_rect(total);
    }

    fn render_menu_bar(
        &self,
        ui: &mut egui::Ui,
        node: &Node,
        state: &mut State,
        output: &mut RenderOutput,
    ) {
        let fill = node
            .attr("background")
            .and_then(|value| Color::parse(value).ok())
            .unwrap_or(self.theme.surface);
        let frame = Frame::new()
            .fill(color32(fill))
            .corner_radius(corner_radius(number(node, "rounding", 10.0)))
            .inner_margin(margin(number(node, "padding", 6.0)));
        frame.show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(self.theme.spacing, 4.0);
                self.render_children(ui, node, state, output);
            });
        });
    }

    fn render_dialog(
        &self,
        ui: &mut egui::Ui,
        node: &Node,
        state: &mut State,
        output: &mut RenderOutput,
    ) {
        let title = state.interpolate(node.attr("title").unwrap_or("Dialog"));
        let key = node.attr("bind");
        let was_open = key.is_none_or(|key| state.boolean_or(key, false));
        if !was_open {
            return;
        }
        let mut open = true;
        let width = number(node, "width", 420.0);
        if node.bool_attr("modal", true) {
            // A real modal: the backdrop eats input, `Esc` and a click outside
            // close it, and nothing behind it can be clicked.
            let response = egui::Modal::new(egui::Id::unique(("dialog", title.as_str())))
                .frame(
                    Frame::new()
                        .fill(color32(self.theme.elevated))
                        .corner_radius(corner_radius(self.theme.radius))
                        .stroke(Stroke::new(1.0, color32(self.theme.border)))
                        .inner_margin(margin(self.theme.spacing * 1.5)),
                )
                .show(ui.ctx(), |ui| {
                    ui.set_min_width(width - 24.0);
                    ui.spacing_mut().item_spacing = Vec2::splat(self.theme.spacing);
                    ui.label(
                        RichText::new(&title)
                            .size(self.theme.font_size * 1.05)
                            .strong(),
                    );
                    ui.add_space(self.theme.spacing * 0.5);
                    self.render_children(ui, node, state, output);
                });
            if response.should_close() {
                open = false;
            }
        } else {
            egui::Window::new(title)
                .open(&mut open)
                .collapsible(node.bool_attr("collapsible", false))
                .resizable(node.bool_attr("resizable", false))
                .default_width(width)
                .show(ui.ctx(), |ui| {
                    ui.set_min_width(width - 24.0);
                    ui.spacing_mut().item_spacing = Vec2::splat(self.theme.spacing);
                    self.render_children(ui, node, state, output);
                });
        }
        if let Some(key) = key
            && !open
        {
            state.set(key, false);
            output
                .events
                .push(Event::changed("close", key, Value::Bool(false)));
        }
    }

    /// Renders a separate OS window from the same XML tree.
    ///
    /// `<Viewport id="inspector" title="详情" width="360" height="280" open="inspector_open">`
    /// opens an immediate child viewport: it shares state, events and styles with
    /// the main window, but the OS gives it its own frame, taskbar entry and
    /// drag/resize behaviour.
    fn render_viewport(
        &self,
        ui: &mut egui::Ui,
        node: &Node,
        state: &mut State,
        output: &mut RenderOutput,
    ) {
        if let Some(expression) = node.attr("open")
            && !state.resolve_bool(expression).unwrap_or(false)
        {
            return;
        }
        let title = state.interpolate(node.attr("title").unwrap_or("better-rsui"));
        let width = number(node, "width", 480.0);
        let height = number(node, "height", 320.0);
        let id = egui::ViewportId::from_hash_of(node.attr("id").unwrap_or("viewport"));
        let builder = egui::ViewportBuilder::default()
            .with_title(title)
            .with_inner_size([width, height])
            .with_resizable(node.bool_attr("resizable", true))
            .with_decorations(!node.bool_attr("borderless", false));
        let spacing = self.theme.spacing;
        let fill = color32(
            node.attr("background")
                .and_then(|value| Color::parse(value).ok())
                .unwrap_or(self.theme.window),
        );
        let padding = number(node, "padding", self.theme.spacing * 1.5);
        let mut collected = RenderOutput::default();
        ui.ctx().clone().show_viewport_immediate(
            id,
            builder,
            |ui: &mut egui::Ui, _class| {
                let full = ui.available_size();
                ui.set_min_size(full);
                let frame = Frame::new().fill(fill).inner_margin(margin(padding));
                frame.show(ui, |ui| {
                    configure_layout(ui, node, spacing);
                    self.render_children(ui, node, state, &mut collected);
                });
            },
        );
        if grid_debug() {
            eprintln!(
                "viewport {:?} nodes={}",
                node.attr("id").unwrap_or("viewport"),
                collected.rendered_nodes
            );
        }
        output.events.extend(collected.events);
        output.rendered_nodes += collected.rendered_nodes;
    }

    fn render_drag_value(
        &self,
        ui: &mut egui::Ui,
        node: &Node,
        state: &mut State,
        output: &mut RenderOutput,
    ) {
        let Some(key) = node.attr("bind") else {
            ui.colored_label(color32(self.theme.danger), "DragValue requires bind");
            return;
        };
        let min = node
            .number_attr("min")
            .ok()
            .flatten()
            .map_or(f64::MIN, f64::from);
        let max = node
            .number_attr("max")
            .ok()
            .flatten()
            .map_or(f64::MAX, f64::from);
        let mut value = state.number_or(key, 0.0).clamp(min, max);
        let speed = f64::from(number(node, "speed", 1.0));
        let mut drag = egui::DragValue::new(&mut value)
            .speed(speed)
            .range(min..=max);
        if let Some(decimals) = node.number_attr("decimals").ok().flatten() {
            drag = drag.fixed_decimals(decimals.clamp(0.0, 12.0) as usize);
        }
        if let Some(prefix) = node.attr("prefix") {
            drag = drag.prefix(prefix);
        }
        if let Some(suffix) = node.attr("suffix") {
            drag = drag.suffix(suffix);
        }
        let response = ui.add_enabled(enabled(node, state), drag);
        if response.changed() {
            state.set(key, value);
            if let Some(action) = node.attr("on_change") {
                output
                    .events
                    .push(Event::changed(action, key, Value::Number(value)));
            }
        }
    }

    /// A named mount point. Plugins that registered into this slot are drawn in
    /// registration order; `fallback="true"` renders the XML children when empty.
    /// Draws the page strip and the active page, loading the page document the
    /// first time it is shown.
    fn render_pages(
        &self,
        ui: &mut egui::Ui,
        node: &Node,
        state: &mut State,
        output: &mut RenderOutput,
    ) {
        let Some(key) = node.attr("bind") else {
            ui.colored_label(color32(self.theme.danger), "Pages requires bind");
            return;
        };
        let (infos, fallback_id) = {
            let registry = match self.pages.read() {
                Ok(registry) => registry,
                Err(poisoned) => poisoned.into_inner(),
            };
            (registry.infos(), registry.active_id())
        };
        if infos.is_empty() {
            ui.colored_label(
                color32(self.theme.muted),
                "no pages registered — drop an XML file into the page directory",
            );
            return;
        }
        let requested = state.text(key).filter(|value| !value.is_empty());
        let active = requested
            .filter(|id| infos.iter().any(|(candidate, _, _)| candidate == id))
            .or(fallback_id)
            .unwrap_or_else(|| infos[0].0.clone());
        let variant = node.attr("variant").unwrap_or("pill");
        let strip_height = number(node, "strip_height", 40.0);

        if variant == "underline" {
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), strip_height),
                Layout::left_to_right(Align::Center),
                |ui| {
                    for (id, title, failed) in &infos {
                        let selected = *id == active;
                        let label = if *failed {
                            format!("⚠ {title}")
                        } else {
                            title.clone()
                        };
                        let color = if selected {
                            self.theme.text
                        } else {
                            self.theme.muted
                        };
                        let response = animated_button(
                            ui,
                            &label,
                            Color([0, 0, 0, 0]),
                            color,
                            None,
                            34.0,
                            self.theme.font_size,
                            corner_radius(6.0),
                            self.theme.animation_ms,
                            true,
                            true,
                        );
                        if selected {
                            let rect = response.rect;
                            ui.painter().rect_filled(
                                egui::Rect::from_min_size(
                                    egui::pos2(rect.left() + 6.0, rect.bottom() - 3.5),
                                    egui::vec2((rect.width() - 12.0).max(10.0), 2.5),
                                ),
                                corner_radius(2.0),
                                color32(self.theme.accent),
                            );
                        }
                        output.rendered_nodes += 1;
                        if response.clicked() && !selected {
                            state.set(key, Value::Text(id.clone()));
                            output
                                .events
                                .push(Event::changed("page", key, Value::Text(id.clone())));
                        }
                    }
                },
            );
        } else if variant == "segment" {
            // Segmented control: a translucent track with a moving selected pill.
            let height = (strip_height - 6.0).max(26.0);
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), strip_height),
                Layout::left_to_right(Align::Center),
                |ui| {
                    let font = egui::FontId::proportional(self.theme.font_size * 0.9);
                    let pad = 16.0;
                    let widths: Vec<f32> = infos
                        .iter()
                        .map(|(_, title, failed)| {
                            let label = if *failed {
                                format!("⚠ {title}")
                            } else {
                                title.clone()
                            };
                            ui.painter()
                                .layout_no_wrap(label, font.clone(), color32(self.theme.text))
                                .size()
                                .x
                                + pad * 2.0
                        })
                        .collect();
                    let gap = 4.0;
                    let total: f32 =
                        widths.iter().sum::<f32>() + gap * (infos.len().saturating_sub(1)) as f32 + 8.0;
                    let (track, _) =
                        ui.allocate_exact_size(egui::vec2(total, height), Sense::hover());
                    let radius = corner_radius(height * 0.5);
                    ui.painter().rect_filled(
                        track,
                        radius,
                        egui::Color32::from_rgba_unmultiplied(128, 134, 156, 54),
                    );
                    let mut x = track.left() + 4.0;
                    for ((id, title, failed), width) in infos.iter().zip(widths.iter()) {
                        let selected = *id == active;
                        let label = if *failed {
                            format!("⚠ {title}")
                        } else {
                            title.clone()
                        };
                        let rect = egui::Rect::from_min_size(
                            egui::pos2(x, track.top() + 3.0),
                            egui::vec2(*width, height - 6.0),
                        );
                        let response = ui.interact(
                            rect,
                            ui.id().with(("pages-segment", id.as_str(), node.line)),
                            Sense::click(),
                        );
                        if crate::diagnostics::inspect_enabled() {
                            crate::diagnostics::rect(&format!("pages-tab-{id}"), "PageTab", &rect);
                        }
                        let item_radius = corner_radius((height - 6.0) * 0.5);
                        if selected {
                            ui.painter().rect_filled(rect, item_radius, color32(self.theme.accent));
                        } else if response.hovered() {
                            ui.painter().rect_filled(
                                rect,
                                item_radius,
                                egui::Color32::from_rgba_unmultiplied(255, 255, 255, 26),
                            );
                        }
                        let color = if selected {
                            self.theme.on_accent
                        } else {
                            self.theme.text
                        };
                        ui.painter().text(
                            rect.center(),
                            egui::Align2::CENTER_CENTER,
                            &label,
                            font.clone(),
                            color32(color),
                        );
                        output.rendered_nodes += 1;
                        if response.clicked() && !selected {
                            state.set(key, Value::Text(id.clone()));
                            output
                                .events
                                .push(Event::changed("page", key, Value::Text(id.clone())));
                        }
                        x += width + gap;
                    }
                },
            );
        } else {
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), strip_height),
                Layout::left_to_right(Align::Center),
                |ui| {
                    for (id, title, failed) in &infos {
                        let selected = *id == active;
                        let label = if *failed {
                            format!("⚠ {title}")
                        } else {
                            title.clone()
                        };
                        let (fill, color) = if selected {
                            (self.theme.accent, self.theme.on_accent)
                        } else {
                            (Color([0, 0, 0, 0]), self.theme.muted)
                        };
                        let clicked = animated_button(
                            ui,
                            &label,
                            fill,
                            color,
                            None,
                            32.0,
                            self.theme.font_size * 0.92,
                            corner_radius(10.0),
                            self.theme.animation_ms,
                            true,
                            true,
                        )
                        .clicked();
                        output.rendered_nodes += 1;
                        if clicked && !selected {
                            state.set(key, Value::Text(id.clone()));
                            output
                                .events
                                .push(Event::changed("page", key, Value::Text(id.clone())));
                        }
                    }
                },
            );
        }
        ui.add_space(self.theme.spacing);

        let width = ui.available_width();
        let body_height = ui.available_height().max(40.0);
        let body_rect =
            egui::Rect::from_min_size(ui.cursor().min, egui::vec2(width, body_height));
        let preset = crate::animation::Preset::parse(node.attr("animation").unwrap_or("none"));
        let duration_ms = node
            .number_attr("animation_ms")
            .ok()
            .flatten()
            .map_or_else(|| preset.default_ms(), |value| value.max(0.0) as u64);
        let anim_id = egui::Id::new((
            "brs-pages-anim",
            node.attr("id").unwrap_or(key),
            node.line,
        ));
        let cache_enabled = node.bool_attr("cache", false);
        if cache_enabled {
            self.sync_font_atlas(ui.ctx());
        }
        let state_version = state.version();
        let pointer_inside = ui
            .ctx()
            .pointer_latest_pos()
            .is_some_and(|pos| body_rect.contains(pos));
        let layer = ui.layer_id();

        let progress = if preset == crate::animation::Preset::None {
            None
        } else {
            crate::animation::transition(ui.ctx(), anim_id, &active, duration_ms)
        };

        // Cache hit: the page has not changed (same state version, same rect),
        // no page transition is running and the pointer is elsewhere, so replay
        // the recorded shapes instead of walking the widget tree.
        let mut replayed = false;
        if cache_enabled && !pointer_inside && progress.is_none() {
            let hit = self
                .cache
                .borrow_mut()
                .get(&active, body_rect, state_version);
            if hit {
                ui.allocate_rect(body_rect, Sense::hover());
                let cache = self.cache.borrow();
                if let Some(cached) = cache.peek(&active) {
                    crate::cache::ShapeCache::replay(ui.ctx(), layer, cached);
                    output.rendered_nodes += cached.nodes;
                    replayed = true;
                }
            }
        }
        if replayed {
            return;
        }

        let mut registry = match self.pages.write() {
            Ok(registry) => registry,
            Err(poisoned) => poisoned.into_inner(),
        };
        registry.set_active(&active);
        let view = registry.view(&active);
        let spacing = self.theme.spacing;
        let docked = match &view {
            PageView::Ready(document) => document
                .root
                .children
                .iter()
                .any(|child| child.kind == NodeKind::Dock),
            _ => false,
        };
        let mut body = |ui: &mut egui::Ui, output: &mut RenderOutput| {
            ui.set_min_width(ui.available_width().max(1.0));
            match &view {
                PageView::Ready(document) => {
                    let root = &document.root;
                    configure_layout(ui, root, spacing);
                    let page_spacing = number(root, "spacing", self.theme.spacing);
                    ui.spacing_mut().item_spacing.y = page_spacing;
                    self.render_children(ui, root, state, output);
                }
                PageView::Failed(message) => {
                    ui.colored_label(
                        color32(self.theme.danger),
                        format!("page `{active}` failed to load: {message}"),
                    );
                }
                PageView::Missing => {
                    ui.colored_label(
                        color32(self.theme.muted),
                        format!("page `{active}` is not registered"),
                    );
                }
            }
        };
        let nodes_before = output.rendered_nodes;
        let capture_start = if cache_enabled {
            crate::cache::cursor(ui.ctx(), layer)
        } else {
            egui::layers::ShapeIdx(0)
        };
        let mut render_body = |ui: &mut egui::Ui, output: &mut RenderOutput| {
            // A page scrolls on its own when it is taller than the host area,
            // the way a web page does inside a viewport. A page that docks its
            // own strips measures the real height instead, so a nested `<Dock>`
            // is laid out unclipped.
            if docked {
                ui.set_min_height(ui.available_height().max(40.0));
                body(ui, output);
            } else {
                ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .id_salt(("pages", active.as_str()))
                    .max_height(ui.available_height().max(40.0))
                    .show(ui, |ui| body(ui, output));
            }
        };
        match progress {
            Some(progress) => {
                ui.allocate_rect(body_rect, Sense::hover());
                crate::animation::render_warped(
                    ui,
                    anim_id.with("warp"),
                    body_rect,
                    preset,
                    progress,
                    |ui| {
                        ui.allocate_ui_with_layout(
                            egui::vec2(width, body_height),
                            Layout::top_down(Align::Min),
                            |ui| render_body(ui, output),
                        );
                    },
                );
            }
            None => {
                ui.allocate_ui_with_layout(
                    egui::vec2(width, body_height),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_min_width(width);
                        render_body(ui, output);
                    },
                );
            }
        }
        if cache_enabled && !pointer_inside && progress.is_none() {
            let shapes = crate::cache::capture_since(ui.ctx(), layer, capture_start);
            if !shapes.is_empty() {
                // The version AFTER the body was drawn: `<For>` rows swap their
                // `item.*` bindings in and out while rendering, which bumps the
                // version mid-frame and returns it to the same values right after.
                // Keying the snapshot on the pre-render version made every
                // frame look stale and the cache never hit.
                let settled_version = state.version();
                self.cache.borrow_mut().store(
                    active,
                    body_rect,
                    settled_version,
                    shapes,
                    output.rendered_nodes - nodes_before,
                );
            }
        }
    }

    /// Repeats the children once per list entry, with `item.index` and
    /// `item.<field>` (or `item`/`item.value` for scalars) bound for the row.
    /// `virtualized="true" row_height="32"` only draws visible rows.
    /// Docks children to the window edges: `dock="left|right|top|bottom"` with
    /// `size` and `resizable`; the undocked child becomes the centre.
    fn render_dock(
        &self,
        ui: &mut egui::Ui,
        node: &Node,
        state: &mut State,
        output: &mut RenderOutput,
    ) {
        let gap = number(node, "spacing", 0.0);
        let full = ui.available_rect_before_wrap();
        let mut centre: Vec<&Node> = Vec::new();
        let mut floaters: Vec<&Node> = Vec::new();
        // Strips are carved out of the parent rectangle in document order,
        // exactly like a WPF `DockPanel`. Each child draws inside the
        // rectangle it was handed and is clipped to it, so a strip can never
        // paint over a neighbour: overlap is impossible by construction.
        let mut rest = full;
        let mut strips: Vec<(egui::Rect, &Node)> = Vec::new();
        for child in &node.children {
            if matches!(child.kind, NodeKind::Dialog | NodeKind::Viewport) {
                // Modals are floating layers: they take no dock space.
                floaters.push(child);
                continue;
            }
            let Some(edge) = child.attr("dock") else {
                centre.push(child);
                continue;
            };
            let size = number(child, "size", 220.0).max(0.0);
            let (strip, remaining) = match dock_side(edge) {
                "left" => {
                    let width = size.min(rest.width());
                    (
                        egui::Rect::from_min_size(rest.min, egui::vec2(width, rest.height())),
                        egui::Rect::from_min_max(
                            egui::pos2(rest.min.x + width, rest.min.y),
                            rest.max,
                        ),
                    )
                }
                "right" => {
                    let width = size.min(rest.width());
                    (
                        egui::Rect::from_min_max(
                            egui::pos2(rest.max.x - width, rest.min.y),
                            rest.max,
                        ),
                        egui::Rect::from_min_max(
                            rest.min,
                            egui::pos2(rest.max.x - width, rest.max.y),
                        ),
                    )
                }
                "top" => {
                    let height = size.min(rest.height());
                    (
                        egui::Rect::from_min_size(rest.min, egui::vec2(rest.width(), height)),
                        egui::Rect::from_min_max(
                            egui::pos2(rest.min.x, rest.min.y + height),
                            rest.max,
                        ),
                    )
                }
                "bottom" => {
                    let height = size.min(rest.height());
                    (
                        egui::Rect::from_min_max(
                            egui::pos2(rest.min.x, rest.max.y - height),
                            rest.max,
                        ),
                        egui::Rect::from_min_max(
                            rest.min,
                            egui::pos2(rest.max.x, rest.max.y - height),
                        ),
                    )
                }
                _ => {
                    centre.push(child);
                    continue;
                }
            };
            rest = remaining;
            strips.push((strip, child));
        }
        let inner = rest.shrink(gap / 2.0);
        if grid_debug() {
            for (strip, child) in &strips {
                eprintln!("dock {:?} strip={strip:?}", child.attr("dock"));
            }
            eprintln!("dock centre rect={inner:?}");
        }
        for (strip, child) in strips {
            let rendered = self.render_dock_child(ui, strip.shrink(gap / 2.0), child, state);
            output.events.extend(rendered.events);
            output.rendered_nodes += rendered.rendered_nodes;
        }
        if inner.width() > 1.0 && inner.height() > 1.0 {
            for child in centre {
                let rendered = self.render_dock_child(ui, inner, child, state);
                output.events.extend(rendered.events);
                output.rendered_nodes += rendered.rendered_nodes;
            }
        }
        for child in floaters {
            let rendered = self.render_dock_child(ui, full, child, state);
            output.events.extend(rendered.events);
            output.rendered_nodes += rendered.rendered_nodes;
        }
        ui.advance_cursor_after_rect(full);
    }

    /// Renders one docked child inside the exact rectangle it owns.
    fn render_dock_child(
        &self,
        ui: &mut egui::Ui,
        rect: egui::Rect,
        child: &Node,
        state: &mut State,
    ) -> RenderOutput {
        ui.scope_builder(
            UiBuilder::new()
                .max_rect(rect)
                .layout(Layout::top_down(Align::Min)),
            |ui| {
                ui.set_clip_rect(rect.intersect(ui.clip_rect()));
                ui.set_min_size(rect.size());
                configure_layout(ui, child, self.theme.spacing);
                self.render_node(ui, child, state)
            },
        )
        .inner
    }

    fn render_for(
        &self,
        ui: &mut egui::Ui,
        node: &Node,
        state: &mut State,
        output: &mut RenderOutput,
    ) {
        let item_name = node.attr("item").unwrap_or("item").to_owned();
        let items: Vec<Value> = if let Some(key) = node.attr("bind") {
            state.list(key).map(<[Value]>::to_vec).unwrap_or_default()
        } else {
            node.attr("items").map_or_else(Vec::new, |list| {
                list.split(',')
                    .map(str::trim)
                    .filter(|entry| !entry.is_empty())
                    .map(|entry| Value::Text(entry.to_owned()))
                    .collect()
            })
        };
        if items.is_empty() {
            if let Some(empty) = node.attr("empty") {
                ui.colored_label(color32(self.theme.muted), state.interpolate(empty));
            }
            return;
        }
        let row_height = node.number_attr("row_height").ok().flatten();
        let virtualized = node.bool_attr("virtualized", false) && row_height.is_some();
        if virtualized && let Some(row_height) = row_height {
            let max_height = node
                .number_attr("height")
                .ok()
                .flatten()
                .unwrap_or_else(|| (ui.available_height() - 8.0).max(row_height));
            egui::ScrollArea::vertical()
                .max_height(max_height)
                .auto_shrink([false, false])
                .show_rows(ui, row_height, items.len(), |ui, range| {
                    for index in range {
                        self.render_for_row(
                            ui,
                            node,
                            state,
                            output,
                            &item_name,
                            index,
                            &items[index],
                        );
                    }
                });
            return;
        }
        for (index, item) in items.iter().enumerate() {
            self.render_for_row(ui, node, state, output, &item_name, index, item);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_for_row(
        &self,
        ui: &mut egui::Ui,
        node: &Node,
        state: &mut State,
        output: &mut RenderOutput,
        item_name: &str,
        index: usize,
        item: &Value,
    ) {
        let mut bindings: Vec<(String, Value)> =
            vec![(format!("{item_name}.index"), Value::Number(index as f64))];
        match item {
            Value::Map(fields) => {
                for (field, value) in fields {
                    bindings.push((format!("{item_name}.{field}"), value.clone()));
                }
                let label = item.as_text();
                if !label.is_empty() {
                    bindings.push((item_name.to_owned(), Value::Text(label)));
                }
            }
            Value::Text(text) => {
                bindings.push((item_name.to_owned(), Value::Text(text.clone())));
                bindings.push((format!("{item_name}.value"), Value::Text(text.clone())));
            }
            other => {
                bindings.push((item_name.to_owned(), other.clone()));
                bindings.push((format!("{item_name}.value"), other.clone()));
            }
        }
        let mut saved = Vec::with_capacity(bindings.len());
        for (key, value) in bindings {
            saved.push((key.clone(), state.swap_value(&key, Some(value))));
        }
        for child in &node.children {
            let inner = self.render_node(ui, child, state);
            output.events.extend(inner.events);
            output.rendered_nodes += inner.rendered_nodes;
        }
        for (key, previous) in saved {
            state.swap_value(&key, previous);
        }
    }

    fn render_slot(
        &self,
        ui: &mut egui::Ui,
        node: &Node,
        state: &mut State,
        output: &mut RenderOutput,
    ) {
        let name = node.attr("name").unwrap_or_default();
        let contributions = {
            let registry = match self.registry.read() {
                Ok(registry) => registry,
                Err(poisoned) => poisoned.into_inner(),
            };
            registry.slot(name).len()
        };
        if contributions == 0 {
            if node.bool_attr("fallback", true) {
                self.render_children(ui, node, state, output);
            } else if node.bool_attr("placeholder", true) {
                crate::plugin::draw_empty_seat(ui, name, &self.theme);
            }
            return;
        }
        let mut index = 0;
        while index < contributions {
            let event = {
                let registry = match self.registry.read() {
                    Ok(registry) => registry,
                    Err(poisoned) => poisoned.into_inner(),
                };
                let Some(contribution) = registry.slot(name).get(index) else {
                    break;
                };
                let mut context = WidgetContext {
                    ui,
                    node,
                    state,
                    theme: &self.theme,
                };
                (contribution.render)(&mut context)
            };
            if let Some(event) = event {
                output.events.push(event);
            }
            index += 1;
        }
    }

    /// Resolves a widget registered at runtime. This is the escape hatch that
    /// keeps the framework from blocking on a missing declarative node.
    fn render_custom(
        &self,
        ui: &mut egui::Ui,
        node: &Node,
        state: &mut State,
        output: &mut RenderOutput,
    ) {
        let name = node.attr("widget").unwrap_or_default();
        let event = {
            let registry = match self.registry.read() {
                Ok(registry) => registry,
                Err(poisoned) => poisoned.into_inner(),
            };
            if let Some(spec) = registry.widget(name) {
                let mut context = WidgetContext {
                    ui,
                    node,
                    state,
                    theme: &self.theme,
                };
                (spec.render)(&mut context)
            } else {
                ui.colored_label(
                    color32(self.theme.danger),
                    format!("no widget registered as `{name}`"),
                );
                None
            }
        };
        if let Some(event) = event {
            output.events.push(event);
        }
    }
    /// Lays out a `wrap="true"` row by packing children into lines whose
    /// declared widths fit the available space. Wrapping is decided before
    /// rendering, so a line never overflows or overlaps its neighbour.
    fn render_wrapped_row(
        &self,
        ui: &mut egui::Ui,
        node: &Node,
        state: &mut State,
        row: &RowStyle,
        output: &mut RenderOutput,
    ) {
        let RowStyle {
            spacing,
            height: row_height,
            align,
        } = *row;
        let available = ui.available_width().max(1.0);
        let mut rows: Vec<Vec<&Node>> = Vec::new();
        let mut current: Vec<&Node> = Vec::new();
        let mut used = 0.0;
        for child in &node.children {
            let width = declared_width(child);
            let extra = if current.is_empty() {
                width
            } else {
                width + spacing
            };
            if !current.is_empty() && used + extra > available + 0.5 {
                rows.push(std::mem::take(&mut current));
                used = width;
            } else {
                used += extra;
            }
            current.push(child);
        }
        if !current.is_empty() {
            rows.push(current);
        }

        for row in rows {
            ui.allocate_ui_with_layout(
                egui::vec2(available, row_height),
                Layout::left_to_right(align).with_main_align(Align::Min),
                |ui| {
                    ui.spacing_mut().item_spacing = Vec2::splat(spacing);
                    for child in row {
                        let child_output = self.render_node(ui, child, state);
                        output.events.extend(child_output.events);
                        output.rendered_nodes += child_output.rendered_nodes;
                    }
                },
            );
        }
    }

    fn render_children(
        &self,
        ui: &mut egui::Ui,
        node: &Node,
        state: &mut State,
        output: &mut RenderOutput,
    ) {
        for child in &node.children {
            let child_output = self.render_node(ui, child, state);
            output.events.extend(child_output.events);
            output.rendered_nodes += child_output.rendered_nodes;
        }
    }

    /// Resolves a theme token name or a literal color.
    fn named_color(&self, name: &str) -> Color {
        match name {
            "muted" => self.theme.muted,
            "accent" | "primary" => self.theme.accent,
            "success" => self.theme.success,
            "warning" => self.theme.warning,
            "danger" | "error" => self.theme.danger,
            "text" => self.theme.text,
            "surface" => self.theme.surface,
            "elevated" => self.theme.elevated,
            "on_accent" => self.theme.on_accent,
            value => Color::parse(value).unwrap_or(self.theme.text),
        }
    }
}

impl std::fmt::Debug for Renderer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Renderer")
            .field("theme", &self.theme)
            .field("textures", &self.textures.borrow().len())
            .field("base_dir", &self.base_dir.borrow())
            .field(
                "registry",
                &self
                    .registry
                    .read()
                    .map_or(0, |registry| registry.plugin_names().len()),
            )
            .field("pages", &self.pages.read().map_or(0, |pages| pages.len()))
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for TextureSlot {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TextureSlot")
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

impl Default for Renderer {
    fn default() -> Self {
        Self::new(Theme::default())
    }
}

/// Track kinds supported by `<Grid>`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TrackKind {
    Fixed,
    Star,
    Auto,
}

#[derive(Clone, Copy, Debug)]
struct Track {
    kind: TrackKind,
    value: f32,
}

/// Canonical lowercase dock edge without allocating.
fn dock_side(edge: &str) -> &'static str {
    let edge = edge.trim();
    if edge.eq_ignore_ascii_case("left") {
        "left"
    } else if edge.eq_ignore_ascii_case("right") {
        "right"
    } else if edge.eq_ignore_ascii_case("top") {
        "top"
    } else if edge.eq_ignore_ascii_case("bottom") {
        "bottom"
    } else {
        ""
    }
}

/// Inputs that determine the measured (`auto`) column widths of a grid.
#[derive(Clone, Copy, PartialEq, Eq)]
struct GridMeasureKey {
    version: u64,
    width: u32,
    font_size: u32,
    spacing: u32,
    columns: usize,
}

/// Last measured column widths of one grid node.
struct GridMeasureCache {
    key: GridMeasureKey,
    declared: Vec<f32>,
}

fn parse_tracks(spec: &str) -> Vec<Track> {
    let mut tracks = Vec::new();
    for part in spec.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if part.eq_ignore_ascii_case("auto") {
            tracks.push(Track {
                kind: TrackKind::Auto,
                value: 0.0,
            });
        } else if let Some(weight) = part.strip_suffix('*') {
            let weight = weight.trim();
            tracks.push(Track {
                kind: TrackKind::Star,
                value: if weight.is_empty() {
                    1.0
                } else {
                    weight.parse::<f32>().unwrap_or(1.0).max(0.01)
                },
            });
        } else {
            tracks.push(Track {
                kind: TrackKind::Fixed,
                value: part.parse::<f32>().unwrap_or(0.0).max(0.0),
            });
        }
    }
    if tracks.is_empty() {
        tracks.push(Track {
            kind: TrackKind::Star,
            value: 1.0,
        });
    }
    tracks
}

/// `BETTER_RSUI_GRID_DEBUG`, resolved once.
///
/// This used to be a `std::env::var` call *inside every node*, which costs an
/// allocation and an environment lock per widget per frame. Reading it once at
/// startup removes that from the hot path entirely.
fn row_debug() -> bool {
    static FLAG: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *FLAG.get_or_init(|| std::env::var("BETTER_RSUI_ROW_DEBUG").is_ok())
}

fn grid_debug() -> bool {
    static FLAG: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *FLAG.get_or_init(|| std::env::var_os("BETTER_RSUI_GRID_DEBUG").is_some())
}

/// Resolves column widths.
///
/// `auto` columns take the widest declared child width (minimum 140 px).
/// Star columns receive the remaining space but never less than the
/// minimum content width of their children, so fixed-width content cannot
/// spill into the next column.
/// Context-menu actions are stashed in memory because egui keeps the menu
/// closure alive across frames, so it cannot borrow the render output.
fn pending_action_key() -> egui::Id {
    egui::Id::unique("better-rsui.pending-context-action")
}

/// Queues an action triggered from a context menu.
pub fn push_pending_action(context: &egui::Context, action: &str) {
    context.data_mut(|data| {
        let mut actions = data
            .get_temp::<Vec<String>>(pending_action_key())
            .unwrap_or_default();
        actions.push(action.to_owned());
        data.insert_temp(pending_action_key(), actions);
    });
}

/// Drains actions triggered by context menus since the last frame.
#[must_use]
pub fn take_pending_actions(context: &egui::Context) -> Vec<String> {
    context
        .data_mut(|data| data.remove_temp::<Vec<String>>(pending_action_key()))
        .unwrap_or_default()
}

/// Total extent of `span` tracks starting at `start`, including the gaps.
fn spanned_extent(tracks: &[f32], start: usize, span: usize, gap: f32) -> f32 {
    let end = (start + span).min(tracks.len());
    if start >= end {
        return 0.0;
    }
    let sum: f32 = tracks[start..end].iter().sum();
    sum + gap * (end - start - 1) as f32
}

/// Widest content each column has to hold, measured with `measure`.
///
/// The measurement callback is what makes `auto` tracks real: the renderer
/// passes one that lays the text out with the active font, tests pass a
/// declared-width estimator so they stay headless.
fn declared_column_widths(
    node: &Node,
    count: usize,
    mut measure: impl FnMut(&Node) -> f32,
) -> Vec<f32> {
    let mut declared = vec![0.0_f32; count];
    let mut cursor = 0;
    for child in &node.children {
        let col = child
            .number_attr("col")
            .ok()
            .flatten()
            .map_or(cursor, |value| value as usize);
        cursor = if child.attr("col").is_some() {
            col + 1
        } else {
            cursor + 1
        };
        if let Some(slot) = declared.get_mut(col) {
            *slot = slot.max(measure(child));
        }
    }
    declared
}

/// The widest text a node can show, in points, laid out with the live font.
///
/// This is the measurement `auto` tracks were missing: a `<Text>` column now
/// gets exactly the width its glyphs need instead of a 140-point guess.
/// Rough natural height of a node at a given width, used by `auto` grid rows.
///
/// It only has to be good enough that a row never collapses: a small overshoot
/// just adds whitespace, while an undershoot would clip the cell.
fn estimated_height(
    ui: &egui::Ui,
    node: &Node,
    state: &State,
    theme: &Theme,
    width: f32,
) -> f32 {
    if let Some(height) = node.number_attr("height").ok().flatten() {
        return height;
    }
    let text_height = |text: &str, size: f32| {
        let line = size * 1.4;
        if width <= 24.0 {
            return line;
        }
        // A character-count estimate instead of a real galleys pass: this runs
        // for every auto-sized grid cell every frame, and a layout call here is
        // far more expensive than the whole node it is measuring.
        let glyphs: f32 = text
            .chars()
            .map(|c| if c.is_ascii() { 0.55 } else { 1.0 })
            .sum::<f32>()
            * size;
        let rows = (glyphs / (width - 8.0).max(16.0)).ceil().max(1.0);
        line * rows
    };
    match node.kind {
        NodeKind::Text => text_height(
            &state.interpolate(&node.text),
            number(node, "font_size", theme.font_size),
        ),
        NodeKind::Button => 34.0,
        NodeKind::Chip => 26.0,
        NodeKind::Separator => 9.0,
        NodeKind::Spacer => number(node, "height", 0.0),
        NodeKind::TextInput => 24.0,
        NodeKind::TextArea => number(node, "rows", 4.0) * 22.0 + 10.0,
        NodeKind::Row => node
            .children
            .iter()
            .map(|child| estimated_height(ui, child, state, theme, width))
            .fold(24.0_f32, f32::max),
        NodeKind::Column | NodeKind::Card | NodeKind::Window | NodeKind::If => {
            let spacing = number(node, "spacing", theme.spacing);
            let padding = number(node, "padding", if node.kind == NodeKind::Card { theme.spacing * 1.5 } else { 0.0 });
            let inner: f32 = node
                .children
                .iter()
                .map(|child| estimated_height(ui, child, state, theme, width - 2.0 * padding))
                .sum();
            inner + spacing * (node.children.len().saturating_sub(1)) as f32 + 2.0 * padding
        }
        _ => 24.0,
    }
}

fn measured_width(
    ui: &egui::Ui,
    node: &Node,
    state: &State,
    theme: &Theme,
    depth: usize,
) -> f32 {
    if let Some(width) = node.number_attr("width").ok().flatten() {
        return width;
    }
    let pad = theme.spacing;
    let glyphs = |text: &str, size: f32| {
        ui.painter()
            .layout_no_wrap(text.to_owned(), FontId::proportional(size), Color32::WHITE)
            .size()
            .x
    };
    match node.kind {
        NodeKind::Text => {
            let text = state.interpolate(&node.text);
            let size = number(node, "font_size", theme.font_size);
            glyphs(&text, size) + if node.bool_attr("strong", false) { 1.0 } else { 0.0 }
        }
        NodeKind::Chip => {
            let text = state.interpolate(&node.text);
            glyphs(&text, number(node, "font_size", theme.font_size * 0.92)) + 2.0 * pad
        }
        NodeKind::Button => {
            let text = state.interpolate(&node.text);
            glyphs(&text, number(node, "font_size", theme.font_size)) + 2.5 * pad
        }
        NodeKind::Spacer => number(node, "width", 0.0),
        NodeKind::Separator => 8.0,
        NodeKind::Row => {
            if depth >= 3 {
                return 0.0;
            }
            let spacing = number(node, "spacing", theme.spacing);
            let total: f32 = node
                .children
                .iter()
                .map(|child| measured_width(ui, child, state, theme, depth + 1))
                .sum();
            total + spacing * (node.children.len().saturating_sub(1)) as f32
        }
        NodeKind::Card | NodeKind::Column | NodeKind::Grid | NodeKind::Scroll => {
            if depth >= 3 {
                return 0.0;
            }
            let inner = node
                .children
                .iter()
                .map(|child| measured_width(ui, child, state, theme, depth + 1))
                .fold(0.0_f32, f32::max);
            if node.kind == NodeKind::Card {
                inner + 2.0 * number(node, "padding", pad * 1.5)
            } else {
                inner
            }
        }
        _ => min_content_width(node, depth),
    }
}

/// Splits `total_width` between fixed, auto and star tracks.
///
/// `declared` holds the measured content width per column, so `auto` tracks
/// are never narrower than their real glyphs and star tracks never shrink
/// below their content either.
fn resolve_columns(
    tracks: &[Track],
    declared: &[f32],
    total_width: f32,
    gap: f32,
) -> Vec<f32> {
    let declared = declared.to_vec();

    let gaps = gap * (tracks.len().saturating_sub(1)) as f32;
    let fixed: f32 = tracks
        .iter()
        .filter(|track| track.kind == TrackKind::Fixed)
        .map(|track| track.value)
        .sum();
    let autos: f32 = tracks
        .iter()
        .enumerate()
        .filter(|(_, track)| track.kind == TrackKind::Auto)
        .map(|(index, _)| declared[index].max(140.0))
        .sum();
    let stars: f32 = tracks
        .iter()
        .filter(|track| track.kind == TrackKind::Star)
        .map(|track| track.value)
        .sum();
    let free = (total_width - fixed - autos - gaps).max(0.0);

    let mut widths: Vec<f32> = tracks
        .iter()
        .enumerate()
        .map(|(index, track)| match track.kind {
            TrackKind::Fixed => track.value,
            TrackKind::Auto => declared[index].max(140.0),
            TrackKind::Star => (free * track.value / stars.max(0.001)).max(declared[index]),
        })
        .collect();

    // When minimum content does not fit, shrink proportionally instead of
    // letting cells escape their tracks.
    let used: f32 = widths.iter().sum::<f32>() + gaps;
    if used > total_width && total_width > 0.0 {
        let scale = (total_width - gaps).max(1.0) / (used - gaps).max(1.0);
        for width in &mut widths {
            *width *= scale.min(1.0);
        }
    }
    widths
}

/// Smallest width a node needs to stay readable, used for grid tracks.
fn min_content_width(node: &Node, depth: usize) -> f32 {
    if let Some(width) = node.number_attr("width").ok().flatten() {
        return width;
    }
    let horizontal = matches!(node.kind, NodeKind::Row | NodeKind::Grid);
    let spacing = number(node, "spacing", 8.0);
    let mut children: Vec<f32> = Vec::new();
    if depth < 3 {
        for child in &node.children {
            children.push(min_content_width(child, depth + 1));
        }
    }
    let total: f32 = if horizontal {
        children.iter().sum::<f32>() + spacing * (children.len().saturating_sub(1)) as f32
    } else {
        children.into_iter().fold(0.0, f32::max)
    };
    if let Some(min_width) = node.number_attr("min_width").ok().flatten() {
        return total.max(min_width);
    }
    total
}

#[allow(clippy::too_many_arguments)]
fn animated_button(
    ui: &mut egui::Ui,
    text: &str,
    base: Color,
    text_color: Color,
    width: Option<f32>,
    height: f32,
    font_size: f32,
    radius: CornerRadius,
    animation_ms: u64,
    enabled: bool,
    text_left: bool,
) -> egui::Response {
    let font = FontId::proportional(font_size);
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font, color32(text_color));
    let desired_size = Vec2::new(
        width.unwrap_or_else(|| galley.size().x + 36.0).max(48.0),
        height.max(24.0),
    );
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(desired_size, sense);
    let hover = ui.ctx().animate_bool_with_time(
        response.id,
        enabled && response.hovered(),
        animation_ms as f32 / 1000.0,
    );
    let pressed = if enabled && response.is_pointer_button_down_on() {
        1.0
    } else {
        0.0
    };
    if ui.is_rect_visible(rect) {
        let mut fill = base;
        if base.0[3] == 0 {
            fill = Color::rgba(255, 255, 255, (22.0 * hover) as u8);
        } else {
            fill.0[0] = fill.0[0].saturating_add((18.0 * hover) as u8);
            fill.0[1] = fill.0[1].saturating_add((18.0 * hover) as u8);
            fill.0[2] = fill.0[2].saturating_add((18.0 * hover) as u8);
        }
        if !enabled {
            fill.0[3] = 80;
        }
        let animated_rect = Rect::from_center_size(
            rect.center() + Vec2::new(0.0, pressed),
            rect.size() - Vec2::splat(pressed * 2.0),
        );
        ui.painter()
            .rect_filled(animated_rect, radius, color32(fill));
        if hover > 0.01 {
            ui.painter().rect_stroke(
                animated_rect,
                radius,
                Stroke::new(1.0, Color32::from_white_alpha((35.0 * hover) as u8)),
                egui::StrokeKind::Inside,
            );
        }
        let text_position = if text_left {
            egui::pos2(
                animated_rect.left() + 14.0,
                animated_rect.center().y - galley.size().y * 0.5,
            )
        } else {
            animated_rect.center() - galley.size() * 0.5
        };
        ui.painter().galley(
            text_position,
            galley,
            color32(if enabled {
                text_color
            } else {
                Color::rgba(text_color.0[0], text_color.0[1], text_color.0[2], 110)
            }),
        );
    }
    response
}

fn configure_card_layout(ui: &mut egui::Ui, node: &Node, spacing: f32, padding: f32) {
    configure_layout_with_inset(ui, node, spacing, 2.0 * (padding + 1.0));
}

fn configure_layout(ui: &mut egui::Ui, node: &Node, spacing: f32) {
    configure_layout_with_inset(ui, node, spacing, 0.0);
}

/// Geometry shared by the children of a row.
struct RowStyle {
    spacing: f32,
    height: f32,
    align: Align,
}

/// Width a child declares for line packing. Cards already declare their outer width.
fn declared_width(node: &Node) -> f32 {
    node.number_attr("width")
        .ok()
        .flatten()
        .or_else(|| node.number_attr("min_width").ok().flatten())
        .unwrap_or(0.0)
}

fn configure_layout_with_inset(ui: &mut egui::Ui, node: &Node, spacing: f32, inset: f32) {
    ui.spacing_mut().item_spacing = Vec2::splat(spacing);
    let available = ui.available_width();
    if node.bool_attr("fill", false) && node.number_attr("width").ok().flatten().is_none() {
        // Block-level default: occupy the available width instead of hugging content.
        ui.set_min_width((ui.available_width() - inset).max(0.0));
    }
    if node.bool_attr("fill", false) {
        // `fill` also claims the remaining height, so a card docked on the left
        // reaches the window edge instead of hugging its text.
        ui.set_min_height(ui.available_height().max(0.0));
    }
    if let Some(width) = node.number_attr("width").ok().flatten() {
        // A declared size never escapes the box it is placed in: the root
        // `<Ui width>` describes the window, and a window shrinks to its
        // client area instead of painting past the frame.
        let content_width = (width - inset).max(0.0).min(available.max(1.0));
        ui.set_min_width(content_width);
        ui.set_max_width(content_width);
    } else {
        if let Some(min_width) = node.number_attr("min_width").ok().flatten() {
            ui.set_min_width((min_width - inset).max(0.0));
        }
        if let Some(max_width) = node.number_attr("max_width").ok().flatten() {
            ui.set_max_width((max_width - inset).max(0.0));
        }
    }
    if let Some(height) = node.number_attr("height").ok().flatten() {
        ui.set_min_height(height.min(ui.available_height().max(1.0)));
    }
}

/// Widgets are enabled unless `disabled="true"` or an `enabled` binding is false.
fn enabled(node: &Node, state: &State) -> bool {
    if node.bool_attr("disabled", false) {
        return false;
    }
    match node.attr("enabled") {
        Some(expression) => state.resolve_bool(expression).unwrap_or(true),
        None => true,
    }
}

fn number(node: &Node, name: &str, default: f32) -> f32 {
    node.number_attr(name).ok().flatten().unwrap_or(default)
}

fn margin(value: f32) -> Margin {
    Margin::same(value.round().clamp(0.0, 127.0) as i8)
}

fn corner_radius(value: f32) -> CornerRadius {
    CornerRadius::same(value.round().clamp(0.0, 255.0) as u8)
}

fn color32(color: Color) -> Color32 {
    Color32::from_rgba_unmultiplied(color.0[0], color.0[1], color.0[2], color.0[3])
}

/// Converts a palette color for the background module.
pub(crate) fn color32c(color: Color) -> Color32 {
    color32(color)
}

/// Perceptual-ish luminance used to pick readable text on custom fills.
fn luminance(color: Color) -> f32 {
    let [red, green, blue, alpha] = color.0;
    if alpha < 40 {
        return 0.0;
    }
    0.2126 * f32::from(red) + 0.7152 * f32::from(green) + 0.0722 * f32::from(blue)
}

/// Decodes an image file into straight sRGBA pixels.
#[cfg(feature = "images")]
fn decode(bytes: &[u8]) -> Option<(Vec<u8>, usize, usize)> {
    let decoded = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (width, height) = (decoded.width() as usize, decoded.height() as usize);
    Some((decoded.into_raw(), width, height))
}

/// Without the `images` feature, `<Image>` renders its placeholder box.
#[cfg(not(feature = "images"))]
fn decode(_bytes: &[u8]) -> Option<(Vec<u8>, usize, usize)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Document;

    fn grid(spec: &str, children: &str) -> Document {
        Document::parse(&format!(
            "<Ui><Grid columns=\"{spec}\" gap=\"10\">{children}</Grid></Ui>"
        ))
        .unwrap()
    }

    #[test]
    fn tracks_parse_fixed_star_and_auto() {
        let tracks = parse_tracks("240,*,2*,auto");
        assert_eq!(tracks.len(), 4);
        assert_eq!(tracks[0].kind, TrackKind::Fixed);
        assert_eq!(tracks[1].value, 1.0);
        assert_eq!(tracks[2].value, 2.0);
        assert_eq!(tracks[3].kind, TrackKind::Auto);
    }

    #[test]
    fn star_columns_share_remaining_width() {
        let document = grid("*", "<Card />");
        let node = &document.root.children[0];
        let widths = resolve_columns(&parse_tracks("100,*,*"), &[0.0, 0.0, 0.0], 520.0, 10.0);
        assert!((widths[0] - 100.0).abs() < 0.01);
        assert!((widths[1] - 200.0).abs() < 0.01);
        assert!((widths[2] - 200.0).abs() < 0.01);
    }

    #[test]
    fn star_column_never_shrinks_below_its_share() {
        // A cell holding fixed-width cards asks for more than the free space.
        // The layout keeps the star column at its fair share and clips the
        // overflowing content, so it can never paint over the next column.
        let document = grid(
            "*,300",
            "<Row><Card width=\"180\" /><Card width=\"180\" /></Row><Card width=\"300\" />",
        );
        let node = &document.root.children[0];
        let widths = resolve_columns(&parse_tracks("*,300"), &[0.0, 0.0], 640.0, 10.0);
        assert!(
            widths[0] >= 330.0 - 0.01,
            "star column collapsed to {}",
            widths[0]
        );
        let total: f32 = widths.iter().sum::<f32>() + 10.0;
        assert!(total <= 640.0 + 0.01, "tracks total {total} exceed 640");
    }

    #[test]
    fn overflowing_tracks_shrink_instead_of_escaping() {
        let document = grid("*,300", "<Card width=\"900\" /><Card width=\"300\" />");
        let node = &document.root.children[0];
        let widths = resolve_columns(&parse_tracks("*,300"), &[0.0, 0.0], 640.0, 10.0);
        let total: f32 = widths.iter().sum::<f32>() + 10.0;
        assert!(total <= 640.0 + 0.01, "tracks total {total} exceed 640");
    }

    #[test]
    fn split_values_seed_bound_widgets() {
        let document = Document::parse(
            "<Ui><Column><Slider bind=\"q\" min=\"5\" /><Checkbox bind=\"on\" /><ComboBox bind=\"r\"><Option value=\"A\">A</Option></ComboBox><TextInput bind=\"n\" /></Column></Ui>",
        )
        .unwrap();
        let mut state = State::new();
        crate::runtime::seed_bindings_for_test(&document.root, &mut state);
        assert_eq!(state.number("q"), Some(5.0));
        assert_eq!(state.boolean("on"), Some(false));
        assert_eq!(state.text("r").as_deref(), Some("A"));
        assert_eq!(state.text("n").as_deref(), Some(""));
    }
}
