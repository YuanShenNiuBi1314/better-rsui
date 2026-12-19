//! Dynamic window backgrounds.
//!
//! A background is anything that can paint itself behind the UI every frame:
//! a solid color, a gradient, a still image, an SVG, a looping video (animated
//! GIF / APNG / WebP, and MP4/H.264 when the `video` feature is on) or a
//! hand-written Rust renderer.
//!
//! The simple path is one XML attribute on the root node:
//!
//! ```xml
//! <Ui background="video:backdrop.mp4" background_fit="cover" background_opacity="0.85">
//! <Ui background="svg:art.svg">
//! <Ui background="gradient:#1e1b4b,#0f172a,135">
//! <Ui background="image:photo.jpg" background_blur="12">
//! ```
//!
//! The open path is the [`Background`] trait: implement one method, get the
//! painter, the full window rectangle, time and the active palette, and draw
//! with anything `egui` can paint (including raw meshes and textures).

use crate::{Color, Theme};
use eframe::egui::{self, Color32, Rect, Vec2};
use std::path::{Path, PathBuf};

/// One frame-to-frame call from the renderer into a [`Background`].
pub struct BackgroundContext<'a> {
    /// The egui context, for loading textures or requesting repaints.
    pub ctx: &'a egui::Context,
    /// Painter clipped to the window content area.
    pub painter: &'a egui::Painter,
    /// Full area the background should cover, in logical points.
    pub rect: Rect,
    /// Seconds since the application started.
    pub time: f64,
    /// Seconds since the previous frame.
    pub delta: f32,
    /// The active palette, so custom backgrounds can follow light/dark mode.
    pub theme: &'a Theme,
}

/// Anything that can paint the window background.
///
/// Implementations are owned by the runtime and live for the whole session, so
/// they can keep GPU textures, decoded frames or particle buffers between
/// frames. Return `true` from [`Background::needs_repaint`] for animated
/// backgrounds so the window keeps redrawing while idle.
pub trait Background: Send {
    /// Paints one frame.
    fn paint(&mut self, cx: &mut BackgroundContext<'_>);

    /// Whether the background changes on its own and needs a new frame.
    fn needs_repaint(&self) -> bool {
        false
    }

    /// Short human-readable description, shown in diagnostics.
    fn label(&self) -> &str {
        "background"
    }
}

/// How an image, SVG or video covers the window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Fit {
    /// Fill the window, cropping the overflowing edges.
    #[default]
    Cover,
    /// Show the whole picture, leaving bars where needed.
    Contain,
    /// Stretch to the window shape.
    Stretch,
    /// Repeat at the natural size.
    Tile,
}

impl Fit {
    /// Parses `cover`, `contain`, `stretch` or `tile`.
    #[must_use]
    pub fn parse(input: &str) -> Self {
        match input.trim().to_ascii_lowercase().as_str() {
            "contain" | "fit" => Self::Contain,
            "stretch" | "fill" => Self::Stretch,
            "tile" | "repeat" => Self::Tile,
            _ => Self::Cover,
        }
    }
}

/// Helper computed by [`fit_rect`].
#[derive(Clone, Copy, Debug)]
pub struct FitResult {
    /// Where to draw the picture.
    pub dest: Rect,
    /// Which part of the texture to show.
    pub uv: Rect,
}

/// Computes destination rectangle and UV window for a given fit mode.
#[must_use]
pub fn fit_rect(rect: Rect, intrinsic: Vec2, fit: Fit) -> FitResult {
    if intrinsic.x <= 0.0 || intrinsic.y <= 0.0 {
        return FitResult {
            dest: rect,
            uv: Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
        };
    }
    match fit {
        Fit::Stretch | Fit::Tile => FitResult {
            dest: rect,
            uv: Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
        },
        Fit::Contain => {
            let scale = (rect.width() / intrinsic.x)
                .min(rect.height() / intrinsic.y)
                .max(0.0001);
            let size = intrinsic * scale;
            let dest = Rect::from_center_size(rect.center(), size);
            FitResult {
                dest,
                uv: Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            }
        }
        Fit::Cover => {
            let scale = (rect.width() / intrinsic.x)
                .max(rect.height() / intrinsic.y)
                .max(0.0001);
            let used = intrinsic * scale;
            let inset = (used - rect.size()) * 0.5;
            let u = (inset.x / used.x).clamp(0.0, 0.49);
            let v = (inset.y / used.y).clamp(0.0, 0.49);
            FitResult {
                dest: rect,
                uv: Rect::from_min_max(egui::pos2(u, v), egui::pos2(1.0 - u, 1.0 - v)),
            }
        }
    }
}

/// Paints a texture using a fit mode and opacity.
pub(crate) fn paint_texture(
    painter: &egui::Painter,
    texture: egui::TextureId,
    rect: Rect,
    intrinsic: Vec2,
    fit: Fit,
    opacity: f32,
) {
    let alpha = (opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
    let tint = Color32::from_rgba_unmultiplied(255, 255, 255, alpha);
    if fit == Fit::Tile {
        let tile = intrinsic.max(Vec2::splat(1.0));
        let mut y = rect.top();
        while y < rect.bottom() {
            let mut x = rect.left();
            while x < rect.right() {
                let dest = Rect::from_min_size(egui::pos2(x, y), tile).intersect(rect);
                painter.image(
                    texture,
                    dest,
                    Rect::from_min_max(
                        egui::pos2(0.0, 0.0),
                        egui::pos2(
                            dest.width() / tile.x,
                            dest.height() / tile.y,
                        ),
                    ),
                    tint,
                );
                x += tile.x;
            }
            y += tile.y;
        }
        return;
    }
    let laid = fit_rect(rect, intrinsic, fit);
    painter.image(texture, laid.dest, laid.uv, tint);
}

/// A flat fill.
#[derive(Clone, Copy, Debug)]
pub struct SolidBackground(pub Color);

impl Background for SolidBackground {
    fn paint(&mut self, cx: &mut BackgroundContext<'_>) {
        cx.painter.rect_filled(cx.rect, 0.0, crate::renderer::color32c(self.0));
    }

    fn label(&self) -> &'static str {
        "solid"
    }
}

/// A linear gradient with any number of color stops, built from a mesh so it
/// stays smooth and costs one draw call.
#[derive(Clone, Debug)]
pub struct GradientBackground {
    stops: Vec<(f32, Color)>,
    angle_deg: f32,
}

impl GradientBackground {
    /// Creates a gradient between two colors at an angle in degrees
    /// (`0` = left to right, `90` = top to bottom).
    #[must_use]
    pub fn two(from: Color, to: Color, angle_deg: f32) -> Self {
        Self {
            stops: vec![(0.0, from), (1.0, to)],
            angle_deg,
        }
    }

    /// Creates a multi-stop gradient; positions are clamped to `0..=1`.
    #[must_use]
    pub fn stops(stops: Vec<(f32, Color)>, angle_deg: f32) -> Self {
        let mut stops = stops;
        if stops.is_empty() {
            stops.push((0.0, Color::rgb(0, 0, 0)));
        }
        if stops.len() == 1 {
            let only = stops[0].1;
            stops.push((1.0, only));
        }
        Self { stops, angle_deg }
    }

    fn color_at(&self, t: f32) -> Color32 {
        let t = t.clamp(0.0, 1.0);
        let stops = &self.stops;
        for window in stops.windows(2) {
            let (p0, c0) = window[0];
            let (p1, c1) = window[1];
            if t <= p1 || (p1 - p0).abs() < f32::EPSILON {
                let local = if (p1 - p0).abs() < f32::EPSILON {
                    0.0
                } else {
                    ((t - p0) / (p1 - p0)).clamp(0.0, 1.0)
                };
                let mix = |a: u8, b: u8| -> u8 {
                    (f32::from(a) + (f32::from(b) - f32::from(a)) * local)
                        .round()
                        .clamp(0.0, 255.0) as u8
                };
                return Color32::from_rgba_unmultiplied(
                    mix(c0.0[0], c1.0[0]),
                    mix(c0.0[1], c1.0[1]),
                    mix(c0.0[2], c1.0[2]),
                    mix(c0.0[3], c1.0[3]),
                );
            }
        }
        let last = stops[stops.len() - 1].1;
        Color32::from_rgba_unmultiplied(last.0[0], last.0[1], last.0[2], last.0[3])
    }
}

