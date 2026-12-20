//! Reusable application host for the self-written engine: owns the Win32
//! window, wgpu surface, painter, page registry, transitions, theme and
//! background, so pages are written purely in XML.
#![allow(unsafe_code)]

use crate::Document;
use crate::engine::bg;
use crate::engine::gpu::Gpu;
use crate::engine::layout::{self, UiState};
use crate::engine::painter::Painter;
use crate::engine::window::{WEvent, Window};
use std::collections::HashMap;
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
    started: Instant,
    last_frame: Instant,
    auto_close_ms: Option<u128>,
    /// `RSUI_CORE_PERF=<frames>`: run exactly N frames, write a JSON report
    /// (`rsui-engine-perf.json` in `RSUI_CORE_LOG_DIR`) and exit.
    perf_frames: Option<u32>,
    perf_dir: std::path::PathBuf,
}

impl EngineApp {
    /// Creates the window, GPU surface and painter.
    pub fn new(title: &str, width: u32, height: u32) -> Option<Self> {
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
        let painter = Painter::new(&gpu.device, format);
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
        Some(Self {
            window,
            gpu,
            painter,
            state: UiState::default(),
            pages: HashMap::new(),
            order: Vec::new(),
            current: String::new(),
            transition: None,
            overlay: None,
            started: now,
            last_frame: now,
            auto_close_ms,
            perf_frames,
            perf_dir,
        })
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
    pub fn page(&mut self, name: &str, xml: &str) -> Result<(), String> {
        let document = Document::parse_named(xml, name).map_err(|error| error.to_string())?;
        self.add_document(name, document);
        Ok(())
    }

    /// Registers a page from a file on disk (parsed at startup).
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

    /// Switches pages with a slide + fade transition.
    pub fn navigate(&mut self, name: &str) {
        if name != self.current && self.pages.contains_key(name) {
            self.transition = Some(Transition {
                from: self.current.clone(),
                elapsed: 0.0,
                duration: 0.32,
                ghost: self.state.clone(),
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
                    WEvent::Resize(width, height) => self.gpu.resize(width, height),
                    WEvent::MouseMove(x, y) => self.state.mouse = (x, y),
                    WEvent::MouseDown(x, y) => {
                        self.state.mouse = (x, y);
                        self.state.pressed = true;
                    }
                    WEvent::Wheel(delta) => self.state.wheel += delta,
                    WEvent::MouseUp(..) | WEvent::Key(_) | WEvent::Char(_) => {}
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
            self.state.wheel = 0.0;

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

            let view = frame
                .texture
                .create_view(&wgpu::TextureViewDescriptor::default());
            let width = self.window.width as f32;
            let height = self.window.height as f32;
            let dark = self.state.dark;
            let variant = self.state.bg_variant;
            let clear = bg::clear_color(variant, dark);
            let ui_start = Instant::now();

            self.painter.begin(&self.gpu.queue, width, height);
            bg::draw(&mut self.painter, variant, dark, width, height, self.state.time);
            self.painter.outline = if self.state.auto_contrast {
                Some(if bg::base_luma(variant, dark) > 0.5 {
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
                        18.0 - width * 0.30 * eased,
                        16.0,
                        width - 36.0,
                    );
                }
                if let Some(to) = self.pages.get(&self.current) {
                    self.painter.alpha = (eased * 1.5).min(1.0);
                    layout::render(
                        &mut self.painter,
                        &mut self.state,
                        &to.root,
                        18.0 + width * 0.30 * (1.0 - eased),
                        16.0,
                        width - 36.0,
                    );
                }
                self.painter.alpha = 1.0;
            } else if let Some(document) = self.pages.get(&self.current) {
                layout::render(
                    &mut self.painter,
                    &mut self.state,
                    &document.root,
                    18.0,
                    16.0,
                    width - 36.0,
                );
            }
            if finished {
                self.transition = None;
            }
            let time = self.state.time;
            if let Some(overlay) = self.overlay.as_mut() {
                overlay(&mut self.painter, &mut self.state, width, height, time);
            }
            layout::overlay(&mut self.painter, &mut self.state, width, height);
            self.state.pressed = false;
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
                "{{\n  \"frames\": {frames},\n  \"nodes\": {nodes},\n  \"ui_ms_mean\": {ui_mean:.4},\n  \"ui_ms_p50\": {ui_p50:.4},\n  \"ui_ms_p95\": {ui_p95:.4},\n  \"ui_ms_max\": {ui_max:.4},\n  \"cpu_ms_mean\": {cpu_mean:.4},\n  \"cpu_ms_p50\": {cpu_p50:.4},\n  \"cpu_ms_p95\": {cpu_p95:.4},\n  \"cpu_ms_max\": {cpu_max:.4},\n  \"gpu_ms_mean\": {gpu_mean_s:.4},\n  \"gpu_ms_p95\": {gpu_p95_s:.4},\n  \"present_ms_mean\": {:.4},\n  \"atlas_ms_mean\": {atlas_ms:.4},\n  \"write_ms_mean\": {write_ms:.4},\n  \"pass_ms_mean\": {pass_ms:.4},\n  \"submit_ms_mean\": {submit_ms:.4},\n  \"pump_ms_mean\": {:.4},\n  \"acquire_ms_mean\": {:.4},\n  \"rects_avg\": {:.1},\n  \"texts_avg\": {:.1},\n  \"wall_ms\": {wall_ms:.2},\n  \"fps_wall\": {fps_wall:.2},\n  \"ui_samples\": [{}],\n  \"cpu_samples\": [{}]\n}}\n",
                present_accum / count,
                pump_secs * 1000.0 / count,
                acquire_secs * 1000.0 / count,
                rect_accum / count,
                text_accum / count,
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
        }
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