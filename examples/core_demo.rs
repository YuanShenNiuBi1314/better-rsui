//! Demo of better-rsui's self-written engine (no egui / eframe / winit):
//! raw Win32 window -> wgpu surface -> own 2D painter -> GDI glyph atlas ->
//! declarative XML layout of the editor-exported `studio.xml` page.
//!
//! Env vars:
//!   RSUI_CORE_DEMO_MS=<ms>   auto-close after N ms and print frame statistics
//!   RSUI_CORE_DEMO_XML=<p>   load a page file instead of the embedded studio.xml

use better_rsui::Document;
use better_rsui::engine::gpu::Gpu;
use better_rsui::engine::layout::{self, UiState};
use better_rsui::engine::painter::Painter;
use better_rsui::engine::window::{WEvent, Window};

const STUDIO_XML: &str = include_str!("../showcase/pages/studio.xml");

fn main() {
    let document = match std::env::var("RSUI_CORE_DEMO_XML") {
        Ok(path) => Document::load(&path).expect("load page"),
        Err(_) => Document::parse_named(STUDIO_XML, "studio.xml").expect("parse studio.xml"),
    };
    let auto_close_ms: Option<u128> = std::env::var("RSUI_CORE_DEMO_MS")
        .ok()
        .and_then(|value| value.parse().ok());

    let mut window = Window::new("better-rsui · 自研内核 v0（无 egui / winit）", 1180, 780)
        .expect("create window");
    let mut gpu = Gpu::new(
        window.hwnd as isize,
        window.instance as isize,
        window.width,
        window.height,
    )
    .expect("init wgpu");
    println!(
        "engine: adapter={} backend={:?} format={:?}",
        gpu.adapter.get_info().name,
        gpu.adapter.get_info().backend,
        gpu.config.format
    );
    if std::env::var("RSUI_CORE_NOVSYNC").is_ok() {
        gpu.config.present_mode = wgpu::PresentMode::AutoNoVsync;
        gpu.surface.configure(&gpu.device, &gpu.config);
    }
    let format = gpu.config.format;
    let mut painter = Painter::new(&gpu.device, format);
    let mut state = UiState::default();
    let started = std::time::Instant::now();
    let mut frames = 0u32;
    let mut cpu_accum = 0f64;
    let mut present_accum = 0f64;
    let mut empty_acquires = 0u32;

    loop {
        let (events, alive) = window.pump();
        for event in events {
            match event {
                WEvent::Resize(width, height) => gpu.resize(width, height),
                WEvent::MouseMove(x, y) => state.mouse = (x, y),
                WEvent::MouseDown(x, y) => {
                    state.mouse = (x, y);
                    state.pressed = true;
                }
                WEvent::MouseUp(..) | WEvent::Wheel(_) | WEvent::Key(_) | WEvent::Char(_) => {}
            }
        }
        if !alive {
            break;
        }
        if let Some(limit) = auto_close_ms {
            if started.elapsed().as_millis() >= limit {
                break;
            }
        }
        let Some(frame) = gpu.acquire() else {
            empty_acquires += 1;
            std::thread::sleep(std::time::Duration::from_millis(2));
            continue;
        };
        let frame_start = std::time::Instant::now();
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let width = window.width as f32;
        let height = window.height as f32;
        painter.begin(&gpu.queue, width, height);
        // Page background: deep navy with a soft accent glow block at the top.
        painter.rect(0.0, 0.0, width, height, 0.0, [0.039, 0.055, 0.094, 1.0]);
        painter.rect(width * 0.08, -140.0, width * 0.6, 280.0, 140.0, [0.114, 0.169, 0.302, 0.55]);
        layout::render(&mut painter, &mut state, &document.root, 18.0, 16.0, width - 36.0);
        layout::overlay(&mut painter, &mut state, width, height);
        painter.finish(
            &gpu.device,
            &gpu.queue,
            &view,
            [0.039, 0.055, 0.094, 1.0],
        );
        cpu_accum += frame_start.elapsed().as_secs_f64() * 1000.0;
        let present_start = std::time::Instant::now();
        gpu.queue.present(frame);
        present_accum += present_start.elapsed().as_secs_f64() * 1000.0;
        frames += 1;
    }
    if frames > 0 {
        println!(
            "engine: frames={frames} elapsed_ms={} avg_cpu_frame_ms={:.3} avg_present_ms={:.3} empty_acquires={} hovers={} clicks={} mouse=({:.0},{:.0}) toast={:?}",
            started.elapsed().as_millis(),
            cpu_accum / f64::from(frames),
            present_accum / f64::from(frames),
            empty_acquires,
            state.hovers,
            state.clicks,
            state.mouse.0,
            state.mouse.1,
            state.toast
        );
    }
}