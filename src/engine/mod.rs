//! Self-written native core (v0.2): Win32 window + wgpu 30 surface + own
//! instanced 2D painter + GDI glyph atlas + declarative XML layout.
//! No egui / eframe / winit / font crates are involved.
#![allow(unsafe_code)]

pub mod anim;
pub mod app;
pub mod bg;
pub mod bg_host;
pub mod cache;
pub mod controls;
pub mod desktop;
pub mod dynamic;
#[cfg(windows)]
pub mod glass;
#[cfg(unix)]
#[path = "glass_other.rs"]
pub mod glass;
pub mod gpu;
pub mod input;
pub mod layout;
pub mod media;
pub mod painter;
pub mod plugin;
pub mod qa;
pub mod scroll;
pub mod snapshot;
pub mod system;
pub mod perf;
#[cfg(windows)]
pub mod text;
#[cfg(unix)]
#[path = "text_unix.rs"]
pub mod text;
#[cfg(windows)]
pub mod window;
#[cfg(unix)]
#[path = "window_unix.rs"]
pub mod window;

/// Headless (off-screen) engine tests for WS12 XAML/style verification.
#[cfg(test)]
mod headless;