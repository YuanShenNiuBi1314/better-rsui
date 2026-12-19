//! Plugin registry: the Electron-style "register into a named seat" mechanism.
//!
//! Two extension points exist:
//!
//! * `<Slot name="sidebar" />` — a named seat. Any number of plugins can
//!   contribute to it; contributions render in registration order, and XML
//!   children act as the fallback when nobody registered.
//! * `<Custom widget="gauge" />` — a named widget. Exactly one implementation
//!   per name; `<Custom>` is how a plugin supplies a whole control.
//!
//! Registration is dynamic: plugins can be installed or removed while the app
//! runs (for example from a settings page), and the next frame reflects it.
//!
//! Contributions are `fn` pointers by design. That keeps the registry
//! `Send + Sync`, makes registration idempotent, and forces plugin state into
//! the same reactive [`State`] the document uses — so a plugin's data is
//! bindable from XML like anything else.

use crate::{Event, Node, State, Theme};
use eframe::egui;
use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

/// Everything a plugin needs to draw one widget.
pub struct WidgetContext<'a> {
    /// Host UI; allocate space and paint here.
    pub ui: &'a mut egui::Ui,
    /// The `<Slot>` or `<Custom>` node that triggered this call.
    pub node: &'a Node,
    /// Reactive application state.
    pub state: &'a mut State,
    /// Active visual tokens.
    pub theme: &'a Theme,
}

/// Signature of a slot contribution or custom widget.
pub type RenderFn = fn(&mut WidgetContext<'_>) -> Option<Event>;

/// One plugin's contribution to a named seat.
#[derive(Clone)]
pub struct Contribution {
    /// Name of the plugin that registered it.
    pub owner: String,
    /// Drawing function.
    pub render: RenderFn,
}

/// A named widget implementation.
#[derive(Clone)]
pub struct WidgetSpec {
    /// Name of the plugin that registered it.
    pub owner: String,
    /// Drawing function.
    pub render: RenderFn,
}

/// A plugin: a named bundle of seat contributions and custom widgets.
pub trait Plugin {
    /// Unique plugin name; also used for removal.
    fn name(&self) -> &str;

    /// Seats this plugin fills, as `(slot_name, render_fn)` pairs.
    fn slots(&self) -> Vec<(&'static str, RenderFn)> {
        Vec::new()
    }

    /// Custom widgets this plugin provides, as `(widget_name, render_fn)` pairs.
    fn widgets(&self) -> Vec<(&'static str, RenderFn)> {
        Vec::new()
    }
}

/// Registry of seats and custom widgets.
#[derive(Default)]
pub struct Registry {
    slots: BTreeMap<String, Vec<Contribution>>,
    widgets: BTreeMap<String, WidgetSpec>,
}

impl Registry {
    /// Creates an empty registry.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Installs a plugin, replacing any previous registration under its name.
    pub fn install<P: Plugin + ?Sized>(&mut self, plugin: &P) -> &mut Self {
        let owner = plugin.name().to_owned();
        self.unregister(&owner);
        for (slot, render) in plugin.slots() {
            self.slots
                .entry(slot.to_owned())
                .or_default()
                .push(Contribution {
                    owner: owner.clone(),
                    render,
                });
        }
        for (widget, render) in plugin.widgets() {
            self.widgets.insert(
                widget.to_owned(),
                WidgetSpec {
                    owner: owner.clone(),
                    render,
                },
            );
        }
        self
    }

    /// Removes every contribution owned by `owner`. Returns whether anything was removed.
    pub fn unregister(&mut self, owner: &str) -> bool {
        let mut removed = false;
        for contributions in self.slots.values_mut() {
            let before = contributions.len();
            contributions.retain(|contribution| contribution.owner != owner);
            removed |= contributions.len() != before;
        }
        self.slots
            .retain(|_, contributions| !contributions.is_empty());
        let widgets_before = self.widgets.len();
        self.widgets.retain(|_, spec| spec.owner != owner);
        removed || self.widgets.len() != widgets_before
    }

    /// Adds a single contribution without going through a plugin struct.
    pub fn contribute(&mut self, slot: &str, owner: &str, render: RenderFn) -> &mut Self {
        self.slots
            .entry(slot.to_owned())
            .or_default()
            .push(Contribution {
                owner: owner.to_owned(),
                render,
            });
        self
    }

    /// Registers a single custom widget.
    pub fn register_widget(&mut self, widget: &str, owner: &str, render: RenderFn) -> &mut Self {
        self.widgets.insert(
            widget.to_owned(),
            WidgetSpec {
                owner: owner.to_owned(),
                render,
            },
        );
        self
    }

    /// Whether `owner` currently has at least one contribution installed.
    #[must_use]
    pub fn is_registered(&self, owner: &str) -> bool {
        self.slots
            .values()
            .flatten()
            .any(|contribution| contribution.owner == owner)
            || self.widgets.values().any(|spec| spec.owner == owner)
    }

    /// Contributions registered for a seat, in registration order.
    #[must_use]
    pub fn slot(&self, name: &str) -> &[Contribution] {
        self.slots.get(name).map_or(&[], Vec::as_slice)
    }

    /// Looks up a custom widget.
    #[must_use]
    pub fn widget(&self, name: &str) -> Option<&WidgetSpec> {
        self.widgets.get(name)
    }

    /// Every seat name, whether or not it has contributions.
    #[must_use]
    pub fn seat_names(&self) -> Vec<&str> {
        self.slots.keys().map(String::as_str).collect()
    }

    /// Distinct plugin/owner names currently registered.
    #[must_use]
    pub fn plugin_names(&self) -> Vec<&str> {
        let mut names: Vec<&str> = self
            .slots
            .values()
            .flatten()
            .map(|contribution| contribution.owner.as_str())
            .chain(self.widgets.values().map(|spec| spec.owner.as_str()))
            .collect();
        names.sort_unstable();
        names.dedup();
        names
    }

    /// Number of contributions across every seat plus custom widgets.
    #[must_use]
    pub fn len(&self) -> usize {
        self.slots.values().map(Vec::len).sum::<usize>() + self.widgets.len()
    }

    /// Whether nothing is registered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl std::fmt::Debug for Registry {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Registry")
            .field(
                "slots",
                &self
                    .slots
                    .iter()
                    .map(|(name, contributions)| (name.as_str(), contributions.len()))
                    .collect::<Vec<_>>(),
            )
            .field("widgets", &self.widgets.keys().collect::<Vec<_>>())
            .finish()
    }
}

