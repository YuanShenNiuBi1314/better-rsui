//! Self-written native core (v0.2): Win32 window + wgpu 30 surface + own
//! instanced 2D painter + GDI glyph atlas + declarative XML layout.
//! No egui / eframe / winit / font crates are involved.
#![allow(unsafe_code)]

pub mod app;
pub mod bg;
pub mod gpu;
pub mod layout;
pub mod painter;
pub mod text;
pub mod window;