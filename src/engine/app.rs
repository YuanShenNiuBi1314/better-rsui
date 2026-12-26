//! Reusable application host for the self-written engine: owns the Win32
//! window, wgpu surface, painter, page registry, transitions, theme and
//! background, so pages are written purely in XML.
#![allow(unsafe_code)]

use crate::Document;
use crate::engine::anim;
use crate::engine::cache::{self, CacheVerdict, PageCache};
use crate::engine::dynamic::DynamicPages;
use crate::engine::bg_host::BackgroundHost;
use crate::engine::desktop::CapturedBackdrop;
use crate::engine::glass;
use crate::engine::gpu::Gpu;
use crate::engine::input::{self, VK_CONTROL, VK_SHIFT};
use crate::engine::layout::{self, UiState};
use crate::engine::media::parse_bg_spec;
use crate::engine::painter::Painter;
use crate::engine::plugin::Plugins;
use crate::engine::system;
use crate::engine::window::{self, WEvent, Window};
use std::collections::{HashMap, HashSet};
use crate::window_fx::Backdrop;
use std::time::Instant;

/// Per-run counters printed by the demo after [`EngineApp::run`] returns.
#[derive(Clone, Copy, Debug, Default)]
pub struct EngineStats {
    pub frames: u32,
    pub elapsed_ms: u128,
    pub avg_cpu_frame_ms: f64,
    pub avg_present_ms: f64,
    /// Average time spent recording the frame (layout + paint list).
    pub avg_ui_ms: f64,
    /// Average time spent uploading instance buffers, encoding and submitting.
    pub avg_gpu_ms: f64,
    /// Average number of rect / glyph instances per frame.
    pub avg_rects: f64,
    pub avg_texts: f64,
    /// Breakdown of `avg_gpu_ms` (atlas sync / buffer writes / pass encode / submit).
    pub avg_atlas_ms: f64,
    pub avg_write_ms: f64,
    pub avg_pass_ms: f64,
    pub avg_submit_ms: f64,
    /// Time spent draining the Win32 message queue and acquiring the next
    /// swap-chain image (this is where vsync waiting shows up).
    pub avg_pump_ms: f64,
    pub avg_acquire_ms: f64,
    pub hovers: u32,
    pub clicks: u32,
    pub transitions: u32,
    pub navigations: u32,
    /// Cumulative time spent parsing XML pages at startup, in milliseconds.
    /// AOT-compiled pages registered through [`EngineApp::page_compiled`]
    /// contribute zero here; only interpreter-registered pages do.
    pub startup_parse_ms: f64,
    /// Page-cache lookups that reused a snapshot (display list replay).
    pub cache_hits: u32,
    /// Page-cache lookups that missed and rendered the page live.
    pub cache_misses: u32,
}

/// Custom overlay hook (`plugin` slot): called every frame after the page,
/// before the toast overlay. `(painter, state, width, height, time)`.
pub type OverlayFn = Box<dyn FnMut(&mut Painter, &mut UiState, f32, f32, f32)>;

struct Transition {
    from: String,
    elapsed: f32,
    duration: f32,
    /// Snapshot of the outgoing page's state (cloned once when the transition
    /// starts, not every frame).
    ghost: UiState,
    /// 转场预设，由目标页面根节点的 `transition` / `animation` 属性解析。
    preset: anim::Transition,
}

/// Page host driving the engine loop.
pub struct EngineApp {
    window: Window,
    gpu: Gpu,
    painter: Painter,
    pub state: UiState,
    pages: HashMap<String, Document>,
    order: Vec<String>,
    current: String,
    transition: Option<Transition>,
    /// Optional per-frame overlay (floating widgets / plugins).
    pub overlay: Option<OverlayFn>,
    /// Installed floating plugins, resolved and drawn every frame.
    pub plugins: Plugins,
    /// System-action hub: background dialogs, notifications and the drop-files
    /// bridge.
    pub sys: system::SysHub,
    /// Runtime pages served by the interpreter first, then hot-swapped from a
    /// background-compiled cdylib snapshot.
    dynamic: DynamicPages,
    /// Background host: procedural / solid / gradient / image / SVG / GIF / custom.
    bg_host: BackgroundHost,
    /// Texture index of the captured blurred wallpaper, if any.
    captured_tex: Option<u32>,
    /// Active compositor backdrop (acrylic / mica / tabbed / blur / none).
    backdrop: Backdrop,
    /// Frosted-card glass mode on/off (mirrors `state.vars["glass"]`).
    glass_on: bool,
    /// Captured + blurred desktop wallpaper painted behind the UI, when the
    /// capture env var enabled it.
    captured: Option<CapturedBackdrop>,
    /// Last backdrop handed to the compositor, so DWM calls are not repeated.
    applied: Option<Backdrop>,
    started: Instant,
    last_frame: Instant,
    auto_close_ms: Option<u128>,
    /// `RSUI_CORE_PERF=<frames>`: run exactly N frames, write a JSON report
    /// (`rsui-engine-perf.json` in `RSUI_CORE_LOG_DIR`) and exit.
    perf_frames: Option<u32>,
    perf_dir: std::path::PathBuf,
    /// `RSUI_CORE_SCALE=<factor>`: extra scale multiplier applied on top of
    /// the root node's `scale` / `font_scale` / `responsive` declarations.
    env_scale: f32,
    /// Cumulative time spent parsing XML at startup, in seconds.
    parse_secs: f64,
    /// Number of pages registered through the interpreter paths (`page`,
    /// `page_file`); compiled pages registered via `page_compiled` are excluded.
    parse_count: u32,
    /// Budgeted LRU display-list cache for steady-state pages.
    cache: PageCache,
    /// Pages whose root node carries `cache="true"`; only these are cached.
    cache_pages: HashSet<String>,
    /// Whether the display-list cache is enabled (disabled by `RSUI_CACHE_OFF=1`).
    cache_enabled: bool,
}

