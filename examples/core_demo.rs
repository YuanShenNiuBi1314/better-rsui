//! Demo of better-rsui's self-written engine (no egui / eframe / winit):
//! raw Win32 window -> wgpu surface -> own 2D painter -> GDI glyph atlas ->
//! declarative XML pages with navigation transitions, dark/light theme,
//! animated backgrounds, auto high-contrast text and toast overlays.
//!
//! Env vars:
//!   RSUI_CORE_DEMO_MS=<ms>   auto-close after N ms and print frame statistics
//!   RSUI_CORE_NOVSYNC=1      use non-vsync present mode (frame-rate tests)
//!   RSUI_CORE_DEMO_XML=<p>   load an extra page file and show it first
//!   RSUI_CORE_PAGE=<name>    initial page (home, theme, motion, heavy, plugins, studio)
//!   RSUI_CORE_LIGHT=1        start in light mode

use better_rsui::engine::app::EngineApp;
use better_rsui::engine::perf;

/// Counting global allocator for the hot-path zero-allocation audit (T14.3).
/// Relaxed atomic counters add negligible per-allocation cost; the report is
/// only printed when `RSUI_ALLOC_PROFILE=1` is set.
///
/// Disabled when the `video` feature is on: `rusty_h264` already installs a
/// global allocator, and two `#[global_allocator]` definitions cannot link
/// into the same binary. Engine-only builds keep the counting allocator.
#[cfg(not(feature = "video"))]
#[global_allocator]
static ALLOC: perf::CountingAllocator = perf::CountingAllocator;

#[path = "generated/home_aot.rs"]
mod home_aot;

/// XML-parsed pages registered at startup. The home page is registered from
/// `generated/home_aot.rs` (produced by `cargo run --example aot_export`)
/// through `EngineApp::page_compiled`, so it is served with zero runtime XML
/// parsing and only five pages contribute to `startup_parse_pages`.
const PAGES: [(&str, &str); 5] = [
    ("theme", include_str!("../showcase/pages/theme.xml")),
    ("motion", include_str!("../showcase/pages/motion.xml")),
    ("heavy", include_str!("../showcase/pages/heavy.xml")),
    ("plugins", include_str!("../showcase/pages/plugins.xml")),
    ("studio", include_str!("../showcase/pages/studio.xml")),
];

fn main() {
    // `RSUI_CORE_SIZE=1360x720` overrides the default 1180x784 client size.
    let (width, height) = std::env::var("RSUI_CORE_SIZE")
        .ok()
        .and_then(|spec| {
            let (w, h) = spec.trim().split_once(['x', 'X'])?;
            Some((w.trim().parse::<u32>().ok()?, h.trim().parse::<u32>().ok()?))
        })
        .unwrap_or((1180, 784));
    let Some(mut app) = EngineApp::new("better-rsui · 自研内核 v0.2（无 egui / winit）", width, height) else {
        eprintln!("engine: failed to create window/GPU");
        std::process::exit(1);
    };
    eprintln!("engine: {}", app.adapter_info());
    for (name, xml) in PAGES {
        if let Err(error) = app.page(name, xml) {
            eprintln!("engine: page `{name}` skipped: {error}");
        }
    }
    // AOT-compiled home page: reconstructed from codegen output, no XML parse.
    app.page_compiled("home", home_aot::document());
    let mut custom = false;
    if let Ok(path) = std::env::var("RSUI_CORE_DEMO_XML") {
        match app.page_file("custom", &path) {
            Ok(()) => {
                app.show("custom");
                custom = true;
            }
            Err(error) => eprintln!("engine: custom page failed: {error}"),
        }
    }
    if let Ok(name) = std::env::var("RSUI_CORE_PAGE") {
        app.show(&name);
    } else if !custom {
        app.show("home");
    }
    // Initial values for the showcase bindings that are displayed before any
    // action fires (heavy rows counter, selection chip, filter box).
    app.state.vars.entry("rows".to_owned()).or_insert_with(|| "0".to_owned());
    app.state.vars.entry("picked".to_owned()).or_insert_with(|| "—".to_owned());
    app.state.vars.entry("query".to_owned()).or_insert_with(String::new);
    if std::env::var("RSUI_CORE_LIGHT").is_ok() {
        app.state.dark = false;
    }
    // Rasterise every glyph used by the registered pages before the first
    // frame so the cold frame does not block on GDI shaping (T14.3).
    app.prewarm_glyphs();
    let page_count = app.page_names().len();
    let alloc_before = perf::snapshot();
    let stats = app.run();
    let alloc_after = perf::snapshot();
    let (alloc_count, alloc_bytes) = alloc_before.delta(&alloc_after);
    let alloc_per_frame = if stats.frames > 0 {
        alloc_count as f64 / stats.frames as f64
    } else {
        0.0
    };
    println!(
        "engine: pages={page_count} frames={} elapsed_ms={} avg_cpu_frame_ms={:.3} avg_present_ms={:.3} ui_ms={:.3} gpu_ms={:.3} [atlas={:.3} write={:.3} pass={:.3} submit={:.3}] rects={:.0} texts={:.0} hovers={} clicks={} navigations={}",
        stats.frames,
        stats.elapsed_ms,
        stats.avg_cpu_frame_ms,
        stats.avg_present_ms,
        stats.avg_ui_ms,
        stats.avg_gpu_ms,
        stats.avg_atlas_ms,
        stats.avg_write_ms,
        stats.avg_pass_ms,
        stats.avg_submit_ms,
        stats.avg_rects,
        stats.avg_texts,
        stats.hovers,
        stats.clicks,
        stats.navigations
    );
    if std::env::var("RSUI_ALLOC_PROFILE").is_ok() {
        println!(
            "engine: alloc_profile allocs={alloc_count} live_bytes={alloc_bytes} allocs_per_frame={alloc_per_frame:.2} deallocs={}",
            alloc_after.deallocs
        );
    }
}