impl Background for GradientBackground {
    fn paint(&mut self, cx: &mut BackgroundContext<'_>) {
        let rect = cx.rect;
        let angle = self.angle_deg.to_radians();
        let dir = Vec2::new(angle.cos(), angle.sin());
        // Project the rectangle onto the gradient axis so `t` spans 0..1.
        let corners = [
            rect.left_top(),
            rect.right_top(),
            rect.right_bottom(),
            rect.left_bottom(),
        ];
        let mut lo = f32::INFINITY;
        let mut hi = f32::NEG_INFINITY;
        for corner in corners {
            let projection = (corner - rect.center()).dot(dir);
            lo = lo.min(projection);
            hi = hi.max(projection);
        }
        let span = (hi - lo).max(0.0001);
        // A 24-step strip is visually indistinguishable from a per-pixel ramp.
        let steps = 24usize;
        let mut mesh = egui::Mesh::default();
        for step in 0..=steps {
            let t = step as f32 / steps as f32;
            let projection = lo + span * t;
            let center_point = rect.center() + dir * projection;
            // Extend far along the perpendicular so the strip covers the rect.
            let perp = Vec2::new(-dir.y, dir.x) * (rect.width() + rect.height());
            let a = center_point - perp;
            let b = center_point + perp;
            let color = self.color_at(t);
            mesh.colored_vertex(a, color);
            mesh.colored_vertex(b, color);
            if step > 0 {
                let base = (step as u32 - 1) * 2;
                mesh.add_triangle(base, base + 1, base + 2);
                mesh.add_triangle(base + 1, base + 2, base + 3);
            }
        }
        cx.painter.add(egui::Shape::mesh(mesh));
    }

    fn label(&self) -> &'static str {
        "gradient"
    }
}

/// A still image, optionally blurred and faded.
pub struct ImageBackground {
    path: PathBuf,
    fit: Fit,
    opacity: f32,
    blur: f32,
    tint: Option<Color>,
    state: TextureState,
}

#[derive(Default)]
struct TextureState {
    handle: Option<egui::TextureHandle>,
    intrinsic: Vec2,
    tried: bool,
}

impl ImageBackground {
    /// Loads a still image from disk on the first frame.
    #[must_use]
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            fit: Fit::Cover,
            opacity: 1.0,
            blur: 0.0,
            tint: None,
            state: TextureState::default(),
        }
    }

    /// Sets the fit mode.
    #[must_use]
    pub fn fit(mut self, fit: Fit) -> Self {
        self.fit = fit;
        self
    }

    /// Sets the opacity.
    #[must_use]
    pub fn opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity;
        self
    }

    /// Sets a Gaussian-like blur radius in logical pixels.
    #[must_use]
    pub fn blur(mut self, radius: f32) -> Self {
        self.blur = radius.max(0.0);
        self
    }

    /// Multiplies the image by a color.
    #[must_use]
    pub fn tint(mut self, tint: Color) -> Self {
        self.tint = Some(tint);
        self
    }
}

impl Background for ImageBackground {
    fn paint(&mut self, cx: &mut BackgroundContext<'_>) {
        if !self.state.tried {
            self.state.tried = true;
            if let Ok(bytes) = std::fs::read(&self.path)
                && let Some((rgba, width, height)) = decode_image(&bytes, self.blur)
            {
                let image = ColorImageFromRgba::make(&rgba, width, height);
                let handle = cx.ctx.load_texture(
                    self.path.to_string_lossy(),
                    image,
                    egui::TextureOptions::LINEAR,
                );
                self.state.intrinsic = egui::vec2(width as f32, height as f32);
                self.state.handle = Some(handle);
            } else {
                eprintln!("better-rsui: background image {:?} failed to load", self.path);
            }
        }
        if let Some(handle) = &self.state.handle {
            let tint = self.tint;
            if let Some(color) = tint {
                let laid = fit_rect(cx.rect, self.state.intrinsic, self.fit);
                cx.painter.image(
                    handle.id(),
                    laid.dest,
                    laid.uv,
                    Color32::from_rgba_unmultiplied(
                        color.0[0],
                        color.0[1],
                        color.0[2],
                        (f32::from(color.0[3]) * self.opacity.clamp(0.0, 1.0)) as u8,
                    ),
                );
            } else {
                paint_texture(
                    cx.painter,
                    handle.id(),
                    cx.rect,
                    self.state.intrinsic,
                    self.fit,
                    self.opacity,
                );
            }
        }
    }

    fn label(&self) -> &'static str {
        "image"
    }
}

/// The current desktop wallpaper, blurred and aligned to the screen, so the
/// window reads as a frosted cut-out of the desktop behind it.
///
/// The wallpaper is located automatically on Windows (the theme's
/// `TranscodedWallpaper` / `CachedFiles`), or from an explicit path
/// (`background="desktop:C:\path\wall.png"`). It is re-read whenever the file
/// changes, so switching the desktop wallpaper updates the window live.
///
/// ```xml
/// <Ui background="desktop" background_blur="24">
/// ```
pub struct DesktopBackground {
    explicit: Option<PathBuf>,
    fit: Fit,
    opacity: f32,
    blur: f32,
    tint: Option<Color>,
    state: DesktopState,
}

#[derive(Default)]
struct DesktopState {
    handle: Option<egui::TextureHandle>,
    intrinsic: Vec2,
    source: Option<PathBuf>,
    signature: Option<(u64, u128)>,
    last_poll: Option<std::time::Instant>,
}

impl DesktopBackground {
    /// Uses the current desktop wallpaper (or `path`, when given).
    #[must_use]
    pub fn new(path: Option<PathBuf>) -> Self {
        Self {
            explicit: path,
            fit: Fit::Cover,
            opacity: 1.0,
            blur: 24.0,
            tint: None,
            state: DesktopState::default(),
        }
    }

    /// Sets the fit mode used when the screen cannot be aligned.
    #[must_use]
    pub fn fit(mut self, fit: Fit) -> Self {
        self.fit = fit;
        self
    }

    /// Sets the opacity.
    #[must_use]
    pub fn opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity;
        self
    }

    /// Sets the blur radius in logical pixels (`0` = crisp desktop).
    #[must_use]
    pub fn blur(mut self, radius: f32) -> Self {
        self.blur = radius.max(0.0);
        self
    }

    /// Multiplies the wallpaper by a color (e.g. the theme surface).
    #[must_use]
    pub fn tint(mut self, tint: Color) -> Self {
        self.tint = Some(tint);
        self
    }

    fn resolve_source(&self) -> Option<PathBuf> {
        if let Some(explicit) = &self.explicit {
            return explicit.is_file().then(|| explicit.clone());
        }
        default_wallpaper_file()
    }

    fn poll(&mut self, ctx: &egui::Context) {
        let now = std::time::Instant::now();
        if let Some(last) = self.state.last_poll
            && now.duration_since(last) < std::time::Duration::from_millis(1500)
        {
            return;
        }
        self.state.last_poll = Some(now);
        ctx.request_repaint_after(std::time::Duration::from_millis(1500));
        let Some(path) = self.resolve_source() else {
            return;
        };
        let signature = std::fs::metadata(&path).ok().map(|meta| {
            let modified = meta
                .modified()
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_nanos());
            (meta.len(), modified)
        });
        let changed = self.state.handle.is_none()
            || self.state.source.as_deref() != Some(path.as_path())
            || (signature.is_some() && self.state.signature != signature);
        if !changed {
            return;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            return;
        };
        let Some((rgba, width, height)) = decode_image(&bytes, self.blur) else {
            eprintln!("better-rsui: desktop wallpaper {:?} failed to decode", path);
            return;
        };
        let image = ColorImageFromRgba::make(&rgba, width, height);
        if std::env::var_os("BRS_DEBUG_BG").is_some() {
            let head: Vec<u8> = rgba.iter().take(12).copied().collect();
            eprintln!(
                "better-rsui: desktop wallpaper {:?} {}x{} blur={} head={head:?}",
                self.state.source.as_deref().unwrap_or(&path),
                width,
                height,
                self.blur
            );
        }
        let handle = ctx.load_texture(
            "better-rsui-desktop",
            image,
            egui::TextureOptions::LINEAR,
        );
        self.state.intrinsic = egui::vec2(width as f32, height as f32);
        self.state.handle = Some(handle);
        self.state.source = Some(path);
        self.state.signature = signature;
    }
}

/// Locates the current Windows desktop wallpaper file.
fn default_wallpaper_file() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let appdata = std::env::var_os("APPDATA")?;
        let themes = Path::new(&appdata)
            .join("Microsoft")
            .join("Windows")
            .join("Themes");
        let transcoded = themes.join("TranscodedWallpaper");
        if transcoded.is_file() {
            return Some(transcoded);
        }
        let cached = themes.join("CachedFiles");
        let dir = std::fs::read_dir(&cached).ok()?;
        let mut fallback: Option<PathBuf> = None;
        for entry in dir.flatten() {
            let path = entry.path();
            let is_image = path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| {
                    matches!(
                        ext.to_ascii_lowercase().as_str(),
                        "jpg" | "jpeg" | "png" | "bmp" | "webp"
                    )
                });
            if is_image {
                // Prefer the newest file in the cache.
                let newer = match &fallback {
                    None => true,
                    Some(best) => {
                        let stamp = |p: &Path| {
                            std::fs::metadata(p)
                                .and_then(|m| m.modified())
                                .ok()
                        };
                        stamp(&path) > stamp(best)
                    }
                };
                if newer {
                    fallback = Some(path);
                }
            }
        }
        fallback
    }
    #[cfg(not(windows))]
    {
        None
    }
}

