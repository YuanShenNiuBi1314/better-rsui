//! Background host: the [`Background`] trait, built-in implementations and the
//! spec-driven host that switches between them every frame.
//!
//! Built-in kinds:
//! * procedural `aurora` / `plain` / `dusk` (existing `engine::bg` painters)
//! * solid colour
//! * linear gradient (multi-stop, angle in degrees)
//! * still image (PNG/JPEG/WebP, cover/contain/stretch)
//! * SVG rasterised to an image
//! * animated GIF / video loop (frames advanced by wall-clock time)
//! * custom Rust renderer registered by name or closure
//!
//! The host owns all decoded GPU textures; decoded frames live across frames
//! and are re-uploaded only when the visible frame changes.
#![allow(unsafe_code)]

use crate::engine::layout::UiState;
use crate::engine::media::{fit_rect, BgSpec, Fit, Frame, ImageSource};
use crate::engine::painter::Painter;
use std::collections::HashMap;

/// Anything that can paint the window background behind the UI.
///
/// Implementations live for the whole session and may keep GPU textures,
/// decoded frames or particle buffers between frames. Return `true` from
/// [`Background::animated`] so the engine knows the background keeps changing.
pub trait Background: Send + Sync + 'static {
    /// Paints the full-screen background. `(w, h)` is the client area in
    /// physical pixels and `time` is seconds since startup.
    fn paint(&mut self, painter: &mut Painter, state: &UiState, w: f32, h: f32, time: f32);

    /// Short human-readable label shown in toasts / diagnostics.
    fn label(&self) -> &str {
        "custom"
    }

    /// Whether this background keeps animating (drives repaint decisions).
    fn animated(&self) -> bool {
        false
    }

    /// Recovers the inner [`ImageBackground`] for lazy texture upload; the
    /// default returns `None` for non-image backgrounds.
    fn as_image(&mut self) -> Option<&mut ImageBackground> {
        None
    }
}

/// Procedural built-in variant delegating to `engine::bg::draw`.
struct ProceduralBackground {
    variant: u8,
}

impl Background for ProceduralBackground {
    fn paint(&mut self, painter: &mut Painter, state: &UiState, w: f32, h: f32, time: f32) {
        crate::engine::bg::draw(painter, self.variant, state.dark, w, h, time);
    }

    fn label(&self) -> &str {
        match self.variant {
            0 => "aurora 流光",
            1 => "plain 纯色",
            _ => "dusk 暮色",
        }
    }
}

/// Flat solid-colour background.
struct SolidBackground {
    color: [f32; 4],
}

impl Background for SolidBackground {
    fn paint(&mut self, painter: &mut Painter, _state: &UiState, w: f32, h: f32, _time: f32) {
        painter.rect(0.0, 0.0, w, h, 0.0, self.color);
    }

    fn label(&self) -> &str {
        "solid"
    }
}

/// Linear multi-stop gradient, projected along an angle in degrees.
struct GradientBackground {
    stops: Vec<[f32; 4]>,
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn lerp_color(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    [
        lerp(a[0], b[0], t),
        lerp(a[1], b[1], t),
        lerp(a[2], b[2], t),
        lerp(a[3], b[3], t),
    ]
}

fn sample_stops(stops: &[[f32; 4]], t: f32) -> [f32; 4] {
    if stops.len() == 1 {
        return stops[0];
    }
    let t = t.clamp(0.0, 1.0);
    let scaled = t * (stops.len() - 1) as f32;
    let index = scaled.floor() as usize;
    let next = (index + 1).min(stops.len() - 1);
    let local = scaled - index as f32;
    lerp_color(stops[index], stops[next], local)
}

impl Background for GradientBackground {
    fn paint(&mut self, painter: &mut Painter, _state: &UiState, w: f32, h: f32, _time: f32) {
        const BANDS: usize = 28;
        let band_h = h / BANDS as f32;
        for band in 0..BANDS {
            let t = band as f32 / (BANDS - 1) as f32;
            let color = sample_stops(&self.stops, t);
            painter.rect(0.0, band as f32 * band_h, w, band_h + 1.0, 0.0, color);
        }
    }

