//! Automatic high-contrast text: every glyph gets a thin outline in the
//! inverse of its own color, so text stays readable on top of videos, photos
//! and blurred desktops without touching a single widget.
//!
//! The pass runs once per frame after the UI has been drawn: it walks the
//! shapes of the central panel and every visible floating layer (menus,
//! dialogs, tooltips), and wraps each [`egui::Shape::Text`] in a small vector
//! that paints outline copies first and the original glyphs on top. Because it
//! works on shapes, it covers built-in egui widgets (text fields, sliders,
//! menus) as well as custom plugins.
//!
//! Outline color rule: light text gets a dark halo and dark text gets a light
//! halo. That is what keeps both palettes legible on arbitrary backgrounds.

use crate::theme::Contrast;
use eframe::egui::layers::ShapeIdx;
use eframe::egui::{self, Color32, LayerId, Pos2, Shape, Stroke, Vec2};

/// Applies the contrast pass to `central` and to every visible floating layer.
///
/// Returns the number of text shapes that received an outline.
pub fn apply(ctx: &egui::Context, central: LayerId, contrast: Contrast) -> usize {
    if !contrast.enabled() {
        return 0;
    }
    let radius = contrast.radius();
    let strong = matches!(contrast, Contrast::Strong);
    let mut layers: Vec<LayerId> = ctx.memory(|memory| {
        memory
            .areas()
            .visible_layer_ids()
            .into_iter()
            .collect()
    });
    layers.push(central);
    let mut unique: Vec<LayerId> = Vec::with_capacity(layers.len());
    for layer in layers {
        if !unique.contains(&layer) {
            unique.push(layer);
        }
    }
    let layers = unique;

    let mut outlined = 0usize;
    for layer in layers {
        let candidates: Vec<ShapeIdx> = ctx.graphics(|graphics| {
            graphics.get(layer).map_or_else(Vec::new, |list| {
                list.all_entries()
                    .enumerate()
                    .filter(|(_, clipped)| contains_text(&clipped.shape))
                    .map(|(index, _)| ShapeIdx(index))
                    .collect()
            })
        });
        if candidates.is_empty() {
            continue;
        }
        ctx.graphics_mut(|graphics| {
            if let Some(list) = graphics.get_mut(layer) {
                for index in candidates {
                    list.mutate_shape(index, |clipped| {
                        let original = std::mem::replace(&mut clipped.shape, Shape::Noop);
                        outlined += count_text(&original);
                        clipped.shape = outline_shape(original, radius, strong);
                    });
                }
            }
        });
    }
    outlined
}

fn contains_text(shape: &Shape) -> bool {
    match shape {
        Shape::Text(_) => true,
        Shape::Vec(shapes) => shapes.iter().any(contains_text),
        _ => false,
    }
}

fn count_text(shape: &Shape) -> usize {
    match shape {
        Shape::Text(_) => 1,
        Shape::Vec(shapes) => shapes.iter().map(count_text).sum(),
        _ => 0,
    }
}

/// Rewrites one shape, adding outline copies before every text shape.
fn outline_shape(shape: Shape, radius: f32, strong: bool) -> Shape {
    match shape {
        Shape::Vec(items) => Shape::Vec(
            items
                .into_iter()
                .flat_map(|item| expand(item, radius, strong))
                .collect(),
        ),
        other => Shape::Vec(expand(other, radius, strong)),
    }
}

fn expand(shape: Shape, radius: f32, strong: bool) -> Vec<Shape> {
    match shape {
        Shape::Text(text) => {
            let effective = text
                .override_text_color
                .or_else(|| {
                    text.galley
                        .job
                        .sections
                        .first()
                        .map(|section| section.format.color)
                })
                .unwrap_or(text.fallback_color);
            // Fully transparent text (spacers, hidden hints) needs no halo.
            if effective.a() < 24 {
                return vec![Shape::Text(text)];
            }
            let halo = halo_color(effective, strong);
            // Eight directions for `strong`, four for `auto`. Diagonal copies
            // use a softer alpha so the corner does not look chunky.
            let r = radius;
            let diagonal = r * 0.72;
            let mut offsets: Vec<(f32, f32, u8)> = vec![
                (r, 0.0, 255),
                (-r, 0.0, 255),
                (0.0, r, 255),
                (0.0, -r, 255),
            ];
            if strong {
                offsets.extend_from_slice(&[
                    (diagonal, diagonal, 170),
                    (diagonal, -diagonal, 170),
                    (-diagonal, diagonal, 170),
                    (-diagonal, -diagonal, 170),
                ]);
            }
            let mut out = Vec::with_capacity(offsets.len() + 1);
            for (dx, dy, weight) in offsets {
                let mut copy = text.clone();
                copy.pos = Pos2::new(text.pos.x + dx, text.pos.y + dy);
                copy.override_text_color = Some(Color32::from_rgba_unmultiplied(
                    halo.r(),
                    halo.g(),
                    halo.b(),
                    ((u16::from(halo.a()) * u16::from(weight)) / 255) as u8,
                ));
                copy.underline = Stroke::NONE;
                out.push(Shape::Text(copy));
            }
            out.push(Shape::Text(text));
            out
        }
        Shape::Vec(items) => items
            .into_iter()
            .flat_map(|item| expand(item, radius, strong))
            .collect(),
        other => vec![other],
    }
}

/// The inverse-luminance halo color for a given text color.
fn halo_color(text: Color32, strong: bool) -> Color32 {
    let luminance =
        0.2126 * f32::from(text.r()) + 0.7152 * f32::from(text.g()) + 0.0722 * f32::from(text.b());
    let alpha = if strong { 210 } else { 150 };
    let scaled = ((u16::from(text.a()) * u16::from(alpha)) / 255) as u8;
    if luminance > 128.0 {
        Color32::from_rgba_unmultiplied(6, 8, 12, scaled.max(alpha / 2))
    } else {
        Color32::from_rgba_unmultiplied(250, 251, 255, scaled.max(alpha / 2))
    }
}

/// Applies an affine transform to every vertex of a mesh and paints it back.
/// Shared by the warp animation engine.
pub(crate) fn warp_mesh(
    mesh: &egui::Mesh,
    transform: impl Fn(Pos2) -> Pos2,
    alpha: f32,
) -> egui::Mesh {
    let mut out = mesh.clone();
    for vertex in &mut out.vertices {
        vertex.pos = transform(vertex.pos);
        if alpha < 0.999 {
            let a = (f32::from(vertex.color.a()) * alpha).round() as u8;
            vertex.color = Color32::from_rgba_unmultiplied(
                vertex.color.r(),
                vertex.color.g(),
                vertex.color.b(),
                a,
            );
        }
    }
    out
}

/// Unused import guard so `Vec2` stays referenced if the file changes shape.
#[allow(dead_code)]
fn _vector_len(v: Vec2) -> f32 {
    v.x + v.y
}