impl Background for DesktopBackground {
    fn paint(&mut self, cx: &mut BackgroundContext<'_>) {
        self.poll(cx.ctx);
        let Some(handle) = &self.state.handle else {
            return;
        };
        let intrinsic = self.state.intrinsic.max(Vec2::splat(1.0));
        // Align the wallpaper with the real screen: map the window's rectangle
        // in monitor space onto the "Fill"-scaled wallpaper.
        let (monitor_size, inner_rect) = cx.ctx.input(|i| {
            let viewport = i.viewport();
            (viewport.monitor_size, viewport.inner_rect)
        });
        if let (Some(screen), Some(inner)) = (monitor_size, inner_rect)
            && screen.x > 1.0
            && screen.y > 1.0
            && inner.width() > 0.0
            && inner.height() > 0.0
        {
            let scale = (screen.x / intrinsic.x).max(screen.y / intrinsic.y);
            let drawn = Vec2::new(intrinsic.x * scale, intrinsic.y * scale);
            let origin = egui::pos2(
                (screen.x - drawn.x) * 0.5,
                (screen.y - drawn.y) * 0.5,
            );
            let u0 = (inner.min.x - origin.x) / drawn.x;
            let v0 = (inner.min.y - origin.y) / drawn.y;
            let u1 = (inner.max.x - origin.x) / drawn.x;
            let v1 = (inner.max.y - origin.y) / drawn.y;
            if u0 >= 0.0 && v0 >= 0.0 && u1 <= 1.0 && v1 <= 1.0 {
                let uv = Rect::from_min_max(egui::pos2(u0, v0), egui::pos2(u1, v1));
                let alpha = (self.opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
                let tint = match self.tint {
                    Some(color) => Color32::from_rgba_unmultiplied(
                        color.0[0],
                        color.0[1],
                        color.0[2],
                        (f32::from(color.0[3]) * self.opacity.clamp(0.0, 1.0)) as u8,
                    ),
                    None => Color32::from_rgba_unmultiplied(255, 255, 255, alpha),
                };
                cx.painter.image(handle.id(), cx.rect, uv, tint);
                return;
            }
        }
        if let Some(color) = self.tint {
            let laid = fit_rect(cx.rect, intrinsic, self.fit);
            cx.painter.image(
                handle.id(),
                laid.dest,
                laid.uv,
                Color32::from_rgba_unmultiplied(
                    color.0[0],
                    color.0[1],
                    color.0[2],
                    (f32::from(color.0[3]) * self.opacity.clamp(0.0, 1.0)) as u8,
                ),
            );
        } else {
            paint_texture(cx.painter, handle.id(), cx.rect, intrinsic, self.fit, self.opacity);
        }
    }

    fn label(&self) -> &'static str {
        "desktop"
    }
}

/// A vector background rasterised with `resvg` (feature `svg`). The SVG is
/// re-rasterised when the window size changes noticeably, so it stays crisp.
#[cfg(feature = "svg")]
pub struct SvgBackground {
    path: PathBuf,
    fit: Fit,
    opacity: f32,
    blur: f32,
    state: SvgState,
}

#[cfg(feature = "svg")]
#[derive(Default)]
struct SvgState {
    handle: Option<egui::TextureHandle>,
    raster_size: Vec2,
    intrinsic: Vec2,
    tried: bool,
    failed: bool,
}

#[cfg(feature = "svg")]
impl SvgBackground {
    /// Loads an SVG file; it is parsed and rasterised on the first frame.
    #[must_use]
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            fit: Fit::Cover,
            opacity: 1.0,
            blur: 0.0,
            state: SvgState::default(),
        }
    }

    /// Sets the fit mode.
    #[must_use]
    pub fn fit(mut self, fit: Fit) -> Self {
        self.fit = fit;
        self
    }

    /// Sets the opacity.
    #[must_use]
    pub fn opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity;
        self
    }

    /// Sets a blur radius in logical pixels.
    #[must_use]
    pub fn blur(mut self, radius: f32) -> Self {
        self.blur = radius.max(0.0);
        self
    }
}

/// Rasterises SVG bytes to straight-alpha RGBA at `pixels_per_point` scale.
#[cfg(feature = "svg")]
#[must_use]
pub fn rasterize_svg(
    bytes: &[u8],
    width: u32,
    height: u32,
    pixels_per_point: f32,
) -> Option<(Vec<u8>, usize, usize)> {
    let tree = resvg::usvg::Tree::from_data(
        bytes,
        &resvg::usvg::Options::default(),
        &resvg::usvg::Resolvers::default(),
    )
    .ok()?;
    let intrinsic = tree.size();
    let iw = intrinsic.width().max(1.0);
    let ih = intrinsic.height().max(1.0);
    let scale_x = width as f32 * pixels_per_point / iw;
    let scale_y = height as f32 * pixels_per_point / ih;
    // Cover: scale by the larger axis so no empty bars appear.
    let scale = scale_x.max(scale_y).max(0.01);
    let out_w = (iw * scale).ceil().clamp(1.0, 8192.0) as u32;
    let out_h = (ih * scale).ceil().clamp(1.0, 8192.0) as u32;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(out_w, out_h)?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    Some((pixmap.take(), out_w as usize, out_h as usize))
}

#[cfg(feature = "svg")]
impl Background for SvgBackground {
    fn paint(&mut self, cx: &mut BackgroundContext<'_>) {
        let ppp = cx.ctx.pixels_per_point();
        let need_raster = !self.state.tried
            || (self
                .state
                .raster_size
                .x
                .max(self.state.raster_size.y)
                .max(1.0)
                .mul_add(1.35, 0.0)
                < cx.rect.width().max(cx.rect.height())
                && !self.state.failed);
        if need_raster {
            self.state.tried = true;
            match std::fs::read(&self.path) {
                Ok(bytes) => {
                    let w = cx.rect.width().max(64.0).round() as u32;
                    let h = cx.rect.height().max(64.0).round() as u32;
                    if let Some((rgba, width, height)) = rasterize_svg(&bytes, w, h, ppp) {
                        let (rgba, width, height) = if self.blur > 0.0 {
                            blur_rgba_sized(&rgba, width, height, (self.blur * ppp) as usize)
                        } else {
                            (rgba, width, height)
                        };
                        let image = ColorImageFromRgba::make(&rgba, width, height);
                        let handle = cx.ctx.load_texture(
                            self.path.to_string_lossy(),
                            image,
                            egui::TextureOptions::LINEAR,
                        );
                        self.state.intrinsic = egui::vec2(width as f32, height as f32);
                        self.state.raster_size = cx.rect.size();
                        self.state.handle = Some(handle);
                    } else {
                        self.state.failed = true;
                        eprintln!("better-rsui: svg background {:?} failed to render", self.path);
                    }
                }
                Err(error) => {
                    self.state.failed = true;
                    eprintln!("better-rsui: svg background {:?}: {error}", self.path);
                }
            }
        }
        if let Some(handle) = &self.state.handle {
            paint_texture(
                cx.painter,
                handle.id(),
                cx.rect,
                self.state.intrinsic,
                self.fit,
                self.opacity,
            );
        }
    }

    fn label(&self) -> &'static str {
        "svg"
    }
}

/// Builds an egui [`egui::ColorImage`] from straight-alpha RGBA bytes.
struct ColorImageFromRgba;

impl ColorImageFromRgba {
    fn make(rgba: &[u8], width: usize, height: usize) -> egui::ColorImage {
        egui::ColorImage::from_rgba_unmultiplied([width, height], rgba)
    }
}

/// A looping video background.
///
/// Supported containers:
/// * animated GIF, APNG and animated WebP — always available with `images`;
/// * MP4/MOV (H.264) — available with the `video` feature.
///
/// Frames are decoded ahead of time (downscaled to keep memory bounded) and
/// uploaded to the GPU one by one as they play, so playback costs a single
/// textured quad per frame.
pub struct VideoBackground {
    path: PathBuf,
    fit: Fit,
    opacity: f32,
    blur: f32,
    speed: f32,
    state: VideoState,
}

