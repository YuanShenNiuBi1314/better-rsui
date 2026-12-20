#![doc = include_str!("../README.md")]
#![deny(unsafe_code)]

/// Easing functions, transition presets and warped-layer transitions.
pub mod animation;
/// Dynamic window backgrounds: solid, gradient, image, animated GIF/WebP/APNG,
/// SVG, streaming MP4 video and custom closures.
#[cfg(feature = "native")]
pub mod background;
/// Budgeted in-memory page cache: replay recorded shapes to skip the widget
/// tree for unchanged, off-pointer pages.
#[cfg(feature = "native")]
pub mod cache;
/// Automatic high-contrast text outline applied as a paint pass.
#[cfg(feature = "native")]
pub mod contrast;
/// Opt-in event tracing, frame statistics and the frame-time benchmark.
#[cfg(feature = "native")]
pub mod diagnostics;
mod error;
/// Floating overlays (floating balls, docks, HUDs) that never overlap.
#[cfg(feature = "native")]
pub mod floating;
/// System CJK font discovery, so Chinese text renders without embedding a font.
#[cfg(feature = "native")]
pub mod fonts;
/// Dynamic pages discovered from a directory or registered from Rust.
pub mod page;
/// Plugin registry: named seats and custom widgets.
#[cfg(feature = "native")]
pub mod plugin;
/// Opt-in per-phase frame profiler (`BETTER_RSUI_PROFILE=1`).
#[cfg(feature = "native")]
pub mod profile;
/// Native XML widget rendering.
#[cfg(feature = "native")]
pub mod renderer;
/// Native application runtime and `wgpu` launcher.
#[cfg(feature = "native")]
pub mod runtime;
mod state;
/// Native system dialogs, file pickers and desktop notifications.
#[cfg(feature = "system")]
pub mod system;
/// System tray icon, menu and click handling (`tray` feature).
#[cfg(feature = "tray")]
pub mod tray;
mod theme;
/// Theme token (`{ThemeResource …}` / `<Token>`) expansion for XAML markup.
mod themetokens;
/// Window lifecycle events mirrored into reactive state.
#[cfg(feature = "native")]
pub mod window_events;
/// Native window backdrop effects (blur, acrylic, mica) via `window-vibrancy`.
pub mod window_fx;
mod xaml;
mod xml;
mod xmlp;

#[cfg(feature = "native")]
#[doc(hidden)]
pub mod demo;

pub use error::{Error, Result};
#[cfg(feature = "native")]
pub use fonts::{install as install_system_font, install_bytes as install_font_bytes};
pub use page::{Page, PageRegistry, PageSource, PageView, SharedPages, XmlPage};
#[cfg(feature = "native")]
pub use plugin::{
    Contribution, Plugin, Registry, SharedRegistry, WidgetContext, WidgetSpec, shared,
};
#[cfg(feature = "native")]
pub use renderer::{RenderOutput, Renderer};
#[cfg(feature = "native")]
pub use runtime::{AppBuilder, FrameStats, XmlRuntime, run_file, run_xml};
pub use state::{Event, EventKind, State, Value};
#[cfg(feature = "system")]
pub use system::{Level, Request};
pub use theme::{Color, Contrast, Theme, ThemeMode};
#[cfg(feature = "native")]
pub use window_events::{WindowEvent, WindowEvents};
pub use window_fx::Backdrop;
pub use xml::{Document, Node, NodeKind, PseudoState, Selector, StyleRule};
pub mod codegen;

/// Self-written native core (Win32 window + wgpu painter + GDI text).
#[cfg(all(windows, feature = "engine"))]
pub mod engine;
pub mod dynamic;

/// Re-export of the native framework for advanced integrations.
#[cfg(feature = "native")]
pub use eframe;
/// Re-export of the underlying immediate-mode UI crate.
#[cfg(feature = "native")]
pub use eframe::egui;
/// Re-export of the actual GPU API used by the renderer.
#[cfg(feature = "native")]
pub use eframe::wgpu;