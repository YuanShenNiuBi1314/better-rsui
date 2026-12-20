//! Image / animation frame model, decoder dispatch, fit layout and background
//! spec parsing for the self-written engine.
//!
//! The CPU-side model is feature-agnostic: the engine-only build compiles this
//! module without the optional `images` / `svg` cargo features. Actual file
//! decoding is selected by the corresponding feature:
//!
//! * `images` — PNG / JPEG / GIF / WebP stills and animated GIF frames via the
//!   `image` crate.
//! * `svg` — SVG rasterisation via `resvg` + `tiny-skia`.
//!
//! MP4 / H.264 decode is recognised by extension but left as a best-effort
//! stub: the `video` feature pulls `mp4` + `rusty_h264`, which are not wired
//! into the engine host in this workflow.
#![allow(unsafe_code)]

use std::path::{Path, PathBuf};

/// One RGBA8 image, top-left row-major, four bytes per pixel.
#[derive(Clone, Debug)]
pub struct RgbaImage {
    /// Image width in pixels.
    pub width: u32,
    /// Image height in pixels.
    pub height: u32,
    /// `width * height * 4` bytes, order `[r, g, b, a]`.
    pub rgba: Vec<u8>,
}

impl RgbaImage {
    /// Constructs an image from raw RGBA bytes (validates length and size).
    pub fn new(width: u32, height: u32, rgba: Vec<u8>) -> Result<Self, String> {
        let expected = (width as usize)
            .saturating_mul(height as usize)
            .saturating_mul(4);
        if rgba.len() != expected {
            return Err(format!(
                "RGBA buffer size {} does not match {width}x{height} ({expected} bytes expected)",
                rgba.len()
            ));
        }
        Ok(Self {
            width,
            height,
            rgba,
        })
    }

    /// Solid-colour image.
    pub fn solid(width: u32, height: u32, color: [u8; 4]) -> Self {
        let mut rgba = Vec::with_capacity((width as usize) * (height as usize) * 4);
        for _ in 0..(width as usize) * (height as usize) {
            rgba.extend_from_slice(&color);
        }
        Self {
            width,
            height,
            rgba,
        }
    }

    /// Generates an image pixel-by-pixel with a procedural generator.
    pub fn from_fn(width: u32, height: u32, f: impl Fn(u32, u32) -> [u8; 4]) -> Self {
        let mut rgba = Vec::with_capacity((width as usize) * (height as usize) * 4);
        for y in 0..height {
            for x in 0..width {
                rgba.extend_from_slice(&f(x, y));
            }
        }
        Self {
            width,
            height,
            rgba,
        }
    }

    /// Pixel dimensions `(width, height)`.
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Reads one pixel; out-of-range coordinates wrap to transparent black.
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        if x >= self.width || y >= self.height {
            return [0, 0, 0, 0];
        }
        let offset = ((y * self.width + x) * 4) as usize;
        [
            self.rgba[offset],
            self.rgba[offset + 1],
            self.rgba[offset + 2],
            self.rgba[offset + 3],
        ]
    }
}

/// One animated frame: an image plus its display delay in milliseconds.
#[derive(Clone, Debug)]
pub struct Frame {
    /// Frame image.
    pub image: RgbaImage,
    /// Display delay in milliseconds.
    pub delay_ms: u32,
}

/// Decoded source: a still image or a sequence of animation frames.
#[derive(Clone, Debug)]
pub enum ImageSource {
    /// A still image.
    Still(RgbaImage),
    /// Animated sequence of frames.
    Animated(Vec<Frame>),
}

impl ImageSource {
    /// Intrinsic dimensions of the first frame.
    pub fn size(&self) -> (u32, u32) {
        match self {
            ImageSource::Still(image) => image.size(),
            ImageSource::Animated(frames) => frames
                .first()
                .map(|frame| frame.image.size())
                .unwrap_or((1, 1)),
        }
    }

    /// Number of frames (1 for a still).
    pub fn frame_count(&self) -> usize {
        match self {
            ImageSource::Still(_) => 1,
            ImageSource::Animated(frames) => frames.len().max(1),
        }
    }
}

/// How an image is scaled into its destination rectangle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Fit {
    /// Scale to cover the whole area, centre-crop the overflow.
    #[default]
    Cover,
    /// Scale to fit inside the area, letterbox the remainder.
    Contain,
    /// Stretch to fill the area, ignoring aspect ratio.
    Stretch,
}

impl Fit {
    /// Parses a `cover` / `contain` / `stretch` token; defaults to `Cover`.
    pub fn parse(spec: &str) -> Self {
        match spec.trim().to_ascii_lowercase().as_str() {
            "contain" => Fit::Contain,
            "stretch" => Fit::Stretch,
            _ => Fit::Cover,
        }
    }
}