enum VideoState {
    Unloaded,
    Failed,
    /// Pre-decoded frames (animated images, or a short MP4).
    Frames {
        frames: Vec<Frame>,
        total_seconds: f64,
        texture: Option<egui::TextureHandle>,
        current: usize,
        intrinsic: Vec2,
    },
    /// Streaming MP4 decoder.
    #[cfg(feature = "video")]
    Stream(Mp4Stream),
}

struct Frame {
    rgba: Vec<u8>,
    width: usize,
    height: usize,
    start: f64,
    end: f64,
}

impl VideoBackground {
    /// Opens a video file; decoding starts on the first frame.
    #[must_use]
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            fit: Fit::Cover,
            opacity: 1.0,
            blur: 0.0,
            speed: 1.0,
            state: VideoState::Unloaded,
        }
    }

    /// Sets the fit mode.
    #[must_use]
    pub fn fit(mut self, fit: Fit) -> Self {
        self.fit = fit;
        self
    }

    /// Sets the opacity.
    #[must_use]
    pub fn opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity;
        self
    }

    /// Sets a blur radius in logical pixels.
    #[must_use]
    pub fn blur(mut self, radius: f32) -> Self {
        self.blur = radius.max(0.0);
        self
    }

    /// Sets the playback speed multiplier (`1.0` = real time).
    #[must_use]
    pub fn speed(mut self, speed: f32) -> Self {
        self.speed = speed.max(0.05);
        self
    }

    /// Number of decoded frames currently held in memory.
    #[must_use]
    pub fn decoded_frames(&self) -> usize {
        match &self.state {
            VideoState::Frames { frames, .. } => frames.len(),
            #[cfg(feature = "video")]
            VideoState::Stream(stream) => stream.decoded_frames(),
            _ => 0,
        }
    }

    fn load(&mut self, ctx: &egui::Context) {
        let ext = self
            .path
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if matches!(ext.as_str(), "mp4" | "m4v" | "mov") {
            #[cfg(feature = "video")]
            {
                match Mp4Stream::open(&self.path) {
                    Ok(stream) => self.state = VideoState::Stream(stream),
                    Err(error) => {
                        eprintln!("better-rsui: video {:?}: {error}", self.path);
                        self.state = VideoState::Failed;
                    }
                }
                return;
            }
            #[cfg(not(feature = "video"))]
            {
                eprintln!(
                    "better-rsui: {:?} needs the `video` feature (MP4/H.264 decode)",
                    self.path
                );
                self.state = VideoState::Failed;
                return;
            }
        }
        match load_animated(&self.path, self.blur) {
            Some((frames, intrinsic)) => {
                let total = frames.last().map_or(0.0, |frame| frame.end).max(0.001);
                let first = frames.first().map(|frame| {
                    ColorImageFromRgba::make(&frame.rgba, frame.width, frame.height)
                });
                let texture = first.map(|image| {
                    ctx.load_texture(
                        self.path.to_string_lossy(),
                        image,
                        egui::TextureOptions::LINEAR,
                    )
                });
                self.state = VideoState::Frames {
                    frames,
                    total_seconds: total,
                    texture,
                    current: 0,
                    intrinsic,
                };
            }
            None => {
                eprintln!("better-rsui: video {:?} could not be decoded", self.path);
                self.state = VideoState::Failed;
            }
        }
    }
}

impl Background for VideoBackground {
    fn paint(&mut self, cx: &mut BackgroundContext<'_>) {
        if matches!(self.state, VideoState::Unloaded) {
            self.load(cx.ctx);
        }
        let looped = (cx.time * f64::from(self.speed)).max(0.0);
        let mut upload: Option<(usize, Vec<u8>, usize, usize)> = None;
        let mut draw: Option<(egui::TextureId, Vec2)> = None;
        match &mut self.state {
            VideoState::Frames {
                frames,
                total_seconds,
                texture,
                current,
                intrinsic,
            } => {
                if frames.is_empty() {
                    return;
                }
                let t = looped % *total_seconds;
                let index = frames
                    .iter()
                    .position(|frame| t >= frame.start && t < frame.end)
                    .unwrap_or(frames.len() - 1);
                if index != *current || texture.is_none() {
                    *current = index;
                    let frame = &frames[index];
                    upload = Some((index, frame.rgba.clone(), frame.width, frame.height));
                }
                if let Some(handle) = texture {
                    draw = Some((handle.id(), *intrinsic));
                }
            }
            #[cfg(feature = "video")]
            VideoState::Stream(stream) => {
                stream.advance(cx.ctx, looped);
                if let Some(texture) = &stream.texture {
                    draw = Some((texture.id(), stream.intrinsic));
                }
            }
            _ => {}
        }
        if let Some((_index, rgba, width, height)) = upload {
            let image = ColorImageFromRgba::make(&rgba, width, height);
            if let VideoState::Frames { texture, .. } = &mut self.state {
                match texture {
                    Some(handle) => handle.set(image, egui::TextureOptions::LINEAR),
                    None => {
                        *texture = Some(cx.ctx.load_texture(
                            self.path.to_string_lossy(),
                            image,
                            egui::TextureOptions::LINEAR,
                        ));
                    }
                }
                if let Some(handle) = texture {
                    draw = Some((handle.id(), match &self.state {
                        VideoState::Frames { intrinsic, .. } => *intrinsic,
                        _ => Vec2::splat(1.0),
                    }));
                }
            }
        }
        if let Some((texture, intrinsic)) = draw {
            paint_texture(cx.painter, texture, cx.rect, intrinsic, self.fit, self.opacity);
        }
    }

    fn needs_repaint(&self) -> bool {
        true
    }

    fn label(&self) -> &'static str {
        "video"
    }
}

/// Maximum edge length of a decoded video frame. Bigger frames are downscaled
/// on decode, which keeps a 10-second 720p clip well under 40 MB.
const VIDEO_MAX_EDGE: f32 = 960.0;
/// Upper bound on the total number of RGBA bytes held for one video.
const VIDEO_MEMORY_BUDGET: usize = 48 * 1024 * 1024;

/// Decodes every frame of an animated image decoder.
#[cfg(feature = "images")]
fn collect_animated_frames<'a, D>(decoder: D) -> Option<Vec<image::Frame>>
where
    D: image::AnimationDecoder<'a>,
{
    decoder.into_frames().collect_frames().ok()
}

fn load_animated(path: &Path, blur: f32) -> Option<(Vec<Frame>, Vec2)> {
    #[cfg(feature = "images")]
    {
        use std::io::Cursor;
        let bytes = std::fs::read(path).ok()?;
        let cursor = Cursor::new(bytes);
        let raw_frames: Vec<image::Frame> = match path
            .extension()
            .and_then(|ext| ext.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("webp") => {
                collect_animated_frames(image::codecs::webp::WebPDecoder::new(cursor).ok()?)?
            }
            Some("png") | Some("apng") => {
                collect_animated_frames(image::codecs::png::PngDecoder::new(cursor).ok()?.apng().ok()?)?
            }
            _ => collect_animated_frames(image::codecs::gif::GifDecoder::new(cursor).ok()?)?,
        };
        if raw_frames.is_empty() {
            return None;
        }
        let mut frames: Vec<Frame> = Vec::new();
        let mut start = 0.0f64;
        let mut native = Vec2::splat(1.0);
        let mut bytes_total = 0usize;
        for raw in raw_frames {
            let (num, den) = raw.delay().numer_denom_ms();
            let delay_ms = (num / den.max(1)).clamp(20, 10_000);
            let buffer = raw.into_buffer();
            let (w, h) = (buffer.width(), buffer.height());
            let rgba = buffer.into_raw();
            native = Vec2::new(w as f32, h as f32);
            let max_edge = w.max(h) as f32;
            let (mut out, mut ow, mut oh) = if max_edge > VIDEO_MAX_EDGE {
                downscale_rgba(&rgba, w as usize, h as usize, 2)
            } else {
                (rgba.clone(), w as usize, h as usize)
            };
            if blur > 0.0 {
                let (blurred, blurred_width, blurred_height) =
                    blur_rgba_sized(&out, ow, oh, (blur * 1.5) as usize);
                out = blurred;
                ow = blurred_width;
                oh = blurred_height;
            }
            // Keep memory bounded: once the budget is hit, drop every other frame.
            if bytes_total + out.len() > VIDEO_MEMORY_BUDGET && frames.len() >= 4 {
                // Drop every second frame (keeping the first) to halve memory use.
                let mut kept = Vec::with_capacity(frames.len() / 2 + 1);
                for (index, frame) in std::mem::take(&mut frames).into_iter().enumerate() {
                    if index % 2 == 0 {
                        kept.push(frame);
                    }
                }
                frames = kept;
                bytes_total = frames.iter().map(|frame| frame.rgba.len()).sum();
                if bytes_total + out.len() > VIDEO_MEMORY_BUDGET {
                    break;
                }
            }
            bytes_total += out.len();
            let end = start + f64::from(delay_ms) / 1000.0;
            frames.push(Frame {
                rgba: out,
                width: ow,
                height: oh,
                start,
                end,
            });
            let _ = (&mut ow, &mut oh);
            start = end;
        }
        // Re-time evenly after decimation so playback stays smooth.
        if !frames.is_empty() {
            let total = start.max(0.001);
            let step = total / frames.len() as f64;
            for (index, frame) in frames.iter_mut().enumerate() {
                frame.start = step * index as f64;
                frame.end = step * (index + 1) as f64;
            }
        }
        Some((frames, native))
    }
    #[cfg(not(feature = "images"))]
    {
        let _ = (path, blur);
        None
    }
}

