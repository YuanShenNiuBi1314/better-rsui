//! Window lifecycle events, the cross-platform equivalent of WPF's `Window`
//! events (`SizeChanged`, `Activated`, `Deactivated`, `StateChanged`,
//! `Closing`, `DpiChanged`).
//!
//! The events are derived from the platform window through `egui`, so they work
//! on Windows, Linux and macOS with the same API. Each event is also mirrored
//! into state (`window.width`, `window.height`, `window.focused`, `window.state`)
//! so an XML document can react without any Rust code.

use crate::State;
use eframe::egui;
use std::time::Instant;

/// One window lifecycle event.
#[derive(Clone, Debug, PartialEq)]
pub enum WindowEvent {
    /// The client area changed size, in logical pixels.
    Resized {
        /// Width.
        width: f32,
        /// Height.
        height: f32,
    },
    /// The window gained or lost focus.
    Focused(bool),
    /// The window was minimized or restored.
    Minimized(bool),
    /// The window was maximized or restored.
    Maximized(bool),
    /// The operating system requested a close. `true` means the app may close.
    CloseRequested {
        /// Whether the request was allowed to proceed.
        allowed: bool,
    },
    /// The DPI scale factor changed.
    ScaleFactor(f32),
}

impl WindowEvent {
    /// Name mirrored into the `window.*` state keys.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Resized { .. } => "resized",
            Self::Focused(_) => "focus",
            Self::Minimized(_) => "minimized",
            Self::Maximized(_) => "maximized",
            Self::CloseRequested { .. } => "close",
            Self::ScaleFactor(_) => "scale",
        }
    }
}

/// Tracks viewport changes and emits [`WindowEvent`]s exactly once each.
#[derive(Debug, Default)]
pub struct WindowEvents {
    size: Option<egui::Vec2>,
    focused: Option<bool>,
    minimized: Option<bool>,
    maximized: Option<bool>,
    scale: Option<f32>,
    pub(crate) pending: Vec<WindowEvent>,
    last_poll: Option<Instant>,
}

impl WindowEvents {
    /// Creates an empty tracker.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Compares the current viewport against the previous frame.
    ///
    /// Call once per frame; returns only the events that changed this frame.
    pub fn poll(&mut self, context: &egui::Context) -> Vec<WindowEvent> {
        let viewport = context.input(|input| input.viewport().clone());
        let mut events = Vec::new();

        let rect = viewport.inner_rect.unwrap_or(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            context.viewport_rect().size(),
        ));
        let size = rect.size();
        if self.size != Some(size) && size.x > 0.0 && size.y > 0.0 {
            let first = self.size.is_none();
            self.size = Some(size);
            if !first {
                events.push(WindowEvent::Resized {
                    width: size.x,
                    height: size.y,
                });
            }
        }

        let focused_input = viewport
            .focused
            .or_else(|| context.input(|input| Some(input.focused)));
        if let Some(focused) = focused_input
            && self.focused != Some(focused)
        {
            let first = self.focused.is_none();
            self.focused = Some(focused);
            if !first {
                events.push(WindowEvent::Focused(focused));
            }
        }

        if let Some(minimized) = viewport.minimized
            && self.minimized != Some(minimized)
        {
            let first = self.minimized.is_none();
            self.minimized = Some(minimized);
            if !first {
                events.push(WindowEvent::Minimized(minimized));
            }
        }

        if let Some(maximized) = viewport.maximized
            && self.maximized != Some(maximized)
        {
            let first = self.maximized.is_none();
            self.maximized = Some(maximized);
            if !first {
                events.push(WindowEvent::Maximized(maximized));
            }
        }

        let scale = context.pixels_per_point();
        if self.scale != Some(scale) {
            let first = self.scale.is_none();
            self.scale = Some(scale);
            if !first {
                events.push(WindowEvent::ScaleFactor(scale));
            }
        }

        if viewport.close_requested() {
            events.push(WindowEvent::CloseRequested { allowed: true });
        }

        self.last_poll = Some(Instant::now());
        self.pending.extend(events.iter().cloned());
        events
    }

    /// Copies the latest window facts into state so XML can bind to them.
    pub fn mirror_into(&self, state: &mut State) {
        if let Some(size) = self.size {
            state.set("window.width", f64::from(size.x));
            state.set("window.height", f64::from(size.y));
        }
        if let Some(focused) = self.focused {
            state.set("window.focused", focused);
        }
        if let Some(minimized) = self.minimized {
            state.set("window.minimized", minimized);
        }
        if let Some(maximized) = self.maximized {
            state.set("window.maximized", maximized);
        }
    }

    /// Drains every event observed since the last drain, including events from
    /// frames the application did not inspect.
    pub fn drain(&mut self) -> Vec<WindowEvent> {
        std::mem::take(&mut self.pending)
    }

    /// Latest known logical size.
    #[must_use]
    pub fn size(&self) -> Option<egui::Vec2> {
        self.size
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context_with(size: egui::Vec2, focused: bool) -> egui::Context {
        let context = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            focused,
            ..Default::default()
        };
        let mut output = context.run_ui(input, |_| {});
        output.textures_delta.clear();
        output.drop_without_applying_deltas();
        context
    }

    #[test]
    fn first_frame_reports_nothing_then_reports_changes() {
        let mut tracker = WindowEvents::new();
        let context = context_with(egui::vec2(800.0, 600.0), true);
        assert!(
            tracker.poll(&context).is_empty(),
            "baseline frame is silent"
        );

        let resized = context_with(egui::vec2(1024.0, 720.0), true);
        let events = tracker.poll(&resized);
        assert!(
            events
                .iter()
                .any(|event| matches!(event, WindowEvent::Resized { width, height } if (*width - 1024.0).abs() < 0.5 && (*height - 720.0).abs() < 0.5)),
            "expected a resize event, got {events:?}"
        );

        let blurred = context_with(egui::vec2(1024.0, 720.0), false);
        let events = tracker.poll(&blurred);
        assert!(events.contains(&WindowEvent::Focused(false)));
    }

    #[test]
    fn mirrors_window_facts_into_state() {
        let mut tracker = WindowEvents::new();
        let context = context_with(egui::vec2(900.0, 640.0), true);
        tracker.poll(&context);
        let mut state = State::new();
        tracker.mirror_into(&mut state);
        assert_eq!(state.number("window.width"), Some(900.0));
        assert_eq!(state.boolean("window.focused"), Some(true));
    }
}
