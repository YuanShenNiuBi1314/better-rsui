//! Procedural animated backgrounds for the self-written engine.
//!
//! Three built-in variants cycled by the `bg:next` action:
//!   0 `aurora` – drifting soft glow blobs over a deep gradient (dark/light aware)
//!   1 `plain`  – flat theme colour
//!   2 `dusk`   – warm two-tone glow
#![allow(unsafe_code)]

use crate::engine::painter::Painter;

fn rgba(r: u8, g: u8, b: u8, a: f32) -> [f32; 4] {
    [
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b) / 255.0,
        a,
    ]
}

/// Clear/background colour for the variant (used for the wgpu clear value).
pub fn clear_color(variant: u8, dark: bool) -> [f64; 4] {
    let c = match (variant, dark) {
        (1, true) => rgba(11, 15, 26, 1.0),
        (1, false) => rgba(238, 242, 251, 1.0),
        (2, true) => rgba(26, 16, 22, 1.0),
        (2, false) => rgba(251, 240, 230, 1.0),
        (_, true) => rgba(10, 14, 24, 1.0),
        (_, false) => rgba(238, 242, 251, 1.0),
    };
    [f64::from(c[0]), f64::from(c[1]), f64::from(c[2]), 1.0]
}

/// Perceived brightness (0..1) of the base background, used by auto contrast.
pub fn base_luma(variant: u8, dark: bool) -> f32 {
    let c = clear_color(variant, dark);
    (0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]) as f32
}

/// Draws the full-screen background for `variant` at animation `time` (seconds).
pub fn draw(painter: &mut Painter, variant: u8, dark: bool, width: f32, height: f32, time: f32) {
    let base = clear_color(variant, dark);
    painter.rect(
        0.0,
        0.0,
        width,
        height,
        0.0,
        [base[0] as f32, base[1] as f32, base[2] as f32, 1.0],
    );
    let (c1, c2, c3, a): ([u8; 3], [u8; 3], [u8; 3], f32) = match (variant, dark) {
        (1, _) => return, // flat
        (2, true) => ([196, 96, 52], [150, 48, 112], [40, 60, 130], 0.42),
        (2, false) => ([255, 176, 120], [240, 160, 200], [180, 210, 255], 0.55),
        (_, true) => ([40, 86, 176], [92, 62, 176], [22, 124, 112], 0.50),
        (_, false) => ([150, 190, 255], [190, 170, 255], [160, 230, 220], 0.60),
    };
    let size = width.max(height) * 0.62;
    let blobs = [
        (
            width * (0.20 + 0.06 * (time * 0.31).sin()),
            height * (0.06 + 0.06 * (time * 0.23).cos()),
            c1,
            a,
        ),
        (
            width * (0.80 + 0.05 * (time * 0.27 + 1.3).cos()),
            height * (0.30 + 0.08 * (time * 0.19 + 0.5).sin()),
            c2,
            a * 0.85,
        ),
        (
            width * (0.42 + 0.12 * (time * 0.17 + 2.1).sin()),
            height * (1.00 + 0.05 * (time * 0.29).cos()),
            c3,
            a * 0.80,
        ),
    ];
    for (cx, cy, rgb, alpha) in blobs {
        painter.glow(cx, cy, size, rgba(rgb[0], rgb[1], rgb[2], alpha));
    }
}