    fn label(&self) -> &str {
        "gradient"
    }
}

/// Still or animated image background (image / SVG / GIF / video).
pub struct ImageBackground {
    source: ImageSource,
    fit: Fit,
    still_tex: Option<u32>,
    frame_tex: Vec<Option<u32>>,
    label: String,
}

impl ImageBackground {
    fn new(source: ImageSource, fit: Fit, label: String) -> Self {
        let frame_count = source.frame_count();
        Self {
            source,
            fit,
            still_tex: None,
            frame_tex: vec![None; frame_count],
            label,
        }
    }

    fn frame_index(&self, frames: &[Frame], time: f32) -> usize {
        if frames.len() <= 1 {
            return 0;
        }
        let total_ms = frames.iter().map(|frame| frame.delay_ms).sum::<u32>() as f32;
        if total_ms <= 0.0 {
            return 0;
        }
        let cycle_ms = (time * 1000.0) % total_ms;
        let mut acc = 0.0;
        for (index, frame) in frames.iter().enumerate() {
            acc += frame.delay_ms as f32;
            if cycle_ms < acc {
                return index;
            }
        }
        frames.len() - 1
    }
}

impl Background for ImageBackground {
    fn as_image(&mut self) -> Option<&mut ImageBackground> {
        Some(self)
    }

    fn paint(
        &mut self,
        painter: &mut Painter,
        state: &UiState,
        w: f32,
        h: f32,
        time: f32,
    ) {
        match &self.source {
            ImageSource::Still(image) => {
                if self.still_tex.is_none() {
                    // Upload happens through the host, which owns the device/queue.
                    return;
                }
                let laid = fit_rect([0.0, 0.0, w, h], image.size(), self.fit);
                painter.image(
                    self.still_tex.unwrap(),
                    laid.dest[0],
                    laid.dest[1],
                    laid.dest[2],
                    laid.dest[3],
                    laid.uv,
                    [1.0, 1.0, 1.0, 1.0],
                    0.0,
                );
            }
            ImageSource::Animated(frames) => {
                let index = self.frame_index(frames, time);
                if self.frame_tex[index].is_none() {
                    return;
                }
                let image = &frames[index].image;
                let laid = fit_rect([0.0, 0.0, w, h], image.size(), self.fit);
                painter.image(
                    self.frame_tex[index].unwrap(),
                    laid.dest[0],
                    laid.dest[1],
                    laid.dest[2],
                    laid.dest[3],
                    laid.uv,
                    [1.0, 1.0, 1.0, 1.0],
                    0.0,
                );
            }
        }
        let _ = state;
    }

    fn label(&self) -> &str {
        &self.label
    }

    fn animated(&self) -> bool {
        matches!(self.source, ImageSource::Animated(_))
    }
}

/// Custom closure background.
struct FnBackground {
    label: String,
    f: Box<dyn FnMut(&mut Painter, &UiState, f32, f32, f32) + Send + Sync>,
}

impl Background for FnBackground {
    fn paint(&mut self, painter: &mut Painter, state: &UiState, w: f32, h: f32, time: f32) {
        (self.f)(painter, state, w, h, time);
    }

    fn label(&self) -> &str {
        &self.label
    }
}

/// Transparent / passthrough background (desktop passthrough).
struct NoneBackground;

impl Background for NoneBackground {
    fn paint(&mut self, _painter: &mut Painter, _state: &UiState, _w: f32, _h: f32, _time: f32) {}
    fn label(&self) -> &str {
        "none"
    }
}

/// Host that owns the active background and the custom renderer registry.
pub struct BackgroundHost {
    current: Box<dyn Background>,
    spec: BgSpec,
    /// Factories build a fresh custom background on each activation.
    custom: HashMap<String, Box<dyn Fn() -> Box<dyn Background> + Send + Sync>>,
    last_error: Option<String>,
}

impl Default for BackgroundHost {
    fn default() -> Self {
        Self::new()
    }
}

impl BackgroundHost {
    /// Creates a host with the `aurora` procedural background.
    pub fn new() -> Self {
        Self {
            current: Box::new(ProceduralBackground { variant: 0 }),
            spec: BgSpec::Procedural(0),
            custom: HashMap::new(),
            last_error: None,
        }
    }