/// Result of laying out an image into an area: destination rect + UV rect.
#[derive(Clone, Copy, Debug, Default)]
pub struct LaidOut {
    /// Destination rectangle `[x, y, w, h]` in physical pixels.
    pub dest: [f32; 4],
    /// UV rectangle `[u, v, w, h]` in texel coordinates `0..1`.
    pub uv: [f32; 4],
}

/// Lays out an image of intrinsic size `(iw, ih)` into `area = [x, y, w, h]`.
pub fn fit_rect(area: [f32; 4], img: (u32, u32), fit: Fit) -> LaidOut {
    let [ax, ay, aw, ah] = area;
    let (iw, ih) = img;
    if iw == 0 || ih == 0 || aw <= 0.0 || ah <= 0.0 {
        return LaidOut {
            dest: area,
            uv: [0.0, 0.0, 1.0, 1.0],
        };
    }
    let iw = iw as f32;
    let ih = ih as f32;
    match fit {
        Fit::Stretch => LaidOut {
            dest: area,
            uv: [0.0, 0.0, 1.0, 1.0],
        },
        Fit::Contain => {
            let scale = (aw / iw).min(ah / ih);
            let dw = iw * scale;
            let dh = ih * scale;
            LaidOut {
                dest: [ax + (aw - dw) * 0.5, ay + (ah - dh) * 0.5, dw, dh],
                uv: [0.0, 0.0, 1.0, 1.0],
            }
        }
        Fit::Cover => {
            let scale = (aw / iw).max(ah / ih);
            let dw = iw * scale;
            let dh = ih * scale;
            let dx = ax + (aw - dw) * 0.5;
            let dy = ay + (ah - dh) * 0.5;
            // Centre-crop: only the visible slice of the source is sampled.
            let uv_w = (aw / dw).clamp(0.0, 1.0);
            let uv_h = (ah / dh).clamp(0.0, 1.0);
            LaidOut {
                dest: [dx, dy, dw, dh],
                uv: [(1.0 - uv_w) * 0.5, (1.0 - uv_h) * 0.5, uv_w, uv_h],
            }
        }
    }
}

/// Declarative background description parsed from a `bg:<action>` rest.
#[derive(Clone, Debug, PartialEq)]
pub enum BgSpec {
    /// Built-in procedural variant: 0 aurora, 1 plain, 2 dusk.
    Procedural(u8),
    /// Flat solid colour.
    Solid([f32; 4]),
    /// Multi-stop linear gradient; stops + angle in degrees.
    Gradient {
        stops: Vec<[f32; 4]>,
        angle_deg: f32,
    },
    /// Still image from a file path.
    Image {
        path: String,
        fit: Fit,
    },
    /// SVG rasterised to an image.
    Svg {
        path: String,
        fit: Fit,
    },
    /// Animated GIF / video loop.
    Video {
        path: String,
        fit: Fit,
    },
    /// Named custom renderer registered on the host.
    Custom(String),
    /// No engine-drawn background (desktop passthrough).
    None,
}

/// Parses a colour token (`#rrggbb`, `#rrggbbaa` or a named palette colour).
pub fn parse_color(spec: &str) -> Option<[f32; 4]> {
    crate::engine::layout::color(spec)
}

/// Parses the rest of a `bg:` action into a background spec.
///
/// Accepted forms (after the `bg:` prefix):
/// * `aurora` / `plain` / `dusk`
/// * `image:<path>` / `svg:<path>` / `video:<path>`
/// * `gradient:#color,#color[,#color],<angle>`
/// * `solid:#color`
/// * `custom:<name>`
/// * `none` / `desktop`
///
/// Returns `None` for `next` (cycle) and for unrecognised tokens.
pub fn parse_bg_spec(rest: &str) -> Option<BgSpec> {
    let rest = rest.trim();
    if rest.is_empty() || rest == "next" {
        return None;
    }
    match rest {
        "aurora" => return Some(BgSpec::Procedural(0)),
        "plain" => return Some(BgSpec::Procedural(1)),
        "dusk" => return Some(BgSpec::Procedural(2)),
        "none" | "desktop" => return Some(BgSpec::None),
        _ => {}
    }
    let (kind, arg) = rest.split_once(':').unwrap_or((rest, ""));
    match kind {
        "image" => Some(BgSpec::Image {
            path: arg.trim().to_owned(),
            fit: Fit::Cover,
        }),
        "svg" => Some(BgSpec::Svg {
            path: arg.trim().to_owned(),
            fit: Fit::Cover,
        }),
        "video" => Some(BgSpec::Video {
            path: arg.trim().to_owned(),
            fit: Fit::Cover,
        }),
        "custom" => Some(BgSpec::Custom(arg.trim().to_owned())),
        "solid" | "color" => parse_color(arg.trim()).map(BgSpec::Solid),
        "gradient" => parse_gradient(arg),
        _ => None,
    }
}