/// Shared, thread-safe registry handle used by both runtime and renderer.
pub type SharedRegistry = Arc<RwLock<Registry>>;

/// Creates an empty shared registry.
#[must_use]
pub fn shared() -> SharedRegistry {
    Arc::new(RwLock::new(Registry::default()))
}

/// Draws the placeholder shown when a seat has no contributions and no fallback.
pub(crate) fn draw_empty_seat(ui: &mut egui::Ui, name: &str, theme: &Theme) {
    let width = ui.available_width().clamp(140.0, 320.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 56.0), egui::Sense::hover());
    let muted = theme.muted.0;
    ui.painter().rect_filled(
        rect,
        egui::CornerRadius::same(10),
        egui::Color32::from_rgba_unmultiplied(255, 255, 255, 10),
    );
    ui.painter().rect_stroke(
        rect,
        egui::CornerRadius::same(10),
        egui::Stroke::new(
            1.0,
            egui::Color32::from_rgba_unmultiplied(255, 255, 255, 26),
        ),
        egui::StrokeKind::Inside,
    );
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        format!("empty seat: {name}"),
        egui::FontId::proportional(12.0),
        egui::Color32::from_rgba_unmultiplied(muted[0], muted[1], muted[2], 170),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noop(_context: &mut WidgetContext<'_>) -> Option<Event> {
        None
    }

    struct Seats(&'static str);

    impl Plugin for Seats {
        fn name(&self) -> &str {
            self.0
        }

        fn slots(&self) -> Vec<(&'static str, RenderFn)> {
            vec![("sidebar", noop), ("header", noop)]
        }

        fn widgets(&self) -> Vec<(&'static str, RenderFn)> {
            vec![("gauge", noop)]
        }
    }

    #[test]
    fn install_registers_seats_and_widgets() {
        let mut registry = Registry::new();
        registry.install(&Seats("charts"));
        assert_eq!(registry.slot("sidebar").len(), 1);
        assert_eq!(registry.slot("header").len(), 1);
        assert!(registry.widget("gauge").is_some());
        assert_eq!(registry.plugin_names(), vec!["charts"]);
        assert_eq!(registry.len(), 3);
    }

    #[test]
    fn reinstalling_the_same_plugin_does_not_duplicate() {
        let mut registry = Registry::new();
        registry.install(&Seats("charts"));
        registry.install(&Seats("charts"));
        assert_eq!(registry.slot("sidebar").len(), 1);
        assert_eq!(registry.len(), 3);
    }

    #[test]
    fn multiple_plugins_share_a_seat_in_order() {
        let mut registry = Registry::new();
        registry.install(&Seats("first"));
        registry.install(&Seats("second"));
        let owners: Vec<&str> = registry
            .slot("sidebar")
            .iter()
            .map(|contribution| contribution.owner.as_str())
            .collect();
        assert_eq!(owners, vec!["first", "second"]);
    }

    #[test]
    fn unregister_removes_every_contribution() {
        let mut registry = Registry::new();
        registry.install(&Seats("charts"));
        assert!(registry.unregister("charts"));
        assert!(registry.is_empty());
        assert!(!registry.unregister("charts"));
    }
}
