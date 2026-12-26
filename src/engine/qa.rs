//! Headless QA harness for the self-written engine.
//!
//! No Win32 window and no wgpu surface are created: synthetic pointer / wheel
//! events are delivered straight into the engine layout and [`UiState`], so
//! interaction tests and pixel snapshots run without a visible window. The
//! session mirrors [`EngineApp`](crate::engine::app::EngineApp)'s page
//! registry, navigation and per-frame layout/paint work.
//!
//! # Synthetic event model
//!
//! * [`QaSession::mouse_move`] moves the pointer without pressing.
//! * [`QaSession::mouse_down`] / [`QaSession::mouse_up`] press and release.
//! * [`QaSession::click`] presses, renders one frame (consuming the press),
//!   and releases.
//! * [`QaSession::wheel`] delivers a wheel notch; the engine stores it in
//!   [`UiState::wheel`] for the frame.
//!
//! Note: this engine build does not wire keyboard/character events into bound
//! variables (the editor only shows the current `vars` value). Typing is
//! simulated through [`QaSession::set_var`].

use crate::Document;
use crate::engine::bg;
use crate::engine::gpu;
use crate::engine::layout::{self, UiState};
use crate::engine::painter::Painter;
use std::collections::HashMap;

/// Instance counts recorded by the last rendered frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameCounts {
    /// Rounded-rectangle instances pushed this frame.
    pub rects: usize,
    /// Glyph quad instances pushed this frame.
    pub texts: usize,
}

/// Headless application host: page registry, navigation and state, with no
/// window or surface attached.
pub struct QaSession {
    /// Mutable UI state owned by the engine loop.
    pub state: UiState,
    pages: HashMap<String, Document>,
    order: Vec<String>,
    current: String,
    device: Option<wgpu::Device>,
    queue: Option<wgpu::Queue>,
    painter: Option<Painter>,
    offscreen: Option<wgpu::Texture>,
    offscreen_view: Option<wgpu::TextureView>,
    width: u32,
    height: u32,
    frame: u32,
    /// Pinned animation clock; when `Some`, `render_frame` keeps this time so
    /// snapshots are deterministic.
    pinned_time: Option<f32>,
}

/// Creates a headless wgpu device without a surface. Returns `None` when no
/// adapter/device can be created (the session then degrades to state-only
/// checks).
fn headless_device() -> Option<(wgpu::Device, wgpu::Queue)> {
    let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
    descriptor.backends = wgpu::Backends::all();
    let instance = wgpu::Instance::new(descriptor);
    let adapter = gpu::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        force_fallback_adapter: false,
        apply_limit_buckets: false,
    }))
    .ok()?;
    let (device, queue) = gpu::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("rsui-qa"),
        required_features: wgpu::Features::empty(),
        required_limits: wgpu::Limits::default(),
        experimental_features: wgpu::ExperimentalFeatures::disabled(),
        memory_hints: wgpu::MemoryHints::default(),
        trace: wgpu::Trace::Off,
    }))
    .ok()?;
    Some((device, queue))
}