/// Decodes a single still image to straight RGBA, optionally blurred.
pub(crate) fn decode_image(bytes: &[u8], blur: f32) -> Option<(Vec<u8>, usize, usize)> {
    #[cfg(feature = "images")]
    {
        let image = image::load_from_memory(bytes).ok()?.to_rgba8();
        let (mut width, mut height) = (image.width() as usize, image.height() as usize);
        let mut rgba = image.into_raw();
        if blur > 0.0 {
            // A large blur is computed at reduced resolution, so the pixel
            // dimensions may shrink; hand the caller the real ones.
            let (shifted, blurred_width, blurred_height) =
                blur_rgba_sized(&rgba, width, height, blur as usize);
            rgba = shifted;
            width = blurred_width;
            height = blurred_height;
        }
        Some((rgba, width, height))
    }
    #[cfg(not(feature = "images"))]
    {
        let _ = (bytes, blur);
        None
    }
}

/// Halves the resolution of an RGBA image using a 2x2 box filter.
fn downscale_rgba(rgba: &[u8], width: usize, height: usize, factor: usize) -> (Vec<u8>, usize, usize) {
    if factor <= 1 || width < factor * 2 || height < factor * 2 {
        return (rgba.to_vec(), width, height);
    }
    let out_w = width / factor;
    let out_h = height / factor;
    let mut out = vec![0u8; out_w * out_h * 4];
    let area = (factor * factor) as u32;
    for y in 0..out_h {
        for x in 0..out_w {
            let mut sum = [0u32; 4];
            for dy in 0..factor {
                for dx in 0..factor {
                    let idx = ((y * factor + dy) * width + (x * factor + dx)) * 4;
                    for channel in 0..4 {
                        sum[channel] += u32::from(rgba[idx + channel]);
                    }
                }
            }
            let o = (y * out_w + x) * 4;
            for channel in 0..4 {
                out[o + channel] = (sum[channel] / area) as u8;
            }
        }
    }
    (out, out_w, out_h)
}

/// Three-pass separable box blur, close to a Gaussian. Runs on straight RGBA.
pub(crate) fn blur_rgba(rgba: &[u8], width: usize, height: usize, radius: usize) -> Vec<u8> {
    blur_rgba_sized(rgba, width, height, radius).0
}

/// Blurs an RGBA image and returns it together with its real pixel size (the
/// buffer is downscaled for large radii, so the size may be smaller).
pub(crate) fn blur_rgba_sized(
    rgba: &[u8],
    width: usize,
    height: usize,
    radius: usize,
) -> (Vec<u8>, usize, usize) {
    if radius == 0 || width < 2 || height < 2 {
        return (rgba.to_vec(), width, height);
    }
    // Blur at reduced resolution when the radius is large; the linear filter
    // on upload smooths the rest for a fraction of the cost.
    let mut factor = 1usize;
    if radius >= 6 && width >= 16 && height >= 16 {
        factor = (radius / 3).clamp(2, 4);
    }
    let (mut current, mut w, mut h) = if factor > 1 {
        downscale_rgba(rgba, width, height, factor)
    } else {
        (rgba.to_vec(), width, height)
    };
    let mut temp = vec![0u8; current.len()];
    let r = ((radius as f32) / factor as f32).round().max(1.0) as usize;
    for _ in 0..3 {
        box_blur_horizontal(&current, &mut temp, w, h, r);
        box_blur_vertical(&temp, &mut current, w, h, r);
    }
    (current, w, h)
}

/// One horizontal box-blur pass with edge clamping (rows never bleed into
/// each other). The sliding window keeps a running sum per channel, so each
/// pixel costs a constant number of operations regardless of `radius`.
fn box_blur_horizontal(src: &[u8], dst: &mut [u8], width: usize, height: usize, radius: usize) {
    let window = (radius * 2 + 1) as u32;
    let last = width.saturating_sub(1) as isize;
    let reach = radius as isize;
    for y in 0..height {
        let row = y * width * 4;
        let mut sum = [0u32; 4];
        for offset in -reach..=reach {
            let idx = offset.clamp(0, last) as usize;
            for channel in 0..4 {
                sum[channel] += u32::from(src[row + idx * 4 + channel]);
            }
        }
        for x in 0..width {
            for channel in 0..4 {
                dst[row + x * 4 + channel] = (sum[channel] / window) as u8;
            }
            let add_idx = ((x as isize) + reach + 1).clamp(0, last) as usize;
            let sub_idx = ((x as isize) - reach).clamp(0, last) as usize;
            for channel in 0..4 {
                sum[channel] = sum[channel]
                    + u32::from(src[row + add_idx * 4 + channel])
                    - u32::from(src[row + sub_idx * 4 + channel]);
            }
        }
    }
}

/// One vertical box-blur pass with edge clamping.
fn box_blur_vertical(src: &[u8], dst: &mut [u8], width: usize, height: usize, radius: usize) {
    let window = (radius * 2 + 1) as u32;
    let stride = width * 4;
    let last = height.saturating_sub(1) as isize;
    let reach = radius as isize;
    for x in 0..width {
        let column = x * 4;
        let mut sum = [0u32; 4];
        for offset in -reach..=reach {
            let idx = offset.clamp(0, last) as usize;
            for channel in 0..4 {
                sum[channel] += u32::from(src[idx * stride + column + channel]);
            }
        }
        for y in 0..height {
            for channel in 0..4 {
                dst[y * stride + column + channel] = (sum[channel] / window) as u8;
            }
            let add_idx = ((y as isize) + reach + 1).clamp(0, last) as usize;
            let sub_idx = ((y as isize) - reach).clamp(0, last) as usize;
            for channel in 0..4 {
                sum[channel] = sum[channel]
                    + u32::from(src[add_idx * stride + column + channel])
                    - u32::from(src[sub_idx * stride + column + channel]);
            }
        }
    }
}

/// A hand-written background: a closure that receives the full
/// [`BackgroundContext`] every frame.
pub struct FnBackground {
    label: String,
    animate: bool,
    paint: Box<dyn FnMut(&mut BackgroundContext<'_>) + Send>,
}

/// Wraps a closure as a [`Background`]. This is the one-liner API:
///
/// ```no_run
/// use better_rsui::background::{self, FnBackground};
/// let bg = background::custom(|cx| {
///     let t = cx.time as f32;
///     let color = egui::Color32::from_rgb((60.0 + 40.0 * t.sin()) as u8, 30, 90, 255);
///     cx.painter.rect_filled(cx.rect, 0.0, color);
/// });
/// ```
pub fn custom<F>(paint: F) -> FnBackground
where
    F: FnMut(&mut BackgroundContext<'_>) + Send + 'static,
{
    FnBackground {
        label: "custom".into(),
        animate: true,
        paint: Box::new(paint),
    }
}

impl FnBackground {
    /// Marks the background as static (no continuous repaint) or animated.
    #[must_use]
    pub fn animated(mut self, animate: bool) -> Self {
        self.animate = animate;
        self
    }

    /// Sets the label shown in diagnostics.
    #[must_use]
    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }
}

impl Background for FnBackground {
    fn paint(&mut self, cx: &mut BackgroundContext<'_>) {
        (self.paint)(cx);
    }

    fn needs_repaint(&self) -> bool {
        self.animate
    }

    fn label(&self) -> &str {
        &self.label
    }
}

/// Parsed form of the `background="…"` root attribute.
#[derive(Clone, Debug, PartialEq)]
pub enum BackgroundSpec {
    /// `#RRGGBB` or a theme token name such as `accent`.
    Solid(String),
    /// `gradient:#a,#b,135` — any number of stops followed by an optional angle.
    Gradient {
        /// Color stops.
        stops: Vec<String>,
        /// Angle in degrees.
        angle: f32,
    },
    /// `image:path`.
    Image(String),
    /// `svg:path`.
    Svg(String),
    /// `video:path`.
    Video(String),
    /// `custom:name` — resolved from the Rust registry.
    Custom(String),
    /// `desktop` / `desktop:path` — the desktop wallpaper, blurred and aligned
    /// to the screen. Empty path means "the current wallpaper".
    Desktop(String),
}

/// `none` / `transparent` mean "paint nothing, let the window backdrop show".
fn is_blank(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "none" | "transparent" | ""
    )
}