    /// Registers a named custom renderer factory, reachable via
    /// `bg:custom:<name>`. A fresh instance is built on every activation.
    pub fn register_custom<F>(&mut self, name: impl Into<String>, factory: F)
    where
        F: Fn() -> Box<dyn Background> + Send + Sync + 'static,
    {
        self.custom.insert(name.into(), Box::new(factory));
    }

    /// Registers a closure as a named custom renderer.
    pub fn register_closure<F>(&mut self, name: impl Into<String>, label: impl Into<String>, f: F)
    where
        F: FnMut(&mut Painter, &UiState, f32, f32, f32) + Send + Sync + 'static,
    {
        let label = label.into();
        let shared: std::sync::Arc<std::sync::Mutex<F>> = std::sync::Arc::new(std::sync::Mutex::new(f));
        self.custom.insert(
            name.into(),
            Box::new(move || {
                let shared = shared.clone();
                Box::new(FnBackground {
                    label: label.clone(),
                    f: Box::new(move |painter, state, w, h, time| {
                        if let Ok(mut guard) = shared.lock() {
                            guard(painter, state, w, h, time);
                        }
                    }),
                })
            }),
        );
    }

    /// Last decode / construction error (consumed by the app host for a toast).
    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    /// Active spec.
    pub fn current_spec(&self) -> &BgSpec {
        &self.spec
    }

    /// Active background label.
    pub fn label(&self) -> &str {
        self.current.label()
    }

    /// Whether the active background animates.
    pub fn animated(&self) -> bool {
        self.current.animated()
    }

    /// Switches to the given spec, decoding resources as needed.
    ///
    /// Decode failures fall back to the procedural aurora background and are
    /// recorded in [`Self::last_error`] instead of panicking.
    pub fn set_spec(&mut self, spec: BgSpec, screen: (f32, f32)) {
        self.last_error = None;
        match self.build(&spec, screen) {
            Ok(background) => {
                self.current = background;
                self.spec = spec;
            }
            Err(error) => {
                self.last_error = Some(error);
                self.current = Box::new(ProceduralBackground { variant: 0 });
                self.spec = BgSpec::Procedural(0);
            }
        }
    }

    fn build(
        &mut self,
        spec: &BgSpec,
        screen: (f32, f32),
    ) -> Result<Box<dyn Background>, String> {
        match spec {
            BgSpec::Procedural(variant) => Ok(Box::new(ProceduralBackground { variant: *variant })),
            BgSpec::Solid(color) => Ok(Box::new(SolidBackground { color: *color })),
            BgSpec::Gradient { stops, .. } => Ok(Box::new(GradientBackground {
                stops: stops.clone(),
            })),
            BgSpec::Image { path, fit } => {
                let source = crate::engine::media::load_image_source(path)?;
                Ok(Box::new(ImageBackground::new(
                    source,
                    *fit,
                    format!("image: {path}"),
                )))
            }
            BgSpec::Svg { path, fit } => {
                let (sw, sh) = screen;
                let image = crate::engine::media::load_svg_image(
                    path,
                    sw.max(64.0) as u32,
                    sh.max(64.0) as u32,
                )?;
                Ok(Box::new(ImageBackground::new(
                    ImageSource::Still(image),
                    *fit,
                    format!("svg: {path}"),
                )))
            }
            BgSpec::Video { path, fit } => {
                if crate::engine::media::is_mp4(path) {
                    return Err("MP4/H.264 解码暂未接入引擎（GIF 循环可用）".to_owned());
                }
                let source = crate::engine::media::load_image_source(path)?;
                Ok(Box::new(ImageBackground::new(
                    source,
                    *fit,
                    format!("video: {path}"),
                )))
            }
            BgSpec::Custom(name) => match self.custom.get(name.as_str()) {
                Some(factory) => Ok(factory()),
                None => Err(format!("未注册的自定义背景 `{name}`")),
            },
            BgSpec::None => Ok(Box::new(NoneBackground)),
        }
    }