impl EngineApp {
    /// Creates the window, GPU surface and painter.
    pub fn new(title: &str, width: u32, height: u32) -> Option<Self> {
        let backdrop = std::env::var("RSUI_BACKDROP")
            .ok()
            .map_or(Backdrop::None, |value| Backdrop::parse(&value));
        // A compositor backdrop needs a transparent swap chain; the GPU host
        // reads this env var when configuring the surface.
        if backdrop != Backdrop::None {
            // SAFETY: single-threaded startup, no other code reads the var yet.
            unsafe { std::env::set_var("RSUI_TRANSPARENT_SURFACE", "1") };
        }
        let window = Window::new(title, width, height)?;
        let mut gpu = Gpu::new(
            window.hwnd as isize,
            window.instance as isize,
            window.width,
            window.height,
        )
        .ok()?;
        if std::env::var("RSUI_CORE_NOVSYNC").is_ok() {
            gpu.config.present_mode = wgpu::PresentMode::AutoNoVsync;
            gpu.surface.configure(&gpu.device, &gpu.config);
        }
        let format = gpu.config.format;
        let mut painter = Painter::new(&gpu.device, format);
        let tint = [34u8, 42, 66, 140];
        let captured = if std::env::var("RSUI_BLUR_CAPTURE").is_ok() {
            crate::engine::desktop::capture_blurred(320, 180, 6.0)
        } else {
            None
        };
        let mut captured_tex = None;
        if let Some(cap) = &captured {
            // WS06's captured wallpaper is uploaded through WS05's RGBA8
            // texture pipeline (unified `Painter::upload_image` / `image`).
            let img = crate::engine::media::RgbaImage {
                width: cap.width,
                height: cap.height,
                rgba: cap.pixels.clone(),
            };
            captured_tex = Some(painter.upload_image(&gpu.device, &gpu.queue, &img));
        }
        if backdrop != Backdrop::None {
            let _ = glass::apply_backdrop(window.hwnd as isize, backdrop, tint);
        }
        let now = Instant::now();
        let auto_close_ms = std::env::var("RSUI_CORE_DEMO_MS")
            .ok()
            .and_then(|value| value.parse().ok());
        let perf_frames = std::env::var("RSUI_CORE_PERF")
            .ok()
            .and_then(|value| value.parse().ok())
            .filter(|value: &u32| *value > 0);
        let perf_dir = std::env::var("RSUI_CORE_LOG_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|_| std::path::PathBuf::from("."));
        let env_scale = std::env::var("RSUI_CORE_SCALE")
            .ok()
            .and_then(|value| value.trim().parse::<f32>().ok())
            .filter(|value| *value > 0.0)
            .unwrap_or(1.0);
        let mut state = UiState::default();
        state.dpi_scale = window::dpi_scale(window.dpi);
        state.viewport = (window.width as f32, window.height as f32);
        let cache_enabled = !matches!(
            std::env::var("RSUI_CACHE_OFF").as_deref(),
            Ok("1" | "true" | "on" | "yes")
        );
        let mut bg_host = BackgroundHost::new();
        // Built-in custom renderer: a twinkling pseudo-random starfield,
        // reachable via `bg:custom:stars`.
        bg_host.register_closure("stars", "星空渲染器", |painter, _state, w, h, time| {
            for i in 0..48u32 {
                let x = ((i * 73) % 100) as f32 / 100.0 * w;
                let y = ((i * 41) % 100) as f32 / 100.0 * h;
                let twinkle = 0.55 + 0.45 * (time * 1.4 + i as f32).sin();
                painter.rect(x, y, 2.0, 2.0, 1.0, [1.0, 1.0, 1.0, twinkle]);
            }
        });
        let mut app = Self {
            window,
            gpu,
            painter,
            state,
            pages: HashMap::new(),
            order: Vec::new(),
            current: String::new(),
            transition: None,
            overlay: None,
            plugins: Plugins::builtin(),
            sys: system::SysHub::new(),
            dynamic: DynamicPages::new(),
            bg_host,
            backdrop,
            glass_on: false,
            captured,
            applied: Some(backdrop),
            captured_tex,
            started: now,
            last_frame: now,
            auto_close_ms,
            perf_frames,
            perf_dir,
            env_scale,
            parse_secs: 0.0,
            parse_count: 0,
            cache: PageCache::new(),
            cache_pages: HashSet::new(),
            cache_enabled,
        };
        app.sys.install_drop_target(app.window.hwnd as isize);
        Some(app)
    }

    /// Current compositor backdrop (acrylic / mica / tabbed / blur / none).
    pub fn backdrop(&self) -> Backdrop {
        self.backdrop
    }

    /// Whether frosted-card glass mode is on.
    pub fn glass_on(&self) -> bool {
        self.glass_on
    }

    /// Which wgpu backend / adapter / present mode the engine ended up on.
    pub fn adapter_info(&self) -> String {
        let info = self.gpu.adapter.get_info();
        format!(
            "backend={:?} adapter={} present={:?}",
            info.backend, info.name, self.gpu.config.present_mode
        )
    }

    /// Registers a page from XML text. The first page becomes the current one.
    ///
    /// This is the interpreter path: the XML is parsed at registration time.
    /// AOT-compiled pages should be registered through [`Self::page_compiled`].
    pub fn page(&mut self, name: &str, xml: &str) -> Result<(), String> {
        let start = Instant::now();
        let document = Document::parse_named(xml, name).map_err(|error| error.to_string())?;
        self.parse_secs += start.elapsed().as_secs_f64();
        self.parse_count += 1;
        self.add_document(name, document);
        Ok(())
    }

    /// Registers a page from a file on disk (parsed at startup).
    pub fn page_file(&mut self, name: &str, path: &str) -> Result<(), String> {
        let start = Instant::now();
        let document = Document::load(path).map_err(|error| error.to_string())?;
        self.parse_secs += start.elapsed().as_secs_f64();
        self.parse_count += 1;
        self.add_document(name, document);
        Ok(())
    }

    /// Registers a pre-parsed document under `name`.
    pub fn add_document(&mut self, name: &str, document: Document) {
        // A hot reload / replacement changes the widget tree, so any cached
        // display list for this page is stale even if the state fingerprint
        // is unchanged.
        self.cache.invalidate(name);
        if !self.pages.contains_key(name) {
            self.order.push(name.to_owned());
        }
        if cache::is_cacheable(&document.root) {
            self.cache_pages.insert(name.to_owned());
        } else {
            self.cache_pages.remove(name);
        }
        self.pages.insert(name.to_owned(), document);
        if self.current.is_empty() {
            self.current = name.to_owned();
        }
    }

    /// Registers an AOT-compiled page: the caller supplies a [`Document`]
    /// produced ahead of time (for example from the codegen-generated
    /// `document()` function). No XML parser runs at startup for this page;
    /// only dynamically registered pages go through the interpreter.
    ///
    /// The document is stored as-is and contributes zero time to the startup
    /// parse statistics.
    pub fn page_compiled(&mut self, name: &str, document: Document) {
        self.add_document(name, document);
    }

    /// Convenience constructor that creates the host and registers several
    /// compiled pages in one call.
    ///
    /// `pages` is an iterator of `(name, document)` pairs; names are owned
    /// strings.
    pub fn from_compiled<I>(title: &str, width: u32, height: u32, pages: I) -> Option<Self>
    where
        I: IntoIterator<Item = (String, Document)>,
    {
        let mut app = Self::new(title, width, height)?;
        for (name, document) in pages {
            app.add_document(&name, document);
        }
        Some(app)
    }

    /// Cumulative XML parsing time recorded so far, in milliseconds.
    ///
    /// Compiled pages registered via [`Self::page_compiled`] add no time;
    /// interpreter pages registered via [`Self::page`] / [`Self::page_file`]
    /// do.
    pub fn startup_parse_ms(&self) -> f64 {
        self.parse_secs * 1000.0
    }

    /// Number of interpreter-registered pages counted toward startup parse.
    pub fn startup_parse_pages(&self) -> u32 {
        self.parse_count
    }

    /// Recursively collects every character used by `node`'s text into `out`.
    fn collect_chars(node: &crate::Node, out: &mut Vec<char>, seen: &mut std::collections::HashSet<char>) {
        for character in node.text.chars() {
            if seen.insert(character) {
                out.push(character);
            }
        }
        for child in &node.children {
            Self::collect_chars(child, out, seen);
        }
    }

    /// Rasterises every glyph used by the registered pages at the sizes the
    /// built-in widgets use, before the first frame. This moves the GDI
    /// shaping work out of the cold frame (T14.3); already-cached glyphs are
    /// no-ops, so calling it again is cheap.
    pub fn prewarm_glyphs(&mut self) {
        let mut chars = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for document in self.pages.values() {
            Self::collect_chars(&document.root, &mut chars, &mut seen);
        }
        if chars.is_empty() {
            return;
        }
        // Regular sizes used by body/tag/headings; bold only for headings and
        // primary buttons, keeping one-time startup GDI work bounded.
        for px in [11u32, 12, 13, 14, 15, 30] {
            self.painter.atlas.prewarm(&chars, px, false);
        }
        for px in [14u32, 30] {
            self.painter.atlas.prewarm(&chars, px, true);
        }
        // Safety-net glyphs that may appear on pages registered later.
        for px in [14u32, 30] {
            self.painter
                .atlas
                .prewarm(crate::engine::text::GlyphAtlas::common_charset(), px, false);
        }
    }

    /// Switches the visible page immediately (no transition).
    pub fn show(&mut self, name: &str) {
        if self.pages.contains_key(name) {
            self.current = name.to_owned();
        }
    }

    /// Name of the page currently displayed.
    pub fn current_page(&self) -> &str {
        &self.current
    }

    /// Names of all registered pages in registration order.
    pub fn page_names(&self) -> &[String] {
        &self.order
    }

    /// Registers a runtime page: it is served by the interpreter immediately,
    /// while a background `rustc --crate-type=cdylib` compile prepares a native
    /// snapshot. When the compile finishes the host hot-swaps the snapshot; if
    /// it fails the interpreted version stays live and a toast is shown.
    ///
    /// `dir` is the working directory for generated sources and libraries; an
    /// empty string selects a per-page subdirectory under the OS temp dir.
    ///
    /// # Errors
    /// Returns the XML/validation error when the markup cannot be parsed.
    pub fn dynamic_page(&mut self, name: &str, xml: &str, dir: &str) -> Result<(), String> {
        let out_dir = compile_output_dir(dir, name);
        let document = self.dynamic.register(name, xml, &out_dir)?;
        self.add_document(name, document);
        Ok(())
    }

    /// Removes a registered page. If it was visible the host switches to the
    /// first remaining page; the process keeps running. Returns `true` if the
    /// page existed.
    pub fn remove_page(&mut self, name: &str) -> bool {
        let existed = self.dynamic.remove(name);
        self.pages.remove(name);
        self.cache.invalidate(name);
        self.order.retain(|entry| entry != name);
        if self.current == name {
            self.current = self.order.first().cloned().unwrap_or_default();
        }
        existed
    }

    /// Re-parses the XML and restarts the background compile for an existing
    /// page, replacing the live document without restarting the process.
    ///
    /// # Errors
    /// Returns the XML/validation error when the markup cannot be parsed.
    pub fn reload_page(&mut self, name: &str, xml: &str, dir: &str) -> Result<(), String> {
        let out_dir = compile_output_dir(dir, name);
        let document = self.dynamic.reload(name, xml, &out_dir)?;
        self.add_document(name, document);
        Ok(())
    }

    /// Access to the background host (custom renderers / active spec).
    pub fn bg_host(&mut self) -> &mut BackgroundHost {
        &mut self.bg_host
    }

    /// Switches pages with a transition. The preset and duration are read from
    /// the target page root's `transition="…"` / `animate="…"` / `duration="…"`
    /// XML attributes (see [`anim::AnimationSpec`]).
    pub fn navigate(&mut self, name: &str) {
        if name != self.current && self.pages.contains_key(name) {
            let spec = self
                .pages
                .get(name)
                .map(|document| anim::AnimationSpec::from_node(&document.root));
            let preset = spec.as_ref().map(|spec| spec.transition).unwrap_or(anim::Transition::None);
            let duration_ms = spec.as_ref().map(|spec| spec.duration_ms).unwrap_or(320);
            self.transition = Some(Transition {
                from: self.current.clone(),
                elapsed: 0.0,
                duration: duration_ms.max(1) as f32 / 1000.0,
                ghost: self.state.clone(),
                preset,
            });
            self.current = name.to_owned();
        }
    }

    /// Runs the event loop until the window closes (or `RSUI_CORE_DEMO_MS` elapses).
    pub fn run(mut self) -> EngineStats {
        let started = self.started;
        let mut frames = 0u32;
        let mut cpu_accum = 0f64;
        let mut present_accum = 0f64;
        let mut ui_accum = 0f64;
        let mut gpu_accum = 0f64;
        let mut rect_accum = 0f64;
        let mut text_accum = 0f64;
        let mut navigations = 0u32;
        let perf_frames = self.perf_frames;
        let nodes = self
            .pages
            .get(&self.current)
            .map(|document| layout::node_count(&document.root))
            .unwrap_or(0);
        let mut ui_samples: Vec<f32> = Vec::new();
        let mut cpu_samples: Vec<f32> = Vec::new();
        let mut gpu_samples: Vec<f32> = Vec::new();
        let mut pump_secs = 0f64;
        let mut acquire_secs = 0f64;
        loop {
            let pump_start = Instant::now();
            let (events, alive) = self.window.pump();
            for event in events {
                match event {
                    WEvent::Resize(width, height) => {
                        self.gpu.resize(width, height);
                        self.state.viewport = (width as f32, height as f32);
                    }
                    WEvent::DpiChanged(dpi, width, height) => {
                        // WM_DPICHANGED: re-derive the DPI scale, reconfigure
                        // the surface for the new physical client size and
                        // update the logical viewport used by responsive layout.
                        self.state.dpi_scale = window::dpi_scale(dpi);
                        self.window.dpi = dpi;
                        self.window.width = width;
                        self.window.height = height;
                        self.gpu.resize(width, height);
                        self.state.viewport = (width as f32, height as f32);
                    }
                    WEvent::MouseMove(x, y) => self.state.mouse = (x, y),
                    WEvent::MouseDown(x, y) => {
                        self.state.mouse = (x, y);
                        self.state.pressed = true;
                        self.state.pointer_down = true;
                    }
                    WEvent::MouseUp(..) => self.state.pointer_down = false,
                    WEvent::RightDown(x, y) => {
                        self.state.mouse = (x, y);
                        self.state.right_pending = Some((x, y));
                    }
                    WEvent::Wheel(delta) => self.state.wheel += delta,
                    WEvent::Key(vk) => {
                        let ctrl = unsafe { window::GetKeyState(VK_CONTROL as i32) } < 0;
                        let shift = unsafe { window::GetKeyState(VK_SHIFT as i32) } < 0;
                        if input::handle_key(&mut self.state, vk, ctrl, shift) {
                            // Commit immediately so the same frame's
                            // sync_from_vars sees the edited text instead of
                            // resetting the editor to the stale bound value.
                            if let Some(bind) = self.state.focus.clone() {
                                input::commit(&mut self.state, &bind);
                            }
                        }
                    }
                    WEvent::Char(ch) => {
                        if input::handle_char(&mut self.state, ch) {
                            if let Some(bind) = self.state.focus.clone() {
                                input::commit(&mut self.state, &bind);
                            }
                        }
                    }
                }
            }
            if !alive {
                break;
            }
            pump_secs += pump_start.elapsed().as_secs_f64();
            if let Some(limit) = self.auto_close_ms {
                if started.elapsed().as_millis() >= limit {
                    break;
                }
            }
            let acquire_start = Instant::now();
            let Some(frame) = self.gpu.acquire() else {
                std::thread::sleep(std::time::Duration::from_millis(2));
                continue;
            };
            acquire_secs += acquire_start.elapsed().as_secs_f64();
            let frame_start = Instant::now();
            let dt = frame_start
                .duration_since(self.last_frame)
                .as_secs_f32()
                .min(0.1);
            self.last_frame = frame_start;
            self.state.time = started.elapsed().as_secs_f32();
            self.state.dt = dt;
            // Scroll inertia: advance every scroll container's spring before
            // layout reads its offset (wheel input is consumed during layout
            // and cleared at the end of the frame).
            self.state.scrolls.step(dt);

            // Navigation requests raised by `nav:<page>` actions.
            if let Some(target) = self.state.nav.take() {
                if target != self.current {
                    if self.pages.contains_key(&target) {
                        navigations += 1;
                        self.navigate(&target);
                    } else {
                        self.state.toast = Some(format!("页面 `{target}` 尚未注册到内核"));
                        self.state.toast_until = self.state.time + 2.6;
                    }
                }
            }

            // Drain plugin register/unregister commands, then record which
            // plugin seat holds the pointer so plugins keep click priority
            // over page controls.
            self.plugins.apply_pending(&mut self.state);
            self.plugins.pre_pass(&mut self.state);

            // Dispatch pending `sys:*` actions, then drain background results
            // and drop-file paths into `vars`.
            for request in std::mem::take(&mut self.state.pending_sys) {
                self.sys.dispatch(&mut self.state, request);
            }
            self.sys.drain(&mut self.state);
            self.sys.collect_drops(&mut self.state);

            // Drain finished background compiles for dynamic pages. A newly
            // installed compiled snapshot changes the widget tree, so the
            // page's cached display list must be rebuilt.
            if self.dynamic.poll(&mut self.state, &mut self.pages) {
                self.cache.clear();
            }

            let view = frame
                .texture
                .create_view(&wgpu::TextureViewDescriptor::default());
            let width = self.window.width as f32;
            let height = self.window.height as f32;
            self.state.viewport = (width, height);
            // Responsive scaling declared on the current page root (`scale`,
            // `font_scale`, `responsive="true"`) × DPI scale × env override.
            let scale = self
                .pages
                .get(&self.current)
                .map_or(1.0, |document| {
                    layout::responsive_scale(&document.root, width, height, self.state.dpi_scale)
                })
                * self.env_scale;
            self.state.scale = scale;
            let margin_x = 18.0 * scale;
            let margin_y = 16.0 * scale;
            let content_width = (width - margin_x * 2.0).max(1.0);


            // Consume a `bg:<...>` action raised by the layout layer.
            if let Some(req) = self.state.bg_request.take() {
                if let Some(spec) = parse_bg_spec(&req) {
                    self.bg_host.set_spec(spec, (width, height));
                }
            }
            if let Some(error) = self.bg_host.last_error() {
                self.state.toast = Some(error.to_owned());
                self.state.toast_until = self.state.time + 2.6;
            }

            let dark = self.state.dark;

            // Sync the compositor backdrop and glass mode declared from XML
            // actions (`backdrop:acrylic`, `glass:on`) into DWM.
            let backdrop = Backdrop::parse(
                self.state
                    .vars
                    .get("backdrop")
                    .map(String::as_str)
                    .unwrap_or(""),
            );
            self.glass_on = self.state
                .vars
                .get("glass")
                .map_or(false, |value| value == "on");
            if Some(backdrop) != self.applied {
                let _ = glass::apply_backdrop(
                    self.window.hwnd as isize,
                    backdrop,
                    [34, 42, 66, 140],
                );
                self.applied = Some(backdrop);
            }
            self.backdrop = backdrop;

            // Rebuild the Tab order from the widgets rendered this frame.
            self.state.focusables.clear();
            let mut clear = self.bg_host.clear_color(dark);
            if backdrop != Backdrop::None {
                // Keep the swap chain transparent so the compositor's blur
                // shows through instead of being covered by an opaque clear.
                clear[3] = 0.0;
            }
            let ui_start = Instant::now();

            self.painter.begin(&self.gpu.queue, width, height);
            let use_captured = self.captured.is_some()
                && self.captured_tex.is_some()
                && backdrop != Backdrop::None;
            if use_captured {
                // Blurred wallpaper stretched over the window, under a soft
                // theme-tint so foreground text keeps contrast.
                if let Some(tex) = self.captured_tex {
                    self.painter.image(
                        tex,
                        0.0,
                        0.0,
                        width,
                        height,
                        [0.0, 0.0, 1.0, 1.0],
                        [1.0, 1.0, 1.0, 0.85],
                        0.0,
                    );
                }
                let tint = if dark {
                    [0.05, 0.07, 0.12, 0.55]
                } else {
                    [0.93, 0.95, 0.99, 0.45]
                };
                self.painter.rect(0.0, 0.0, width, height, 0.0, tint);
            } else {
                self.bg_host.paint(
                    &mut self.painter,
                    &self.gpu.device,
                    &self.gpu.queue,
                    &self.state,
                    width,
                    height,
                    self.state.time,
                );
            }
            // The built-in background always paints an opaque full-screen quad,
            // so the render pass can reuse the previous pixels instead of
            // clearing the whole target (T14.2). Only safe when no compositor
            // transparency / captured backdrop is active and the background
            // variant is a full-screen opaque fill.
            self.painter.covers_screen = !use_captured
                && backdrop == Backdrop::None
                && matches!(
                    self.bg_host.current_spec(),
                    crate::engine::media::BgSpec::Procedural(_)
                        | crate::engine::media::BgSpec::Solid(_)
                        | crate::engine::media::BgSpec::Gradient { .. }
                        | crate::engine::media::BgSpec::Custom(_)
                        | crate::engine::media::BgSpec::None
                );
            self.painter.outline = if self.state.auto_contrast {
                Some(if self.bg_host.base_luma(dark) > 0.5 {
                    [0.05, 0.07, 0.13, 0.55]
                } else {
                    [1.0, 1.0, 1.0, 0.36]
                })
            } else {
                None
            };

            if let Some(transition) = self.transition.as_mut() {
                transition.elapsed += dt;
            }
            let mut finished = false;
            if let Some(transition) = &mut self.transition {
                let progress = (transition.elapsed / transition.duration).clamp(0.0, 1.0);
                let eased = 1.0 - (1.0 - progress).powi(3);
                if progress >= 1.0 {
                    finished = true;
                }
                if let Some(from) = self.pages.get(&transition.from) {
                    self.painter.alpha = (1.0 - eased).max(0.0);
                    layout::render(
                        &mut self.painter,
                        &mut transition.ghost,
                        &from.root,
                        margin_x - width * 0.30 * eased,
                        margin_y,
                        content_width,
                    );
                }
                if let Some(to) = self.pages.get(&self.current) {
                    let transform = transition.preset.transform(progress, width, height);
                    self.painter.alpha = transform.alpha;
                    // Feed scale / rotation / skew / translation into the
                    // painter affine so twist and zoom transitions really move
                    // the glyph and rounded-rect geometry, not just alpha.
                    self.painter.set_transform(
                        transform.scale,
                        transform.rotation,
                        transform.skew,
                        transform.dx,
                        transform.dy,
                    );
                    layout::render(
                        &mut self.painter,
                        &mut self.state,
                        &to.root,
                        margin_x,
                        margin_y,
                        content_width,
                    );
                    self.painter.clear_transform();
                }
                self.painter.alpha = 1.0;
            } else if let Some(document) = self.pages.get(&self.current) {
                // Page display-list cache: while the pointer is over the page
                // hover/press feedback needs real widgets, so render live; in
                // the steady state off-pointer, replay a matching snapshot
                // instead of walking the widget tree.
                let pointer_over = self.state.mouse.0 >= 0.0
                    && self.state.mouse.0 <= width
                    && self.state.mouse.1 >= 0.0
                    && self.state.mouse.1 <= height;
                let cacheable = self.cache_pages.contains(&self.current);
                let fingerprint = cache::fingerprint(&self.state, width, height);
                let verdict = if self.cache_enabled && cacheable && !pointer_over {
                    self.cache.check(&self.current, width, height, fingerprint)
                } else {
                    CacheVerdict::Miss
                };
                match verdict {
                    CacheVerdict::Hit => {
                        if let Some(snapshot) = self.cache.peek(&self.current) {
                            self.painter.replay_commands(&snapshot.commands);
                        }
                    }
                    CacheVerdict::Miss => {
                        layout::render(
                            &mut self.painter,
                            &mut self.state,
                            &document.root,
                            margin_x,
                            margin_y,
                            content_width,
                        );
                        if self.cache_enabled {
                            let commands = self.painter.take_commands();
                            self.cache.store(
                                self.current.clone(),
                                width,
                                height,
                                fingerprint,
                                commands,
                                layout::node_count(&document.root),
                            );
                        } else {
                            self.painter.take_commands();
                        }
                    }
                }
            }
            if finished {
                self.transition = None;
            }
            let time = self.state.time;
            if let Some(overlay) = self.overlay.as_mut() {
                overlay(&mut self.painter, &mut self.state, width, height, time);
            }
            self.plugins.draw_all(&mut self.painter, &mut self.state, width, height);
            layout::overlay(&mut self.painter, &mut self.state, width, height);
            self.state.pressed = false;
            self.state.wheel = 0.0;
            self.state.right_pending = None;
            let ui_ms = ui_start.elapsed().as_secs_f64() * 1000.0;
            ui_accum += ui_ms;

            let gpu_start = Instant::now();
            self.painter
                .finish(&self.gpu.device, &self.gpu.queue, &view, clear);
            let gpu_ms = gpu_start.elapsed().as_secs_f64() * 1000.0;
            gpu_accum += gpu_ms;
            let (rects, texts) = self.painter.last_counts();
            rect_accum += rects as f64;
            text_accum += texts as f64;
            let cpu_ms = frame_start.elapsed().as_secs_f64() * 1000.0;
            cpu_accum += cpu_ms;
            if perf_frames.is_some() {
                ui_samples.push(ui_ms as f32);
                cpu_samples.push(cpu_ms as f32);
                gpu_samples.push(gpu_ms as f32);
            }
            let present_start = Instant::now();
            self.gpu.queue.present(frame);
            present_accum += present_start.elapsed().as_secs_f64() * 1000.0;
            frames += 1;
            if let Some(limit) = perf_frames {
                if frames >= limit {
                    break;
                }
            }
        }
        let count = f64::from(frames.max(1));
        let atlas_ms = self.painter.atlas_secs * 1000.0 / count;
        let write_ms = self.painter.write_secs * 1000.0 / count;
        let pass_ms = self.painter.pass_secs * 1000.0 / count;
        let submit_ms = self.painter.submit_secs * 1000.0 / count;
        let elapsed_ms = started.elapsed().as_millis();
        if perf_frames.is_some() && !cpu_samples.is_empty() {
            let wall_ms = started.elapsed().as_secs_f64() * 1000.0;
            let fps_wall = if wall_ms > 0.0 {
                (frames.saturating_sub(1)) as f64 * 1000.0 / wall_ms
            } else {
                0.0
            };
            let (cache_hits, cache_misses) = self.cache.stats();
            let cache_hit_rate = self.cache.hit_rate();
            let (ui_mean, ui_p50, ui_p95, ui_max) = sample_summary(&ui_samples);
            let (cpu_mean, cpu_p50, cpu_p95, cpu_max) = sample_summary(&cpu_samples);
            let (gpu_mean_s, _, gpu_p95_s, _) = sample_summary(&gpu_samples);
            let join = |values: &[f32]| -> String {
                values
                    .iter()
                    .take(240)
                    .map(|value| format!("{value:.4}"))
                    .collect::<Vec<_>>()
                    .join(",")
            };
            let json = format!(
                "{{\n  \"frames\": {frames},\n  \"nodes\": {nodes},\n  \"ui_ms_mean\": {ui_mean:.4},\n  \"ui_ms_p50\": {ui_p50:.4},\n  \"ui_ms_p95\": {ui_p95:.4},\n  \"ui_ms_max\": {ui_max:.4},\n  \"cpu_ms_mean\": {cpu_mean:.4},\n  \"cpu_ms_p50\": {cpu_p50:.4},\n  \"cpu_ms_p95\": {cpu_p95:.4},\n  \"cpu_ms_max\": {cpu_max:.4},\n  \"gpu_ms_mean\": {gpu_mean_s:.4},\n  \"gpu_ms_p95\": {gpu_p95_s:.4},\n  \"present_ms_mean\": {:.4},\n  \"atlas_ms_mean\": {atlas_ms:.4},\n  \"write_ms_mean\": {write_ms:.4},\n  \"pass_ms_mean\": {pass_ms:.4},\n  \"submit_ms_mean\": {submit_ms:.4},\n  \"pump_ms_mean\": {:.4},\n  \"acquire_ms_mean\": {:.4},\n  \"rects_avg\": {:.1},\n  \"texts_avg\": {:.1},\n  \"wall_ms\": {wall_ms:.2},\n  \"fps_wall\": {fps_wall:.2},\n  \"startup_parse_ms\": {:.4},\n  \"startup_parse_pages\": {},\n  \"cache_hits\": {cache_hits},\n  \"cache_misses\": {cache_misses},\n  \"cache_hit_rate\": {cache_hit_rate:.4},\n  \"ui_samples\": [{}],\n  \"cpu_samples\": [{}]\n}}\n",
                present_accum / count,
                pump_secs * 1000.0 / count,
                acquire_secs * 1000.0 / count,
                rect_accum / count,
                text_accum / count,
                self.startup_parse_ms(),
                self.parse_count,
                join(&ui_samples),
                join(&cpu_samples)
            );
            let path = self.perf_dir.join("rsui-engine-perf.json");
            if let Err(error) = std::fs::write(&path, json) {
                eprintln!("engine: failed to write {}: {error}", path.display());
            } else {
                eprintln!("engine: perf -> {}", path.display());
            }
        }
        let (cache_hits, cache_misses) = self.cache.stats();
        let cache_hits = cache_hits as u32;
        let cache_misses = cache_misses as u32;
        EngineStats {
            frames,
            elapsed_ms,
            avg_cpu_frame_ms: cpu_accum / count,
            avg_present_ms: present_accum / count,
            avg_ui_ms: ui_accum / count,
            avg_gpu_ms: gpu_accum / count,
            avg_rects: rect_accum / count,
            avg_texts: text_accum / count,
            avg_atlas_ms: atlas_ms,
            avg_write_ms: write_ms,
            avg_pass_ms: pass_ms,
            avg_submit_ms: submit_ms,
            avg_pump_ms: pump_secs * 1000.0 / count,
            avg_acquire_ms: acquire_secs * 1000.0 / count,
            hovers: self.state.hovers,
            clicks: self.state.clicks,
            transitions: self.state.transitions,
            navigations,
            startup_parse_ms: self.startup_parse_ms(),
            cache_hits,
            cache_misses,
        }
    }
}

/// Resolves the output directory for a dynamic page's generated source and
/// compiled library. An empty `dir` falls back to a per-page temp subdir.
fn compile_output_dir(dir: &str, name: &str) -> std::path::PathBuf {
    let tag = crate::engine::dynamic::sanitize_tag(name);
    if dir.trim().is_empty() {
        std::env::temp_dir().join("brs-dynamic").join(tag)
    } else {
        std::path::PathBuf::from(dir).join(tag)
    }
}

/// `(mean, p50, p95, max)` of per-frame samples, in milliseconds.
fn sample_summary(samples: &[f32]) -> (f64, f64, f64, f64) {
    if samples.is_empty() {
        return (0.0, 0.0, 0.0, 0.0);
    }
    let mut sorted = samples.to_vec();
    sorted.sort_by(f32::total_cmp);
    let pick = |fraction: f64| -> f64 {
        let index = ((sorted.len() - 1) as f64 * fraction).round() as usize;
        f64::from(sorted[index.min(sorted.len() - 1)])
    };
    let mean = sorted.iter().map(|value| f64::from(*value)).sum::<f64>() / sorted.len() as f64;
    (mean, pick(0.50), pick(0.95), pick(1.0))
}