/// Parses the `background="…"` spec. Returns `None` for `none`/empty.
#[must_use]
pub fn parse_spec(spec: &str) -> Option<BackgroundSpec> {
    let spec = spec.trim();
    if spec.is_empty() || spec == "none" || spec == "transparent" {
        return None;
    }
    if spec.starts_with('#') {
        return Some(BackgroundSpec::Solid(spec.to_owned()));
    }
    let lower = spec.to_ascii_lowercase();
    if lower == "desktop" || lower == "wallpaper" {
        return Some(BackgroundSpec::Desktop(String::new()));
    }
    let (kind, rest) = spec.split_once(':')?;
    let rest = rest.trim();
    match kind.trim().to_ascii_lowercase().as_str() {
        "gradient" | "linear" => {
            let mut parts: Vec<String> = rest.split(',').map(|part| part.trim().to_owned()).collect();
            let mut angle = 135.0f32;
            if parts.len() >= 2
                && let Some(last) = parts.last()
                && parts.len() >= 2
                && let Ok(parsed) = last.parse::<f32>()
            {
                // Only treat the tail as an angle when the color list before it
                // still has at least one entry.
                if parts.len() == 2 || parts[..parts.len() - 1].iter().all(|c| !c.is_empty()) {
                    angle = parsed;
                    parts.pop();
                }
            }
            Some(BackgroundSpec::Gradient {
                stops: parts.into_iter().filter(|c| !c.is_empty()).collect(),
                angle,
            })
        }
        "image" | "img" | "photo" => Some(BackgroundSpec::Image(rest.to_owned())),
        "svg" => Some(BackgroundSpec::Svg(rest.to_owned())),
        "video" | "gif" => Some(BackgroundSpec::Video(rest.to_owned())),
        "custom" | "fn" => Some(BackgroundSpec::Custom(rest.to_owned())),
        "desktop" | "wallpaper" => Some(BackgroundSpec::Desktop(rest.to_owned())),
        _ => None,
    }
}

/// Parses a bare `desktop` / `wallpaper` token (no colon) into a spec.
#[must_use]
pub fn parse_desktop_token(spec: &str) -> Option<BackgroundSpec> {
    parse_spec(spec).filter(|parsed| matches!(parsed, BackgroundSpec::Desktop(_)))
}

/// Options attached to a background spec from `background_*` root attributes.
#[derive(Clone, Copy, Debug)]
pub struct BackgroundOptions {
    /// Fit mode for images, SVG and video.
    pub fit: Fit,
    /// Opacity `0..=1`.
    pub opacity: f32,
    /// Blur radius in logical pixels.
    pub blur: f32,
    /// Playback speed for video.
    pub speed: f32,
}

impl Default for BackgroundOptions {
    fn default() -> Self {
        Self {
            fit: Fit::Cover,
            opacity: 1.0,
            blur: 0.0,
            speed: 1.0,
        }
    }
}

/// Resolves a color token or hex string against a theme.
#[must_use]
pub fn resolve_color(value: &str, theme: &Theme) -> Color {
    match value.trim().to_ascii_lowercase().as_str() {
        "window" | "bg" => theme.window,
        "surface" => theme.surface,
        "elevated" | "card" => theme.elevated,
        "accent" => theme.accent,
        "accent_hover" => theme.accent_hover,
        "danger" => theme.danger,
        "success" => theme.success,
        "warning" => theme.warning,
        "text" => theme.text,
        "muted" => theme.muted,
        other => Color::parse(other).unwrap_or(theme.window),
    }
}

/// Builds a [`Background`] from a parsed spec. `Custom` specs return `None`
/// here; the runtime resolves them through its custom-background registry.
///
/// # Errors
/// Returns a message when the referenced file cannot be opened.
pub fn build(
    spec: &BackgroundSpec,
    options: BackgroundOptions,
    theme: &Theme,
) -> Result<Box<dyn Background>, String> {
    match spec {
        BackgroundSpec::Solid(value) => Ok(Box::new(SolidBackground(resolve_color(value, theme)))),
        BackgroundSpec::Gradient { stops, angle } => {
            let colors: Vec<(f32, Color)> = stops
                .iter()
                .enumerate()
                .map(|(index, stop)| {
                    let position = if stops.len() <= 1 {
                        0.0
                    } else {
                        index as f32 / (stops.len() - 1) as f32
                    };
                    (position, resolve_color(stop, theme))
                })
                .collect();
            Ok(Box::new(GradientBackground::stops(colors, *angle)))
        }
        BackgroundSpec::Image(path) => {
            ensure_file(path)?;
            Ok(Box::new(
                ImageBackground::new(path)
                    .fit(options.fit)
                    .opacity(options.opacity)
                    .blur(options.blur),
            ))
        }
        BackgroundSpec::Svg(path) => {
            ensure_file(path)?;
            #[cfg(feature = "svg")]
            {
                Ok(Box::new(
                    SvgBackground::new(path)
                        .fit(options.fit)
                        .opacity(options.opacity)
                        .blur(options.blur),
                ))
            }
            #[cfg(not(feature = "svg"))]
            {
                Err(format!("`svg:{path}` needs the `svg` feature"))
            }
        }
        BackgroundSpec::Video(path) => {
            ensure_file(path)?;
            Ok(Box::new(
                VideoBackground::new(path)
                    .fit(options.fit)
                    .opacity(options.opacity)
                    .blur(options.blur)
                    .speed(options.speed),
            ))
        }
        BackgroundSpec::Custom(name) => Err(format!("custom background `{name}` must be registered from Rust")),
        BackgroundSpec::Desktop(path) => {
            if !path.is_empty() {
                ensure_file(path)?;
            }
            let blur = if options.blur > 0.0 { options.blur } else { 24.0 };
            Ok(Box::new(
                DesktopBackground::new((!path.is_empty()).then(|| PathBuf::from(path)))
                    .fit(options.fit)
                    .opacity(options.opacity)
                    .blur(blur),
            ))
        }
    }
}

fn ensure_file(path: &str) -> Result<(), String> {
    if Path::new(path).exists() {
        Ok(())
    } else {
        Err(format!("file `{path}` does not exist"))
    }
}

// ---------------------------------------------------------------------------
/// Owns the active window background and rebuilds it when the document,
/// theme, or a `bg:` action asks for a different one.
pub struct BackgroundManager {
    current: Option<Box<dyn Background>>,
    current_key: String,
    document_spec: Option<BackgroundSpec>,
    document_options: BackgroundOptions,
    override_spec: Option<(BackgroundSpec, BackgroundOptions)>,
    base_dir: PathBuf,
    /// True when `set()` installed a ready-made background that bypasses specs.
    direct: bool,
    customs: std::collections::HashMap<String, Box<dyn Fn() -> Box<dyn Background> + Send>>,
    /// Last error produced while building a background, for diagnostics.
    pub last_error: Option<String>,
}

impl Default for BackgroundManager {
    fn default() -> Self {
        Self::new()
    }
}

impl BackgroundManager {
    /// Creates a manager with no background.
    #[must_use]
    pub fn new() -> Self {
        Self {
            current: None,
            current_key: String::new(),
            document_spec: None,
            document_options: BackgroundOptions::default(),
            override_spec: None,
            base_dir: PathBuf::new(),
            direct: false,
            customs: std::collections::HashMap::new(),
            last_error: None,
        }
    }

    /// Registers a named factory for `background="custom:name"`.
    pub fn register_custom<F>(&mut self, name: impl Into<String>, factory: F)
    where
        F: Fn() -> Box<dyn Background> + Send + 'static,
    {
        self.customs.insert(name.into(), Box::new(factory));
        self.current_key.clear();
    }

