//! Plugin seats and a custom widget, registered from Rust at launch.
//!
//! Run with: `cargo run --example plugins`
//!
//! The XML never names a Rust type: it only asks for seats (`<Slot name="kpi-1">`)
//! and a widget (`<Custom widget="gauge">`). Which code fills them is decided at
//! runtime, and the window buttons mount/unmount the plugin to prove it.

#![allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]

use bettterrsui::egui::{self, Color32, CornerRadius, FontId, Stroke, Vec2};
use bettterrsui::plugin::{Plugin, RenderFn, WidgetContext};
use bettterrsui::{State, Theme};

fn color(color: bettterrsui::Color) -> Color32 {
    Color32::from_rgba_unmultiplied(color.0[0], color.0[1], color.0[2], color.0[3])
}

fn card(ui: &mut egui::Ui, theme: &Theme, label: &str, value: &str, tone: Color32) {
    egui::Frame::new()
        .fill(color(theme.elevated))
        .stroke(Stroke::new(1.0, color(theme.border)))
        .corner_radius(CornerRadius::same(16))
        .inner_margin(egui::Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                egui::RichText::new(label)
                    .size(12.0)
                    .color(color(theme.muted)),
            );
            ui.add_space(6.0);
            ui.label(egui::RichText::new(value).size(28.0).strong().color(tone));
        });
}

fn revenue(context: &mut WidgetContext<'_>) -> Option<bettterrsui::Event> {
    let clicks = context
        .state
        .get("clicks")
        .and_then(bettterrsui::Value::as_number)
        .unwrap_or(0.0);
    card(
        context.ui,
        context.theme,
        "REVENUE",
        &format!("¥{:.1}k", 128.4 + clicks * 0.6),
        color(context.theme.success),
    );
    None
}

fn latency(context: &mut WidgetContext<'_>) -> Option<bettterrsui::Event> {
    card(
        context.ui,
        context.theme,
        "P95 LATENCY",
        "38 ms",
        color(context.theme.text),
    );
    None
}

fn uptime(context: &mut WidgetContext<'_>) -> Option<bettterrsui::Event> {
    let uptime = context
        .state
        .get("uptime")
        .and_then(bettterrsui::Value::as_number)
        .unwrap_or(99.2);
    card(
        context.ui,
        context.theme,
        "UPTIME",
        &format!("{uptime:.2}%"),
        color(context.theme.accent),
    );
    None
}

fn rail(context: &mut WidgetContext<'_>) -> Option<bettterrsui::Event> {
    let clicks = context
        .state
        .get("clicks")
        .and_then(bettterrsui::Value::as_number)
        .unwrap_or(0.0);
    context.ui.label(
        egui::RichText::new(format!("kpi plugin · pinged {clicks:.0} times"))
            .size(13.0)
            .color(color(context.theme.text)),
    );
    context.ui.label(
        egui::RichText::new("registered at runtime, no XML change needed")
            .size(12.0)
            .color(color(context.theme.muted)),
    );
    None
}

fn gauge(context: &mut WidgetContext<'_>) -> Option<bettterrsui::Event> {
    let load = context
        .state
        .get("load")
        .and_then(bettterrsui::Value::as_number)
        .unwrap_or(0.0)
        .clamp(0.0, 100.0) as f32;
    let height = context
        .node
        .attr("height")
        .and_then(|value| value.parse::<f32>().ok())
        .unwrap_or(180.0);
    let width = context.ui.available_width().min(260.0);
    let (rect, _) = context
        .ui
        .allocate_exact_size(Vec2::new(width, height), egui::Sense::hover());
    let radius = (rect.width().min(rect.height()) * 0.42).max(20.0);
    let center = rect.center_bottom() - Vec2::new(0.0, 8.0);

    let painter = context.ui.painter();
    let arc = |fraction: f32| -> Vec<egui::Pos2> {
        let steps = 64;
        (0..=steps)
            .map(|step| {
                let angle = std::f32::consts::PI
                    + std::f32::consts::PI * fraction * (step as f32 / steps as f32);
                center + Vec2::new(angle.cos(), angle.sin()) * radius
            })
            .collect()
    };
    // Only the upper half is drawn, so the gauge never paints over the card
    // edge the way a full circle stroke would.
    painter.add(egui::Shape::line(
        arc(1.0),
        Stroke::new(14.0, color(context.theme.surface)),
    ));
    painter.add(egui::Shape::line(
        arc(load / 100.0),
        Stroke::new(14.0, color(context.theme.accent)),
    ));
    painter.text(
        center - Vec2::new(0.0, 10.0),
        egui::Align2::CENTER_CENTER,
        format!("{load:.0}%"),
        FontId::proportional(30.0),
        color(context.theme.text),
    );
    None
}

/// Three seat contributions plus one custom widget.
struct KpiPlugin;

impl Plugin for KpiPlugin {
    fn name(&self) -> &'static str {
        "kpi"
    }

    fn slots(&self) -> Vec<(&'static str, RenderFn)> {
        vec![
            ("kpi-1", revenue as RenderFn),
            ("kpi-2", latency as RenderFn),
            ("kpi-3", uptime as RenderFn),
            ("rail", rail as RenderFn),
        ]
    }

    fn widgets(&self) -> Vec<(&'static str, RenderFn)> {
        vec![("gauge", gauge as RenderFn)]
    }
}

fn main() -> bettterrsui::Result<()> {
    let mut state = State::new();
    state.set("clicks", 0.0);
    state.set("load", 64.0);
    state.set("uptime", 99.2);

    bettterrsui::AppBuilder::from_file("examples/plugins.xml")?
        .with_title("bettterrsui · Plugin seats")
        .with_initial_state(state)
        .plugin(KpiPlugin)
        .on_event(|_state, event| {
            println!("event: {} ({:?})", event.action, event.kind);
        })
        .launch()
}
