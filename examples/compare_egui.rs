//! The same screen, hand-written with plain egui.
//!
//! Run it next to `better-rsui run examples/flow.xml` to compare how much
//! imperative layout and styling code the declarative version replaces.
//!
//! ```text
//! cargo run --example compare_egui -- 1180x760
//! cargo run --example compare_egui -- 700x760
//! cargo run --example compare_egui -- 700x760 --naive
//! ```
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

use better_rsui::{eframe, egui};

const CARDS: [(&str, &str, &str, f32); 6] = [
    ("LAYOUT", "Flow", "No absolute coordinates anywhere.", 100.0),
    (
        "OVERLAP",
        "Impossible",
        "Every card advances the cursor.",
        96.0,
    ),
    ("RESIZE", "Reflow", "4 cards, then 3, then 2.", 88.0),
    ("CORNERS", "Soft", "18 px radius, no hard frame.", 80.0),
    ("STATE", "12", "Bound to a plain Rust value.", 68.0),
    ("THEME", "Tokens", "One palette for every widget.", 72.0),
];

const CARD_WIDTH: f32 = 258.0;
const CARD_GAP: f32 = 18.0;
const PADDING: f32 = 20.0;

struct Compare {
    count: f64,
    /// Plain `horizontal`, the first thing most code does: no wrapping at all.
    naive: bool,
}

impl eframe::App for Compare {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(egui::Color32::from_rgb(12, 15, 23))
                    .inner_margin(egui::Margin::same(26)),
            )
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = egui::vec2(18.0, 18.0);

                // Header. Without a wrapping layout the button keeps its own
                // row; keeping it inline needs manual width math.
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 6.0;
                        ui.label(
                            egui::RichText::new("Flow layout, hand-written.")
                                .size(30.0)
                                .strong()
                                .color(egui::Color32::from_rgb(237, 241, 248)),
                        );
                        ui.label(
                            egui::RichText::new(
                                "The same six cards, built without a declarative layer.",
                            )
                            .size(14.0)
                            .color(egui::Color32::from_rgb(145, 157, 177)),
                        );
                    });
                    ui.add_space(24.0);
                    let _ = ui.add_sized(
                        [110.0, 44.0],
                        egui::Button::new(
                            egui::RichText::new("Publish").color(egui::Color32::WHITE),
                        )
                        .fill(egui::Color32::from_rgb(113, 102, 255))
                        .corner_radius(22),
                    );
                });

                ui.separator();
                ui.label(
                    egui::RichText::new("RESPONSIVE GRID")
                        .size(12.0)
                        .color(egui::Color32::from_rgb(145, 157, 177)),
                );

                // egui has no flex-wrap for `horizontal`. To emulate the XML
                // version this loop has to compute how many cards fit, and the
                // decision is repeated on every frame.
                let available = ui.available_width();
                let per_row = (((available + CARD_GAP) / (CARD_WIDTH + CARD_GAP)).floor() as usize)
                    .clamp(1, CARDS.len());

                if self.naive {
                    // Everything on one line: the tail simply runs off the panel.
                    ui.horizontal(|ui| {
                        for (label, value, caption, progress) in CARDS {
                            card(ui, label, value, caption, progress);
                        }
                    });
                } else {
                    for chunk in CARDS.chunks(per_row) {
                        ui.horizontal(|ui| {
                            for (label, value, caption, progress) in chunk {
                                card(ui, label, value, caption, *progress);
                            }
                        });
                    }
                }

                ui.add_space(2.0);
                egui::Frame::new()
                    .fill(egui::Color32::from_rgb(25, 31, 45))
                    .corner_radius(16)
                    .inner_margin(egui::Margin::same(20))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new("Try resizing the window:")
                                    .size(13.0)
                                    .color(egui::Color32::from_rgb(145, 157, 177)),
                            );
                            ui.label(
                                egui::RichText::new("cards reflow, nothing is clipped")
                                    .size(13.0)
                                    .color(egui::Color32::from_rgb(53, 207, 153)),
                            );
                            if ui
                                .add(
                                    egui::Button::new("Add frame")
                                        .frame(false)
                                        .corner_radius(17),
                                )
                                .clicked()
                            {
                                self.count += 1.0;
                            }
                            let _ = ui.add_sized(
                                [80.0, 34.0],
                                egui::Button::new("Reset").corner_radius(17),
                            );
                        });
                    });
            });
    }
}

fn card(ui: &mut egui::Ui, label: &str, value: &str, caption: &str, progress: f32) {
    let inner_width = CARD_WIDTH - 2.0 * PADDING;
    egui::Frame::new()
        .fill(egui::Color32::from_rgb(25, 31, 45))
        .corner_radius(18)
        .inner_margin(egui::Margin::same(PADDING as i8))
        .shadow(egui::epaint::Shadow {
            offset: [0, 5],
            blur: 18,
            spread: 0,
            color: egui::Color32::from_black_alpha(24),
        })
        .show(ui, |ui| {
            // The frame inherits the horizontal layout of the row above, so the
            // card body has to switch back to a vertical layout by hand.
            ui.vertical(|ui| {
                ui.set_min_width(inner_width);
                ui.set_max_width(inner_width);
                ui.spacing_mut().item_spacing.y = 8.0;
                ui.label(
                    egui::RichText::new(label)
                        .size(12.0)
                        .color(egui::Color32::from_rgb(145, 157, 177)),
                );
                ui.label(
                    egui::RichText::new(value)
                        .size(26.0)
                        .strong()
                        .color(egui::Color32::from_rgb(237, 241, 248)),
                );
                ui.label(
                    egui::RichText::new(caption)
                        .size(13.0)
                        .color(egui::Color32::from_rgb(145, 157, 177)),
                );
                ui.add(
                    egui::ProgressBar::new(progress / 100.0)
                        .desired_width(inner_width)
                        .desired_height(8.0)
                        .corner_radius(4),
                );
            });
        });
}

fn main() -> eframe::Result {
    let naive = std::env::args().any(|value| value == "--naive");
    let size = std::env::args()
        .find(|value| value.contains('x'))
        .and_then(|value| {
            let (width, height) = value.split_once('x')?;
            Some((
                width.trim().parse::<f32>().ok()?,
                height.trim().parse::<f32>().ok()?,
            ))
        })
        .unwrap_or((1180.0, 760.0));

    let title = if naive {
        "Plain egui · naive horizontal"
    } else {
        "Plain egui · manual chunking"
    };
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        viewport: egui::ViewportBuilder::default().with_inner_size([size.0, size.1]),
        ..Default::default()
    };
    eframe::run_native(
        title,
        options,
        Box::new(move |cc| {
            cc.egui_ctx.set_visuals(egui::Visuals::dark());
            Ok(Box::new(Compare { count: 12.0, naive }))
        }),
    )
}