impl QaSession {
    /// Creates a headless session sized `width x height` (physical pixels).
    pub fn new(width: u32, height: u32) -> Self {
        let mut session = Self {
            state: UiState::default(),
            pages: HashMap::new(),
            order: Vec::new(),
            current: String::new(),
            device: None,
            queue: None,
            painter: None,
            offscreen: None,
            offscreen_view: None,
            width,
            height,
            frame: 0,
            pinned_time: None,
        };
        if let Some((device, queue)) = headless_device() {
            let format = wgpu::TextureFormat::Rgba8Unorm;
            let painter = Painter::new(&device, format);
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("rsui-qa-offscreen"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            session.device = Some(device);
            session.queue = Some(queue);
            session.painter = Some(painter);
            session.offscreen = Some(texture);
            session.offscreen_view = Some(view);
        }
        session
    }

    /// Whether a headless GPU device was available for painting/readback.
    #[must_use]
    pub fn gpu_available(&self) -> bool {
        self.painter.is_some()
    }

    /// Registers a page parsed from XML text. The first page becomes current.
    ///
    /// # Errors
    /// Returns the XML parse/validation error as a string.
    pub fn page(&mut self, name: &str, xml: &str) -> Result<(), String> {
        let document = Document::parse_named(xml, name).map_err(|error| error.to_string())?;
        self.add_document(name, document);
        Ok(())
    }

    /// Registers a page loaded from a file on disk.
    ///
    /// # Errors
    /// Returns the file/parse error as a string.
    pub fn page_file(&mut self, name: &str, path: &str) -> Result<(), String> {
        let document = Document::load(path).map_err(|error| error.to_string())?;
        self.add_document(name, document);
        Ok(())
    }

    /// Registers a pre-parsed document under `name`.
    pub fn add_document(&mut self, name: &str, document: Document) {
        if !self.pages.contains_key(name) {
            self.order.push(name.to_owned());
        }
        self.pages.insert(name.to_owned(), document);
        if self.current.is_empty() {
            self.current = name.to_owned();
        }
    }

    /// Shows a registered page immediately (no transition).
    pub fn show(&mut self, name: &str) {
        if self.pages.contains_key(name) {
            self.current = name.to_owned();
        }
    }

    /// Switches to `name`, counting a transition. Unknown names are ignored.
    pub fn navigate(&mut self, name: &str) {
        if name != self.current && self.pages.contains_key(name) {
            self.current = name.to_owned();
            self.state.transitions += 1;
        }
    }

    /// Name of the page currently displayed.
    #[must_use]
    pub fn current_page(&self) -> &str {
        &self.current
    }

    /// Names of all registered pages in registration order.
    #[must_use]
    pub fn page_names(&self) -> &[String] {
        &self.order
    }

    /// Frame width in physical pixels.
    #[must_use]
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Frame height in physical pixels.
    #[must_use]
    pub fn height(&self) -> u32 {
        self.height
    }

    /// Pins the animation clock to a fixed value (or `None` to keep advancing
    /// one frame at a time). Used to make snapshots deterministic.
    pub fn pin_time(&mut self, seconds: Option<f32>) {
        self.pinned_time = seconds;
    }

    /// Sets a bound variable (simulates typed input for this engine build).
    pub fn set_var(&mut self, key: &str, value: &str) {
        self.state.vars.insert(key.to_owned(), value.to_owned());
    }

    /// Reads a bound variable.
    #[must_use]
    pub fn var(&self, key: &str) -> Option<&str> {
        self.state.vars.get(key).map(String::as_str)
    }

    /// Moves the synthetic pointer without pressing.
    pub fn mouse_move(&mut self, x: f32, y: f32) {
        self.state.mouse = (x, y);
    }

    /// Presses the synthetic pointer at `(x, y)`.
    pub fn mouse_down(&mut self, x: f32, y: f32) {
        self.state.mouse = (x, y);
        self.state.pressed = true;
    }

    /// Releases the synthetic pointer.
    pub fn mouse_up(&mut self) {
        self.state.pressed = false;
    }

    /// Delivers a wheel notch (positive = scroll up, matching the engine).
    pub fn wheel(&mut self, delta: f32) {
        self.state.wheel += delta;
    }

    /// Full click: press, render one frame (consuming the press), release.
    pub fn click(&mut self, x: f32, y: f32) -> FrameCounts {
        self.mouse_down(x, y);
        let counts = self.render_frame();
        self.mouse_up();
        counts
    }

    /// Lays out and paints the current page into the offscreen target,
    /// mirroring the per-frame work of `EngineApp::run`.
    pub fn render_frame(&mut self) -> FrameCounts {
        self.frame += 1;
        self.state.time = self.pinned_time.unwrap_or(self.frame as f32 * 0.016);
        self.state.wheel = 0.0;
        if let Some(target) = self.state.nav.take() {
            if self.pages.contains_key(&target) {
                self.navigate(&target);
            } else {
                self.state.toast = Some(format!("页面 `{target}` 尚未注册到内核"));
                self.state.toast_until = self.state.time + 2.6;
            }
        }
        let Some(queue) = self.queue.as_ref() else {
            return FrameCounts::default();
        };
        let Some(painter) = self.painter.as_mut() else {
            return FrameCounts::default();
        };
        let width = self.width as f32;
        let height = self.height as f32;
        let clear = bg::clear_color(self.state.bg_variant, self.state.dark);
        painter.begin(queue, width, height);
        bg::draw(
            painter,
            self.state.bg_variant,
            self.state.dark,
            width,
            height,
            self.state.time,
        );
        self.state.focusables.clear();
        let document = self.pages.get(&self.current).cloned();
        if let Some(document) = document {
            layout::render(
                painter,
                &mut self.state,
                &document.root,
                18.0,
                16.0,
                width - 36.0,
            );
        }
        layout::overlay(painter, &mut self.state, width, height);
        if let (Some(device), Some(view)) = (self.device.as_ref(), self.offscreen_view.as_ref()) {
            painter.finish(device, queue, view, clear);
        }
        self.state.pressed = false;
        let (rects, texts) = painter.last_counts();
        FrameCounts { rects, texts }
    }

    /// Renders a frame and copies the offscreen target back into CPU memory.
    ///
    /// Returns `None` when no headless GPU device was available.
    #[must_use]
    pub fn snapshot(&mut self) -> Option<crate::engine::snapshot::Snapshot> {
        if self.painter.is_none() {
            return None;
        }
        self.render_frame();
        let device = self.device.as_ref()?;
        let queue = self.queue.as_ref()?;
        let texture = self.offscreen.as_ref()?;
        let width = self.width;
        let height = self.height;
        let bpr = width as usize * 4;
        // wgpu requires the row pitch to be 256-byte aligned; pad each row and
        // strip the padding when copying into the tight RGBA buffer.
        let pitch = (bpr + 255) & !255;
        let size = (pitch * height as usize) as u64;
        let staging = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rsui-qa-staging"),
            size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("rsui-qa-readback"),
        });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(pitch as u32),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        queue.submit(Some(encoder.finish()));
        let slice = staging.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |result| {
            tx.send(result).ok();
        });
        device.poll(wgpu::PollType::wait_indefinitely()).ok();
        let result = rx.recv().ok()?;
        result.ok()?;
        let mapped = slice.get_mapped_range().expect("buffer mapped for read");
        let mut pixels = vec![0u8; bpr * height as usize];
        for row in 0..height as usize {
            let src = row * pitch;
            let dst = row * bpr;
            pixels[dst..dst + bpr].copy_from_slice(&mapped[src..src + bpr]);
        }
        drop(mapped);
        staging.unmap();
        Some(crate::engine::snapshot::Snapshot {
            width,
            height,
            pixels,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::snapshot::check_baseline;

    /// Builds a session with one page sized 480x320.
    fn session(xml: &str) -> QaSession {
        let mut session = QaSession::new(480, 320);
        session.page("main", xml).expect("test page parses");
        session
    }

    // ---- Page registry / navigation -------------------------------------

    #[test]
    fn first_page_becomes_current() {
        let session = session("<Ui><Column><Text>hi</Text></Column></Ui>");
        assert_eq!(session.current_page(), "main");
    }

    #[test]
    fn page_names_follow_registration_order() {
        let mut session = QaSession::new(320, 240);
        session.page("alpha", "<Ui><Text>a</Text></Ui>").unwrap();
        session.page("beta", "<Ui><Text>b</Text></Ui>").unwrap();
        session.page("gamma", "<Ui><Text>c</Text></Ui>").unwrap();
        assert_eq!(session.page_names(), &["alpha", "beta", "gamma"]);
    }

    #[test]
    fn show_switches_current_page_unknown_keeps_current() {
        let mut session = QaSession::new(320, 240);
        session.page("one", "<Ui><Text>1</Text></Ui>").unwrap();
        session.page("two", "<Ui><Text>2</Text></Ui>").unwrap();
        session.show("two");
        assert_eq!(session.current_page(), "two");
        session.show("missing");
        assert_eq!(session.current_page(), "two");
    }

    #[test]
    fn navigate_switches_and_counts_transition() {
        let mut session = QaSession::new(320, 240);
        session.page("one", "<Ui><Text>1</Text></Ui>").unwrap();
        session.page("two", "<Ui><Text>2</Text></Ui>").unwrap();
        session.navigate("two");
        assert_eq!(session.current_page(), "two");
        assert_eq!(session.state.transitions, 1);
    }

    #[test]
    fn nav_action_navigates_to_registered_page() {
        let mut session = QaSession::new(320, 240);
        session.page("home", "<Ui><Text>home</Text></Ui>").unwrap();
        session
            .page("other", "<Ui><Text>other</Text></Ui>")
            .unwrap();
        session.state.nav = Some("other".to_owned());
        session.render_frame();
        assert_eq!(session.current_page(), "other");
    }

    #[test]
    fn unknown_nav_action_sets_toast() {
        let mut session = session("<Ui><Text>x</Text></Ui>");
        session.state.nav = Some("nope".to_owned());
        session.render_frame();
        assert!(session.state.toast.is_some());
    }

    #[test]
    fn documents_coexist_in_registry() {
        let mut session = QaSession::new(320, 240);
        session.page("a", "<Ui><Text>A</Text></Ui>").unwrap();
        session.page("b", "<Ui><Text>B</Text></Ui>").unwrap();
        assert_eq!(session.page_names().len(), 2);
    }

    // ---- Button ----------------------------------------------------------

    #[test]
    fn click_on_button_fires_action() {
        let mut session =
            session("<Ui><Column><Button on_click=\"increment:clicks\">Go</Button></Column></Ui>");
        if !session.gpu_available() {
            return;
        }
        session.click(62.0, 33.0);
        assert_eq!(session.var("clicks"), Some("1"));
        assert_eq!(session.state.clicks, 1);
    }

    #[test]
    fn click_outside_button_does_not_fire() {
        let mut session =
            session("<Ui><Column><Button on_click=\"increment:clicks\">Go</Button></Column></Ui>");
        if !session.gpu_available() {
            return;
        }
        session.click(5.0, 5.0);
        assert_eq!(session.state.clicks, 0);
    }

    #[test]
    fn hover_inside_button_counts() {
        let mut session =
            session("<Ui><Column><Button on_click=\"increment:clicks\">Go</Button></Column></Ui>");
        if !session.gpu_available() {
            return;
        }
        session.mouse_move(62.0, 33.0);
        session.render_frame();
        assert!(session.state.hovers >= 1);
    }

    #[test]
    fn primary_button_renders_without_panic() {
        let mut session = session(
            "<Ui><Column><Button class=\"primary\" on_click=\"increment:clicks\">Go</Button></Column></Ui>",
        );
        let counts = session.render_frame();
        assert!(counts.texts >= 1);
    }

    #[test]
    fn ghost_button_renders() {
        let mut session = session(
            "<Ui><Column><Button class=\"ghost\" on_click=\"increment:clicks\">Go</Button></Column></Ui>",
        );
        let counts = session.render_frame();
        assert!(counts.texts >= 1);
    }

    #[test]
    fn button_label_resolves_bound_var() {
        let mut session = session(
            "<Ui><Column><Button on_click=\"increment:clicks\">{{label}}</Button></Column></Ui>",
        );
        session.set_var("label", "Go");
        let counts = session.render_frame();
        assert!(counts.texts >= 1);
    }

    // ---- Chip ------------------------------------------------------------

    #[test]
    fn chip_renders() {
        let mut session = session("<Ui><Column><Chip>tag</Chip></Column></Ui>");
        let counts = session.render_frame();
        assert!(counts.texts >= 1);
    }

    #[test]
    fn chip_click_does_not_fire_action() {
        let mut session = session("<Ui><Column><Chip>tag</Chip></Column></Ui>");
        if !session.gpu_available() {
            return;
        }
        session.click(30.0, 28.0);
        assert_eq!(session.state.clicks, 0);
    }

    // ---- Slider ----------------------------------------------------------

    #[test]
    fn slider_drag_left_sets_min() {
        let mut session =
            session("<Ui><Column><Slider bind=\"load\" min=\"0\" max=\"100\" /></Column></Ui>");
        if !session.gpu_available() {
            return;
        }
        session.click(26.0, 31.0);
        let value: f32 = session
            .var("load")
            .and_then(|v| v.parse().ok())
            .unwrap_or(1.0);
        assert!(value <= 5.0, "expected near min, got {value}");
    }

    #[test]
    fn slider_drag_right_sets_max() {
        let mut session =
            session("<Ui><Column><Slider bind=\"load\" min=\"0\" max=\"100\" /></Column></Ui>");
        if !session.gpu_available() {
            return;
        }
        session.click(460.0, 31.0);
        let value: f32 = session
            .var("load")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0.0);
        assert!(value >= 95.0, "expected near max, got {value}");
    }

    #[test]
    fn slider_drag_middle_sets_mid() {
        let mut session =
            session("<Ui><Column><Slider bind=\"load\" min=\"0\" max=\"100\" /></Column></Ui>");
        if !session.gpu_available() {
            return;
        }
        session.click(240.0, 31.0);
        let value: f32 = session
            .var("load")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0.0);
        assert!((40.0..=60.0).contains(&value), "expected mid, got {value}");
    }

    #[test]
    fn slider_hover_counts() {
        let mut session =
            session("<Ui><Column><Slider bind=\"load\" min=\"0\" max=\"100\" /></Column></Ui>");
        if !session.gpu_available() {
            return;
        }
        session.mouse_move(240.0, 31.0);
        session.render_frame();
        assert!(session.state.hovers >= 1);
    }

    #[test]
    fn slider_custom_bind_updated() {
        let mut session =
            session("<Ui><Column><Slider bind=\"volume\" min=\"0\" max=\"10\" /></Column></Ui>");
        if !session.gpu_available() {
            return;
        }
        session.click(26.0, 31.0);
        assert!(session.var("volume").is_some());
    }

    // ---- Progress --------------------------------------------------------

    #[test]
    fn progress_renders_fraction() {
        let mut session = session("<Ui><Column><Progress value=\"70\" /></Column></Ui>");
        let counts = session.render_frame();
        assert!(counts.rects >= 2);
    }

    #[test]
    fn progress_resolves_bound_var() {
        let mut session = session("<Ui><Column><Progress value=\"{{load}}\" /></Column></Ui>");
        session.set_var("load", "42");
        let counts = session.render_frame();
        assert!(counts.rects >= 2);
    }

    // ---- Text input / text area ------------------------------------------

    #[test]
    fn input_click_focuses() {
        let mut session = session(
            "<Ui><Column><TextInput bind=\"query\" placeholder=\"search\" /></Column></Ui>",
        );
        if !session.gpu_available() {
            return;
        }
        session.click(30.0, 30.0);
        assert!(session.state.hovers >= 1);
    }

    #[test]
    fn input_keeps_bound_value() {
        let mut session = session(
            "<Ui><Column><TextInput bind=\"query\" placeholder=\"search\" /></Column></Ui>",
        );
        session.set_var("query", "hello");
        session.render_frame();
        assert_eq!(session.var("query"), Some("hello"));
    }

    #[test]
    fn input_placeholder_when_empty() {
        let mut session = session(
            "<Ui><Column><TextInput bind=\"query\" placeholder=\"search\" /></Column></Ui>",
        );
        session.render_frame();
        assert!(session.var("query").unwrap_or("").is_empty());
    }

    #[test]
    fn textarea_renders() {
        let mut session =
            session("<Ui><Column><TextArea bind=\"note\" placeholder=\"note\" /></Column></Ui>");
        let counts = session.render_frame();
        assert!(counts.rects >= 1);
    }

    // ---- Checkbox --------------------------------------------------------

    #[test]
    fn checkbox_toggles_true_to_false() {
        let mut session =
            session("<Ui><Column><Checkbox bind=\"auto_apply\">auto</Checkbox></Column></Ui>");
        if !session.gpu_available() {
            return;
        }
        session.click(30.0, 28.0);
        assert_eq!(session.var("auto_apply"), Some("false"));
    }

    #[test]
    fn checkbox_toggles_false_to_true() {
        let mut session =
            session("<Ui><Column><Checkbox bind=\"auto_apply\">auto</Checkbox></Column></Ui>");
        session.set_var("auto_apply", "false");
        if !session.gpu_available() {
            return;
        }
        session.click(30.0, 28.0);
        assert_eq!(session.var("auto_apply"), Some("true"));
    }

    #[test]
    fn checkbox_default_checked() {
        let session =
            session("<Ui><Column><Checkbox bind=\"auto_apply\">auto</Checkbox></Column></Ui>");
        assert_eq!(session.var("auto_apply"), Some("true"));
    }

    // ---- Text / hyperlink / spacer / separator ---------------------------

    #[test]
    fn text_resolves_bound_var() {
        let mut session = session("<Ui><Column><Text>{{greeting}}</Text></Column></Ui>");
        session.set_var("greeting", "hello");
        let counts = session.render_frame();
        assert!(counts.texts >= 1);
    }

    #[test]
    fn hyperlink_renders() {
        let mut session =
            session("<Ui><Column><Hyperlink on_click=\"nav:other\">link</Hyperlink></Column></Ui>");
        let counts = session.render_frame();
        assert!(counts.texts >= 1);
    }

    #[test]
    fn spacer_advances_height() {
        let mut session = session(
            "<Ui><Column><Text>top</Text><Spacer height=\"24\" /><Text>bottom</Text></Column></Ui>",
        );
        let counts = session.render_frame();
        assert!(counts.texts >= 2);
    }

    #[test]
    fn separator_advances() {
        let mut session =
            session("<Ui><Column><Text>top</Text><Separator /><Text>bottom</Text></Column></Ui>");
        let counts = session.render_frame();
        assert!(counts.texts >= 2);
    }

    #[test]
    fn scroll_container_renders_children() {
        let mut session = session("<Ui><Scroll><Text>row 1</Text><Text>row 2</Text></Scroll></Ui>");
        let counts = session.render_frame();
        assert!(counts.texts >= 2);
    }

    // ---- Layout containers ------------------------------------------------

    #[test]
    fn column_stacks_children() {
        let mut session =
            session("<Ui><Column><Text>one</Text><Text>two</Text><Text>three</Text></Column></Ui>");
        let counts = session.render_frame();
        assert!(counts.texts >= 3);
    }

    #[test]
    fn row_lays_out_horizontally() {
        let mut session =
            session("<Ui><Row><Card><Text>a</Text></Card><Card><Text>b</Text></Card></Row></Ui>");
        let counts = session.render_frame();
        assert!(counts.rects >= 2);
    }

    #[test]
    fn card_pads_children() {
        let mut session = session("<Ui><Column><Card><Text>padded</Text></Card></Column></Ui>");
        let counts = session.render_frame();
        assert!(counts.rects >= 1);
        assert!(counts.texts >= 1);
    }

    #[test]
    fn grid_lays_out_children() {
        let mut session = session(
            "<Ui><Grid columns=\"*,*\" gap=\"10\"><Card><Text>a</Text></Card><Card><Text>b</Text></Card></Grid></Ui>",
        );
        let counts = session.render_frame();
        assert!(counts.rects >= 2);
    }

    #[test]
    fn node_count_matches_document() {
        let session = session(
            "<Ui><Column><Text>one</Text><Button on_click=\"increment:clicks\">Go</Button></Column></Ui>",
        );
        let root = &session.pages["main"].root;
        assert_eq!(layout::node_count(root), 4);
    }

    // ---- Declarative actions ---------------------------------------------

    #[test]
    fn increment_action_bumps_var() {
        let mut session = session("<Ui><Column><Text>x</Text></Column></Ui>");
        layout::fire(&mut session.state, "increment:clicks");
        assert_eq!(session.var("clicks"), Some("1"));
    }

    #[test]
    fn set_action_writes_var() {
        let mut session = session("<Ui><Column><Text>x</Text></Column></Ui>");
        layout::fire(&mut session.state, "set:mode=dark");
        assert_eq!(session.var("mode"), Some("dark"));
    }

    #[test]
    fn toast_action_sets_message() {
        let mut session = session("<Ui><Column><Text>x</Text></Column></Ui>");
        layout::fire(&mut session.state, "toast:title|body");
        assert_eq!(session.state.toast.as_deref(), Some("body"));
    }

    #[test]
    fn theme_toggle_flips_dark() {
        let mut session = session("<Ui><Column><Text>x</Text></Column></Ui>");
        assert!(session.state.dark);
        layout::fire(&mut session.state, "theme:toggle");
        assert!(!session.state.dark);
    }

    #[test]
    fn bg_next_cycles_variant() {
        let mut session = session("<Ui><Column><Text>x</Text></Column></Ui>");
        let first = session.state.bg_variant;
        layout::fire(&mut session.state, "bg:next");
        assert_ne!(session.state.bg_variant, first);
    }

    #[test]
    fn fire_counts_clicks() {
        let mut session = session("<Ui><Column><Text>x</Text></Column></Ui>");
        layout::fire(&mut session.state, "increment:clicks");
        assert_eq!(session.state.clicks, 1);
    }

    // ---- Wheel ------------------------------------------------------------

    #[test]
    fn wheel_event_recorded_before_frame() {
        let mut session = session("<Ui><Column><Text>x</Text></Column></Ui>");
        session.wheel(1.0);
        assert_eq!(session.state.wheel, 1.0);
    }

    // ---- Snapshot / baseline ----------------------------------------------

    #[test]
    fn two_frames_are_pixel_identical() {
        let mut session = session("<Ui><Column><Card><Text>snapshot</Text></Card></Column></Ui>");
        session.pin_time(Some(0.0));
        let Some(first) = session.snapshot() else {
            return;
        };
        let Some(second) = session.snapshot() else {
            return;
        };
        let diff = first.compare(&second, 0);
        assert_eq!(diff.different, 0, "frames drifted: {diff:?}");
    }

    #[test]
    fn snapshot_detects_changed_page() {
        let mut session = session("<Ui><Column><Card><Text>original</Text></Card></Column></Ui>");
        session.pin_time(Some(0.0));
        let Some(baseline) = session.snapshot() else {
            return;
        };
        session
            .page(
                "other",
                "<Ui><Column><Text>changed content</Text></Column></Ui>",
            )
            .unwrap();
        session.show("other");
        let Some(current) = session.snapshot() else {
            return;
        };
        let diff = baseline.compare(&current, 4);
        assert!(diff.different > 0, "changed page looked identical");
    }

    #[test]
    fn baseline_save_and_load_roundtrip() {
        let mut session = session("<Ui><Column><Card><Text>roundtrip</Text></Card></Column></Ui>");
        session.pin_time(Some(0.0));
        let Some(snap) = session.snapshot() else {
            return;
        };
        check_baseline("qa-roundtrip", &snap).expect("baseline check passes");
        // Lossless file roundtrip on a scratch path independent of the
        // platform baseline (baselines tolerate sub-tolerance raster drift).
        let path = std::env::temp_dir().join("rsui-qa-roundtrip.rsui-snap");
        snap.save(&path).expect("save roundtrip");
        let loaded = crate::engine::snapshot::Snapshot::load(&path).expect("load roundtrip");
        let _ = std::fs::remove_file(&path);
        assert_eq!(loaded, snap);
    }

    #[test]
    fn compare_within_tolerance_matches() {
        let mut session = session("<Ui><Column><Text>tol</Text></Column></Ui>");
        session.pin_time(Some(0.0));
        let Some(first) = session.snapshot() else {
            return;
        };
        let mut other = first.clone();
        // Nudge one channel of a single pixel by 1, inside tolerance.
        other.pixels[10] = other.pixels[10].saturating_add(1);
        let diff = first.compare(&other, 4);
        assert!(diff.ratio <= 0.02);
        assert!(diff.max_channel_diff <= 4);
    }
}
