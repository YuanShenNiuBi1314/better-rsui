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
pub mod text;
pub mod window;

/// Headless (off-screen) engine tests for WS12 XAML/style verification.
#[cfg(test)]
mod headless;