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

const PAGES: [(&str, &str); 6] = [
    ("home", include_str!("../showcase/pages/home.xml")),
    ("theme", include_str!("../showcase/pages/theme.xml")),
    ("motion", include_str!("../showcase/pages/motion.xml")),
    ("heavy", include_str!("../showcase/pages/heavy.xml")),
    ("plugins", include_str!("../showcase/pages/plugins.xml")),
    ("studio", include_str!("../showcase/pages/studio.xml")),
];

fn main() {
    let Some(mut app) = EngineApp::new("better-rsui · 自研内核 v0.2（无 egui / winit）", 1180, 784) else {
        eprintln!("engine: failed to create window/GPU");
        std::process::exit(1);
    };
    for (name, xml) in PAGES {
        if let Err(error) = app.page(name, xml) {
            eprintln!("engine: page `{name}` skipped: {error}");
        }
    }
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
    if std::env::var("RSUI_CORE_LIGHT").is_ok() {
        app.state.dark = false;
    }
    let page_count = app.page_names().len();
    let stats = app.run();
    println!(
        "engine: pages={page_count} frames={} elapsed_ms={} avg_cpu_frame_ms={:.3} avg_present_ms={:.3} hovers={} clicks={} navigations={}",
        stats.frames,
        stats.elapsed_ms,
        stats.avg_cpu_frame_ms,
        stats.avg_present_ms,
        stats.hovers,
        stats.clicks,
        stats.navigations
    );
}