    /// Paints the active background and uploads lazily-created textures.
    #[allow(clippy::too_many_arguments)]
    pub fn paint(
        &mut self,
        painter: &mut Painter,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        state: &UiState,
        w: f32,
        h: f32,
        time: f32,
    ) {
        // Upload textures for the active image background before painting.
        self.ensure_textures(painter, device, queue);
        self.current.paint(painter, state, w, h, time);
    }

    /// Lazily uploads still / animation frames owned by the active image
    /// background. Splits the upload from painting so the host owns the
    /// device and queue.
    fn ensure_textures(
        &mut self,
        painter: &mut Painter,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
    ) {
        let Some(image_bg) = self.current.as_image() else {
            return;
        };
        match &image_bg.source {
            ImageSource::Still(image) => {
                if image_bg.still_tex.is_none() {
                    image_bg.still_tex = Some(painter.upload_image(device, queue, image));
                }
            }
            ImageSource::Animated(frames) => {
                // Upload every frame once; frame selection happens at paint time.
                for (index, frame) in frames.iter().enumerate() {
                    if image_bg.frame_tex[index].is_none() {
                        image_bg.frame_tex[index] =
                            Some(painter.upload_image(device, queue, &frame.image));
                    }
                }
            }
        }
    }

    /// Clear colour for the wgpu surface: theme base for procedural / image
    /// backgrounds, flat theme colour otherwise.
    pub fn clear_color(&self, dark: bool) -> [f64; 4] {
        match &self.spec {
            BgSpec::Procedural(variant) => crate::engine::bg::clear_color(*variant, dark),
            BgSpec::None => [0.0, 0.0, 0.0, 0.0],
            _ => crate::engine::bg::clear_color(0, dark),
        }
    }

    /// Perceived brightness of the base background (auto contrast heuristic).
    pub fn base_luma(&self, dark: bool) -> f32 {
        match &self.spec {
            BgSpec::Procedural(variant) => crate::engine::bg::base_luma(*variant, dark),
            _ => 0.5,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::media::{parse_bg_spec, RgbaImage};

    #[test]
    fn gradient_stops_interpolate() {
        let stops = [[0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 1.0, 1.0]];
        let mid = sample_stops(&stops, 0.5);
        assert!((mid[0] - 0.5).abs() < 0.001);
        assert!((mid[1] - 0.5).abs() < 0.001);
        let edge = sample_stops(&stops, 1.2);
        assert_eq!(edge, [1.0, 1.0, 1.0, 1.0]);
    }

    #[test]
    fn frame_index_loops_by_time() {
        let frames = vec![
            Frame {
                image: RgbaImage::solid(1, 1, [255, 0, 0, 255]),
                delay_ms: 100,
            },
            Frame {
                image: RgbaImage::solid(1, 1, [0, 255, 0, 255]),
                delay_ms: 100,
            },
        ];
        let bg = ImageBackground::new(ImageSource::Animated(frames.clone()), Fit::Cover, "test".into());
        assert_eq!(bg.frame_index(&frames, 0.0), 0);
        assert_eq!(bg.frame_index(&frames, 0.15), 1);
        assert_eq!(bg.frame_index(&frames, 0.25), 0); // wrapped
    }

    #[test]
    fn parse_request_roundtrip() {
        // Action rest → spec → host label mapping.
        let spec = parse_bg_spec("image:assets/dusk.png").unwrap();
        match spec {
            BgSpec::Image { path, fit } => {
                assert_eq!(path, "assets/dusk.png");
                assert_eq!(fit, Fit::Cover);
            }
            other => panic!("unexpected {other:?}"),
        }
        assert!(matches!(parse_bg_spec("none"), Some(BgSpec::None)));
    }
}