    /// Reads `background`, `background_fit`, `background_opacity`,
    /// `background_blur` and `background_speed` from the root node.
    pub fn configure_document(&mut self, root: &crate::Node, base_dir: Option<&Path>, theme: &Theme) {
        let spec = root
            .attr("background")
            .and_then(parse_spec);
        let mut options = BackgroundOptions::default();
        if let Some(fit) = root.attr("background_fit") {
            options.fit = Fit::parse(fit);
        }
        if let Ok(Some(opacity)) = root.number_attr("background_opacity") {
            options.opacity = opacity.clamp(0.0, 1.0);
        }
        if let Ok(Some(blur)) = root.number_attr("background_blur") {
            options.blur = blur.max(0.0);
        }
        if let Ok(Some(speed)) = root.number_attr("background_speed") {
            options.speed = speed.max(0.05);
        }
        let _ = theme;
        let base = base_dir.map(Path::to_path_buf).unwrap_or_default();
        if self.document_spec != spec
            || self.document_options.fit != options.fit
            || (self.document_options.opacity - options.opacity).abs() > 0.001
            || (self.document_options.blur - options.blur).abs() > 0.001
            || (self.document_options.speed - options.speed).abs() > 0.001
            || self.base_dir != base
        {
            self.document_spec = spec;
            self.document_options = options;
            self.base_dir = base;
            self.current_key.clear();
        }
    }

    /// Replaces the document background with an explicit spec at runtime.
    pub fn set_spec(&mut self, spec: Option<BackgroundSpec>, options: BackgroundOptions) {
        self.direct = false;
        self.override_spec = spec.map(|spec| (spec, options));
        self.current_key.clear();
    }

    /// Uses a ready-made background, bypassing the spec system. It stays
    /// installed across theme changes and document reloads until [`Self::set_spec`],
    /// [`Self::clear`] or another [`Self::set`] replaces it.
    pub fn set(&mut self, background: Box<dyn Background>) {
        self.override_spec = None;
        self.direct = true;
        self.current_key = format!("direct:{}", background.label());
        self.current = Some(background);
    }

    /// Removes the background.
    pub fn clear(&mut self) {
        self.override_spec = Some((
            BackgroundSpec::Solid("none".into()),
            BackgroundOptions::default(),
        ));
        self.document_spec = None;
        self.direct = false;
        self.current_key.clear();
    }

    /// Whether a background is configured (not a plain color).
    #[must_use]
    pub fn has_background(&self) -> bool {
        if self.direct {
            return true;
        }
        let spec = if let Some((spec, _)) = &self.override_spec {
            Some(spec)
        } else {
            self.document_spec.as_ref()
        };
        match spec {
            None => false,
            Some(BackgroundSpec::Solid(value)) => !is_blank(value),
            Some(_) => true,
        }
    }

    /// True when `value` names an explicit "no background" sentinel.
    fn blank_spec(spec: &BackgroundSpec) -> bool {
        matches!(spec, BackgroundSpec::Solid(value) if is_blank(value))
    }

    /// Name of the active background kind.
    #[must_use]
    pub fn label(&self) -> &str {
        self.current.as_ref().map_or("none", |background| background.label())
    }

    fn resolve_path(&self, path: &str) -> String {
        let raw = Path::new(path);
        if raw.is_absolute() {
            return path.to_owned();
        }
        let joined = self.base_dir.join(raw);
        if joined.exists() {
            joined.to_string_lossy().into_owned()
        } else {
            path.to_owned()
        }
    }

    fn rebuild(&mut self, theme: &Theme) {
        self.current = None;
        self.last_error = None;
        let (spec, options) = if let Some((spec, options)) = &self.override_spec {
            (Some(spec.clone()), *options)
        } else {
            (self.document_spec.clone(), self.document_options)
        };
        let Some(spec) = spec else {
            return;
        };
        let spec = match spec {
            BackgroundSpec::Image(path) => BackgroundSpec::Image(self.resolve_path(&path)),
            BackgroundSpec::Svg(path) => BackgroundSpec::Svg(self.resolve_path(&path)),
            BackgroundSpec::Video(path) => BackgroundSpec::Video(self.resolve_path(&path)),
            BackgroundSpec::Desktop(path) if !path.is_empty() => {
                BackgroundSpec::Desktop(self.resolve_path(&path))
            }
            other => other,
        };
        if let BackgroundSpec::Custom(name) = &spec {
            if let Some(factory) = self.customs.get(name) {
                self.current = Some(factory());
            } else {
                self.last_error = Some(format!("custom background `{name}` is not registered"));
            }
            return;
        }
        match build(&spec, options, theme) {
            Ok(background) => self.current = Some(background),
            Err(error) => {
                eprintln!("better-rsui: background: {error}");
                self.last_error = Some(error);
            }
        }
    }

    /// Paints the background for this frame. Returns whether the background is
    /// animated and wants continuous repaints.
    pub fn paint(
        &mut self,
        ctx: &egui::Context,
        layer: egui::LayerId,
        rect: Rect,
        time: f64,
        delta: f32,
        theme: &Theme,
        theme_epoch: u64,
    ) -> bool {
        if self.direct {
            // A background handed straight to `set()` bypasses the spec system.
            let Some(background) = self.current.as_mut() else {
                return false;
            };
            let painter = ctx.layer_painter(layer).with_clip_rect(rect);
            let mut cx = BackgroundContext {
                ctx,
                painter: &painter,
                rect,
                time,
                delta,
                theme,
            };
            background.paint(&mut cx);
            return background.needs_repaint();
        }
        // The key includes everything that changes how the background looks.
        let (spec, options) = if let Some((spec, options)) = &self.override_spec {
            (Some(spec.clone()), *options)
        } else {
            (self.document_spec.clone(), self.document_options)
        };
        if let Some(spec) = &spec
            && Self::blank_spec(spec)
        {
            // `bg:none` — nothing is painted, so the translucent window fill and
            // whatever sits behind the window (desktop, acrylic) show through.
            self.current = None;
            return false;
        }
        let key = {
            let mut key = format!("{spec:?}|{:?}|{}|{}|{}|{}", options.fit, options.opacity, options.blur, options.speed, self.base_dir.display());
            if matches!(spec, Some(BackgroundSpec::Solid(_)) | Some(BackgroundSpec::Gradient { .. })) {
                // Token colors follow theme changes.
                let _ = std::fmt::Write::write_fmt(&mut key, format_args!("|epoch{theme_epoch}"));
            }
            key
        };
        if key != self.current_key && self.override_spec.is_none() {
            self.current_key = key.clone();
            self.rebuild(theme);
        } else if key != self.current_key {
            self.current_key = key;
            self.rebuild(theme);
        }
        let Some(background) = self.current.as_mut() else {
            return false;
        };
        let painter = ctx.layer_painter(layer).with_clip_rect(rect);
        let mut cx = BackgroundContext {
            ctx,
            painter: &painter,
            rect,
            time,
            delta,
            theme,
        };
        background.paint(&mut cx);
        background.needs_repaint()
    }
}
// MP4 / H.264 streaming source (feature `video`)
// ---------------------------------------------------------------------------

#[cfg(feature = "video")]
struct Mp4Stream {
    /// AVCC samples in decode order.
    samples: Vec<Mp4Sample>,
    /// Decoder state for the current loop.
    decoder: rusty_h264::Decoder,
    /// Next sample to feed.
    cursor: usize,
    /// Samples fed since the last restart (0 means "send SPS/PPS first").
    decoded_in_loop: usize,
    /// Presentation window `(start, end)` of the frame currently on screen.
    shown: Option<(f64, f64)>,
    texture: Option<egui::TextureHandle>,
    intrinsic: Vec2,
    /// NAL length size from `avcC` (usually 4).
    nal_length_size: usize,
    /// SPS/PPS parameter sets in Annex-B form.
    parameter_sets: Vec<u8>,
}

#[cfg(feature = "video")]
struct Mp4Sample {
    bytes: Vec<u8>,
    start_seconds: f64,
    duration_seconds: f64,
}

#[cfg(feature = "video")]
impl Mp4Stream {
    fn open(path: &Path) -> Result<Self, String> {
        use std::io::Cursor;
        let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
        let size = bytes.len() as u64;
        let cursor = Cursor::new(bytes);
        let mut reader = mp4::Mp4Reader::read_header(cursor, size).map_err(|e| e.to_string())?;
        let track = reader
            .tracks()
            .values()
            .find(|track| {
                track
                    .track_type()
                    .map(|t| t == mp4::TrackType::Video)
                    .unwrap_or(false)
            })
            .ok_or_else(|| "no video track".to_owned())?;
        let track_id = track.track_id();
        let timescale = f64::from(track.timescale().max(1));
        let width = track.width() as usize;
        let height = track.height() as usize;
        let avcc = track
            .trak
            .mdia
            .minf
            .stbl
            .stsd
            .avc1
            .as_ref()
            .map(|avc1| avc1.avcc.clone())
            .ok_or_else(|| "track is not H.264 (avc1)".to_owned())?;
        let mut parameter_sets = Vec::new();
        for sps in &avcc.sequence_parameter_sets {
            parameter_sets.extend_from_slice(&[0, 0, 0, 1]);
            parameter_sets.extend_from_slice(&sps.bytes);
        }
        for pps in &avcc.picture_parameter_sets {
            parameter_sets.extend_from_slice(&[0, 0, 0, 1]);
            parameter_sets.extend_from_slice(&pps.bytes);
        }
        let nal_length_size = usize::from(avcc.length_size_minus_one & 3) + 1;
        let count = reader.sample_count(track_id).map_err(|e| e.to_string())?;
        let mut samples = Vec::new();
        for sample_id in 1..=count {
            if let Ok(Some(sample)) = reader.read_sample(track_id, sample_id) {
                samples.push(Mp4Sample {
                    bytes: sample.bytes.to_vec(),
                    start_seconds: sample.start_time as f64 / timescale,
                    duration_seconds: f64::from(sample.duration) / timescale,
                });
            }
        }
        if samples.is_empty() {
            return Err("track has no samples".into());
        }
        Ok(Self {
            samples,
            decoder: rusty_h264::Decoder::new(),
            cursor: 0,
            decoded_in_loop: 0,
            shown: None,
            texture: None,
            intrinsic: egui::vec2(width.max(1) as f32, height.max(1) as f32),
            nal_length_size,
            parameter_sets,
        })
    }

