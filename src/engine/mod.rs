//! better-rsui's self-written native core: Win32 window, wgpu surface,
//! 2D painter, GDI glyph atlas and a basic declarative layout engine.
//! No egui, eframe, winit or glyph crates are used here.
#![allow(unsafe_code)]

pub mod gpu;
pub mod layout;
pub mod painter;
pub mod text;
pub mod window;