/// Parses `#a,#b,#c,140`: comma-separated stops, trailing angle in degrees.
fn parse_gradient(arg: &str) -> Option<BgSpec> {
    let tokens: Vec<&str> = arg.split(',').map(str::trim).filter(|t| !t.is_empty()).collect();
    if tokens.len() < 2 {
        return None;
    }
    let mut angle_deg = 135.0;
    let mut color_tokens = tokens.as_slice();
    if let Some(last) = tokens.last() {
        if let Ok(angle) = last.parse::<f32>() {
            angle_deg = angle;
            color_tokens = &tokens[..tokens.len() - 1];
        }
    }
    let mut stops = Vec::with_capacity(color_tokens.len());
    for token in color_tokens {
        let Some(color) = parse_color(token) else {
            return None;
        };
        stops.push(color);
    }
    if stops.len() < 2 {
        return None;
    }
    Some(BgSpec::Gradient { stops, angle_deg })
}

/// Resolves an asset path against the search order:
/// 1. An absolute path, used as-is.
/// 2. `RSUI_CORE_DIR` env var: `<dir>/assets/<path>`, then `<dir>/<path>`.
/// 3. Current working directory: `./assets/<path>`, then `./<path>`.
///
/// The first existing candidate is returned; if none exists, the
/// `./assets/<path>` candidate is returned so callers get a readable error.
pub fn resolve_asset(path: &str) -> PathBuf {
    let input = path.trim();
    if Path::new(input).is_absolute() {
        return PathBuf::from(input);
    }
    let candidate = |dir: &Path, p: &str| -> PathBuf {
        let with_assets = dir.join("assets").join(p);
        if with_assets.exists() {
            return with_assets;
        }
        let direct = dir.join(p);
        if direct.exists() {
            return direct;
        }
        with_assets
    };
    if let Ok(dir) = std::env::var("RSUI_CORE_DIR") {
        let resolved = candidate(Path::new(&dir), input);
        if resolved.exists() {
            return resolved;
        }
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    candidate(&cwd, input)
}

/// Reads a resolved asset file to bytes.
pub fn load_asset_bytes(path: &str) -> Result<Vec<u8>, String> {
    let resolved = resolve_asset(path);
    std::fs::read(&resolved).map_err(|error| {
        format!("读取 {} 失败: {error}", resolved.display())
    })
}

/// Lowercased file extension of a path (empty when absent).
fn extension(path: &str) -> String {
    Path::new(path)
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

/// True when the path points at an SVG file.
pub fn is_svg(path: &str) -> bool {
    extension(path) == "svg"
}

/// True when the path points at an animated GIF.
pub fn is_gif(path: &str) -> bool {
    extension(path) == "gif"
}

/// True when the path points at an MP4 video.
pub fn is_mp4(path: &str) -> bool {
    let ext = extension(path);
    matches!(ext.as_str(), "mp4" | "m4v" | "mov")
}

/// Decodes an image source from a file path (PNG/JPEG/GIF/WebP still or GIF
/// animation). Compiled in only with the `images` feature; otherwise every
/// call returns an error explaining the feature is disabled.
#[cfg(feature = "images")]
pub fn load_image_source(path: &str) -> Result<ImageSource, String> {
    use image::AnimationDecoder;
    use image::codecs::gif::GifDecoder;

    let resolved = resolve_asset(path);
    let ext = extension(path);
    if ext == "gif" {
        let file = std::fs::File::open(&resolved)
            .map_err(|error| format!("打开 {} 失败: {error}", resolved.display()))?;
        let reader = std::io::BufReader::new(file);
        let decoder = GifDecoder::new(reader)
            .map_err(|error| format!("GIF 解码失败: {error}"))?;
        let frames = decoder
            .into_frames()
            .collect::<image::ImageResult<Vec<_>>>()
            .map_err(|error| format!("GIF 帧解码失败: {error}"))?;
        let mut out = Vec::with_capacity(frames.len());
        for frame in frames {
            let delay = frame.delay();
            let (num, denom) = delay.numer_denom_ms();
            let delay_ms = if denom == 0 {
                100
            } else {
                ((num as f32) / (denom as f32)).round().clamp(0.0, u32::MAX as f32) as u32
            };
            let buffer = frame.into_buffer();
            let (w, h) = buffer.dimensions();
            let raw = buffer.into_raw();
            let image = RgbaImage::new(w, h, raw)?;
            out.push(Frame { image, delay_ms });
        }
        if out.is_empty() {
            return Err("GIF 没有可用帧".to_owned());
        }
        return Ok(ImageSource::Animated(out));
    }
    let image = image::open(&resolved)
        .map_err(|error| format!("解码 {} 失败: {error}", resolved.display()))?
        .to_rgba8();
    let (w, h) = image.dimensions();
    let raw = image.into_raw();
    let still = RgbaImage::new(w, h, raw)?;
    Ok(ImageSource::Still(still))
}

/// Decode fallback: disabled without the `images` feature; always returns an error.
#[cfg(not(feature = "images"))]
pub fn load_image_source(_path: &str) -> Result<ImageSource, String> {
    Err("engine 未启用 `images` feature：图片/GIF 解码不可用（重新构建时加 --features images）".to_owned())
}

/// Rasterises an SVG file to an RGBA image of the given pixel size.
/// Compiled in only with the `svg` feature; otherwise every call returns an error.
#[cfg(feature = "svg")]
pub fn load_svg_image(path: &str, width: u32, height: u32) -> Result<RgbaImage, String> {
    let resolved = resolve_asset(path);
    let bytes = std::fs::read(&resolved)
        .map_err(|error| format!("读取 {} 失败: {error}", resolved.display()))?;
    let tree = resvg::usvg::Tree::from_data(
        &bytes,
        &resvg::usvg::Options::default(),
        &resvg::usvg::Resolvers::default(),
    )
    .map_err(|error| format!("SVG 解析失败: {error}"))?;
    let intrinsic = tree.size();
    let iw = intrinsic.width().max(1.0);
    let ih = intrinsic.height().max(1.0);
    let scale_x = width.max(1) as f32 / iw;
    let scale_y = height.max(1) as f32 / ih;
    let scale = scale_x.max(scale_y).max(0.01);
    let out_w = (iw * scale).ceil().clamp(1.0, 8192.0) as u32;
    let out_h = (ih * scale).ceil().clamp(1.0, 8192.0) as u32;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(out_w, out_h)
        .ok_or_else(|| format!("SVG 光栅化失败: 无法创建 {out_w}x{out_h} 像素图"))?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let rgba = pixmap.take();
    RgbaImage::new(out_w, out_h, rgba)
}

/// Rasterise fallback: disabled without the `svg` feature; always returns an error.
#[cfg(not(feature = "svg"))]
pub fn load_svg_image(_path: &str, _width: u32, _height: u32) -> Result<RgbaImage, String> {
    Err("engine 未启用 `svg` feature：SVG 光栅化不可用（重新构建时加 --features svg）".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_cover_center_crops() {
        // 200x100 area, 100x100 source: cover scales to 200x200, crops top/bottom.
        let laid = fit_rect([0.0, 0.0, 200.0, 100.0], (100, 100), Fit::Cover);
        assert_eq!(laid.dest[2], 200.0);
        assert_eq!(laid.dest[3], 200.0);
        assert!((laid.dest[1] + 50.0).abs() < 0.001);
        assert!((laid.uv[1] - 0.25).abs() < 0.001);
        assert!((laid.uv[3] - 0.5).abs() < 0.001);
    }

    #[test]
    fn fit_contain_letterboxes() {
        let laid = fit_rect([0.0, 0.0, 200.0, 100.0], (100, 100), Fit::Contain);
        assert_eq!(laid.dest[2], 100.0);
        assert_eq!(laid.dest[3], 100.0);
        assert_eq!(laid.uv, [0.0, 0.0, 1.0, 1.0]);
    }

    #[test]
    fn fit_stretch_fills_area() {
        let laid = fit_rect([10.0, 20.0, 160.0, 80.0], (40, 20), Fit::Stretch);
        assert_eq!(laid.dest, [10.0, 20.0, 160.0, 80.0]);
        assert_eq!(laid.uv, [0.0, 0.0, 1.0, 1.0]);
    }

    #[test]
    fn parse_spec_procedural() {
        assert_eq!(parse_bg_spec("aurora"), Some(BgSpec::Procedural(0)));
        assert_eq!(parse_bg_spec("plain"), Some(BgSpec::Procedural(1)));
        assert_eq!(parse_bg_spec("dusk"), Some(BgSpec::Procedural(2)));
        assert_eq!(parse_bg_spec("none"), Some(BgSpec::None));
        assert_eq!(parse_bg_spec("desktop"), Some(BgSpec::None));
        assert_eq!(parse_bg_spec("next"), None);
    }

    #[test]
    fn parse_spec_image_and_video() {
        match parse_bg_spec("image:assets/dusk.png") {
            Some(BgSpec::Image { path, fit }) => {
                assert_eq!(path, "assets/dusk.png");
                assert_eq!(fit, Fit::Cover);
            }
            other => panic!("unexpected {other:?}"),
        }
        match parse_bg_spec("video:assets/aurora.gif") {
            Some(BgSpec::Video { path, .. }) => assert_eq!(path, "assets/aurora.gif"),
            other => panic!("unexpected {other:?}"),
        }
        match parse_bg_spec("svg:assets/bg.svg") {
            Some(BgSpec::Svg { path, .. }) => assert_eq!(path, "assets/bg.svg"),
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(
            parse_bg_spec("custom:stars"),
            Some(BgSpec::Custom("stars".to_owned()))
        );
    }

    #[test]
    fn parse_spec_gradient() {
        let spec = parse_bg_spec("gradient:#0b1020,#1a1442,#0b2f3f,140").unwrap();
        match spec {
            BgSpec::Gradient { stops, angle_deg } => {
                assert_eq!(stops.len(), 3);
                assert!((angle_deg - 140.0).abs() < 0.001);
                assert!(stops[0][0] < 0.1);
            }
            other => panic!("unexpected {other:?}"),
        }
        // Two-stop gradient without angle defaults to 135°.
        let spec = parse_bg_spec("gradient:#1e1b4b,#0f172a").unwrap();
        match spec {
            BgSpec::Gradient { stops, angle_deg } => {
                assert_eq!(stops.len(), 2);
                assert!((angle_deg - 135.0).abs() < 0.001);
            }
            other => panic!("unexpected {other:?}"),
        }
        assert!(parse_bg_spec("gradient:#111").is_none());
    }

    #[test]
    fn procedural_image_roundtrip() {
        let image = RgbaImage::from_fn(2, 2, |x, y| [x as u8, y as u8, 0, 255]);
        assert_eq!(image.size(), (2, 2));
        assert_eq!(image.pixel(0, 0), [0, 0, 0, 255]);
        assert_eq!(image.pixel(1, 1), [1, 1, 0, 255]);
        assert_eq!(image.pixel(2, 0), [0, 0, 0, 0]);
    }

    #[test]
    fn extension_helpers() {
        assert!(is_svg("a/b/bg.svg"));
        assert!(is_gif("loop.gif"));
        assert!(is_mp4("clip.mp4"));
        assert!(!is_svg("photo.png"));
    }

    #[test]
    fn resolve_asset_prefers_env_dir() {
        // Isolated env override: point RSUI_CORE_DIR at the showcase/assets dir
        // inside this copy, then resolve a bare file name.
        let root = std::env::current_dir().unwrap();
        let assets = root.join("showcase").join("assets");
        if !assets.exists() {
            return;
        }
        let previous = std::env::var("RSUI_CORE_DIR").ok();
        // SAFETY: single-threaded test; env restored before returning.
        unsafe {
            std::env::set_var("RSUI_CORE_DIR", root.join("showcase"));
        }
        let resolved = resolve_asset("dusk.png");
        // SAFETY: restored after the probe above.
        unsafe {
            std::env::set_var("RSUI_CORE_DIR", previous.unwrap_or_default());
        }
        assert!(resolved.exists(), "resolved: {}", resolved.display());
        assert_eq!(resolved.file_name().unwrap(), "dusk.png");
    }

    #[cfg(feature = "images")]
    #[test]
    fn decode_png_and_gif_from_showcase() {
        let source = load_image_source("showcase/assets/dusk.png").expect("dusk.png 解码");
        match source {
            ImageSource::Still(image) => {
                assert!(image.width > 0 && image.height > 0);
            }
            other => panic!("expected still image, got {other:?}"),
        }
        let animated = load_image_source("showcase/assets/aurora.gif").expect("GIF 解码");
        match animated {
            ImageSource::Animated(frames) => {
                assert!(!frames.is_empty());
                assert!(frames[0].delay_ms > 0);
            }
            other => panic!("expected animated GIF, got {other:?}"),
        }
    }

    #[cfg(feature = "svg")]
    #[test]
    fn rasterize_svg_from_showcase() {
        let image = load_svg_image("showcase/assets/bg.svg", 800, 600).expect("SVG 光栅化");
        assert!(image.width > 0 && image.height > 0);
        assert_eq!(image.rgba.len(), (image.width * image.height * 4) as usize);
    }
}