    fn decoded_frames(&self) -> usize {
        self.decoded_in_loop
    }

    fn restart(&mut self) {
        self.cursor = 0;
        self.decoded_in_loop = 0;
        self.decoder = rusty_h264::Decoder::new();
    }

    /// Converts one length-prefixed (AVCC) sample to Annex-B.
    fn annex_b(&self, sample: &Mp4Sample) -> Vec<u8> {
        let data = sample.bytes.as_slice();
        let mut out = Vec::with_capacity(data.len() + 32);
        let n = self.nal_length_size.max(1);
        let mut pos = 0usize;
        while pos + n <= data.len() {
            let mut len = 0usize;
            for byte in &data[pos..pos + n] {
                len = (len << 8) | usize::from(*byte);
            }
            pos += n;
            if len == 0 || pos + len > data.len() {
                break;
            }
            out.extend_from_slice(&[0, 0, 0, 1]);
            out.extend_from_slice(&data[pos..pos + len]);
            pos += len;
        }
        out
    }

    fn total_seconds(&self) -> f64 {
        self.samples
            .last()
            .map_or(0.001, |sample| sample.start_seconds + sample.duration_seconds)
            .max(0.001)
    }

    /// Decodes forward until the frame covering `time` has been uploaded.
    fn advance(&mut self, ctx: &egui::Context, time: f64) {
        let total = self.total_seconds();
        let target = time.rem_euclid(total);
        if self
            .shown
            .is_some_and(|(start, end)| target >= start && target < end)
        {
            return;
        }
        // Jumping backwards (loop wrap or seek) restarts at the first key frame.
        if self.shown.is_some_and(|(start, _)| target < start) {
            self.restart();
        }
        let mut budget = 8usize;
        while budget > 0 {
            budget -= 1;
            if self.cursor >= self.samples.len() {
                if self.decoded_in_loop == 0 {
                    break;
                }
                self.restart();
            }
            let (start, end, annex) = {
                let sample = &self.samples[self.cursor];
                let annex = self.annex_b(sample);
                (
                    sample.start_seconds,
                    sample.start_seconds + sample.duration_seconds.max(1.0 / 240.0),
                    annex,
                )
            };
            let mut payload = Vec::with_capacity(annex.len() + 32);
            if self.decoded_in_loop == 0 {
                payload.extend_from_slice(&self.parameter_sets);
            }
            payload.extend_from_slice(&annex);
            self.cursor += 1;
            self.decoded_in_loop += 1;
            match self.decoder.decode(&payload) {
                Ok(Some(frame)) => {
                    if let Some(rgba) = yuv_to_rgba(&frame) {
                        let image = egui::ColorImage::from_rgba_unmultiplied(
                            [frame.width, frame.height],
                            &rgba,
                        );
                        match &mut self.texture {
                            Some(handle) => handle.set(image, egui::TextureOptions::LINEAR),
                            None => {
                                self.texture = Some(ctx.load_texture(
                                    "better-rsui:video",
                                    image,
                                    egui::TextureOptions::LINEAR,
                                ));
                            }
                        }
                        self.intrinsic =
                            egui::vec2(frame.width as f32, frame.height as f32);
                        self.shown = Some((start, end));
                        if target >= start && target < end {
                            break;
                        }
                    }
                }
                Ok(None) => {}
                Err(error) => {
                    eprintln!("better-rsui: mp4 decode: {error}");
                    self.restart();
                    break;
                }
            }
        }
    }
}

/// Converts a decoded YUV 4:2:0 frame to straight RGBA (BT.601 limited range).
#[cfg(feature = "video")]
fn yuv_to_rgba(frame: &rusty_h264::YuvFrame) -> Option<Vec<u8>> {
    let (w, h) = (frame.width, frame.height);
    if w == 0 || h == 0 {
        return None;
    }
    // `YuvFrame` planes are tight: Y is `w × h`, chroma planes are half size
    // in each dimension.
    let (cw, ch) = (w / 2, h / 2);
    if frame.y.len() < w * h || frame.u.len() < cw * ch || frame.v.len() < cw * ch {
        return None;
    }
    let mut out = vec![255u8; w * h * 4];
    for row in 0..h {
        for col in 0..w {
            let y = f32::from(frame.y[row * w + col]);
            let u = f32::from(frame.u[(row / 2) * cw + col / 2]) - 128.0;
            let v = f32::from(frame.v[(row / 2) * cw + col / 2]) - 128.0;
            let c = (y - 16.0).max(0.0) * 1.164;
            let r = (c + 1.596 * v).clamp(0.0, 255.0) as u8;
            let g = (c - 0.392 * u - 0.813 * v).clamp(0.0, 255.0) as u8;
            let b = (c + 2.017 * u).clamp(0.0, 255.0) as u8;
            let o = (row * w + col) * 4;
            out[o] = r;
            out[o + 1] = g;
            out[o + 2] = b;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_background_specs() {
        assert_eq!(parse_spec("none"), None);
        assert_eq!(
            parse_spec("#102030"),
            Some(BackgroundSpec::Solid("#102030".into()))
        );
        assert_eq!(
            parse_spec("video:clip.mp4"),
            Some(BackgroundSpec::Video("clip.mp4".into()))
        );
        assert_eq!(
            parse_spec("gradient:#111,#222,#333,90"),
            Some(BackgroundSpec::Gradient {
                stops: vec!["#111".into(), "#222".into(), "#333".into()],
                angle: 90.0
            })
        );
        assert_eq!(
            parse_spec("gradient:#111,#222"),
            Some(BackgroundSpec::Gradient {
                stops: vec!["#111".into(), "#222".into()],
                angle: 135.0
            })
        );
    }

    #[test]
    fn fit_cover_center_crops() {
        let rect = Rect::from_min_size(egui::pos2(0.0, 0.0), Vec2::new(200.0, 100.0));
        let laid = fit_rect(rect, Vec2::new(100.0, 100.0), Fit::Cover);
        assert_eq!(laid.dest, rect);
        assert!((laid.uv.min.y - 0.25).abs() < 0.001);
        let laid = fit_rect(rect, Vec2::new(100.0, 100.0), Fit::Contain);
        assert!((laid.dest.width() - 100.0).abs() < 0.001);
    }

    #[test]
    fn blur_softens_a_step() {
        let mut rgba = vec![0u8; 32 * 8 * 4];
        for y in 0..8 {
            for x in 16..32 {
                let o = (y * 32 + x) * 4;
                rgba[o] = 255;
                rgba[o + 3] = 255;
            }
        }
        let blurred = blur_rgba(&rgba, 32, 8, 4);
        assert!(blurred[15 * 4 + 0] > 0, "edge must bleed across the step");
        assert!(blurred[15 * 4] < 255);
    }

    #[test]
    fn large_blur_reports_its_real_size() {
        let rgba = vec![200u8; 64 * 32 * 4];
        let (out, width, height) = blur_rgba_sized(&rgba, 64, 32, 18);
        assert_eq!(out.len(), width * height * 4);
        assert!(width < 64 && height < 32, "large radii work on a downscaled buffer");
    }

    #[test]
    fn desktop_spec_parses_with_and_without_path() {
        assert_eq!(parse_spec("desktop"), Some(BackgroundSpec::Desktop(String::new())));
        assert_eq!(
            parse_spec("desktop:C:\\walls\\a.png"),
            Some(BackgroundSpec::Desktop("C:\\walls\\a.png".to_owned()))
        );
        assert_eq!(parse_spec("wallpaper"), Some(BackgroundSpec::Desktop(String::new())));
    }
}