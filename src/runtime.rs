//! Native application runtime and `wgpu` launcher.
#![allow(clippy::cast_possible_truncation)] // Logical pixel margins are clamped to i8.

use crate::background::{Background, BackgroundManager, BackgroundOptions};
use crate::page::{Page, SharedPages, shared as shared_pages};
use crate::plugin::{Plugin, SharedRegistry, shared};
use crate::theme::{Contrast, ThemeMode};
use crate::window_events::{WindowEvent, WindowEvents};
use crate::window_fx::Backdrop;
use crate::{Document, Error, Event, Renderer, Result, State, Theme};
use eframe::egui;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

type EventHandler = Box<dyn FnMut(&mut State, Event)>;
type WindowHandler = Box<dyn FnMut(&mut State, &WindowEvent)>;
type SetupHook = Box<dyn for<'a> FnOnce(&eframe::CreationContext<'a>)>;

/// Smoothed timing information for the optional diagnostics HUD.
#[derive(Clone, Copy, Debug, Default)]
pub struct FrameStats {
    /// Exponentially smoothed frames per second.
    pub fps: f32,
    /// CPU time spent in the most recent UI callback.
    pub cpu_frame_ms: f32,
    /// XML nodes visited by the most recent frame.
    pub rendered_nodes: usize,
}

#[derive(Debug)]
struct FileWatch {
    path: PathBuf,
    modified: Option<SystemTime>,
    length: u64,
    last_check: Instant,
}

impl FileWatch {
    fn new(path: PathBuf) -> Self {
        let (modified, length) = metadata(&path).unwrap_or((None, 0));
        Self {
            path,
            modified,
            length,
            last_check: Instant::now(),
        }
    }

    fn changed(&mut self) -> Result<bool> {
        let (modified, length) = metadata(&self.path)?;
        let changed = modified != self.modified || length != self.length;
        self.modified = modified;
        self.length = length;
        Ok(changed)
    }
}

fn metadata(path: &Path) -> Result<(Option<SystemTime>, u64)> {
    let metadata = fs::metadata(path).map_err(|source| Error::Io {
        path: path.to_path_buf(),
        source,
    })?;
    Ok((metadata.modified().ok(), metadata.len()))
}

/// Responsive scaling configuration declared on the root node with
/// `responsive="true" design_width="1280" design_height="800"`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Responsive {
    design_width: f32,
    design_height: f32,
    min: f32,
    max: f32,
}

/// Embeddable XML UI runtime. It owns state and dispatches events to Rust.
pub struct XmlRuntime {
    document: Document,
    state: State,
    renderer: Renderer,
    handler: EventHandler,
    watch: Option<FileWatch>,
    hot_reload: bool,
    reload_error: Option<String>,
    stats: FrameStats,
    registry: SharedRegistry,
    installed: Vec<Box<dyn Plugin>>,
    pages: SharedPages,
    window_events: WindowEvents,
    window_handler: WindowHandler,
    background: BackgroundManager,
    theme_mode: ThemeMode,
    theme_dark: Theme,
    theme_light: Theme,
    theme_epoch: u64,
    backdrop: Backdrop,
    transparent: bool,
    /// Translucent surface tokens (glass look over backdrops/backgrounds).
    glass: bool,
    glass_strength: u8,
    responsive: Option<Responsive>,
    last_time: f64,
}

impl XmlRuntime {
    /// Creates a runtime from an already validated document.
    #[must_use]
    pub fn new(document: Document, mut state: State, mut theme: Theme) -> Self {
        if let Some(spec) = document.root.attr("initial") {
            state.apply_initial(spec);
        }
        seed_bindings(&document.root, &mut state);
        let registry = shared();
        let pages = shared_pages();
        // The shell's `<Styles>` apply to every hosted page as well, so classes
        // like `class="ghost"` in pages/theme.xml resolve against ui.xml.
        {
            let mut guard = match pages.write() {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
            guard.set_shared_styles(document.styles.clone());
        }
        if let Some(dir) = document.root.attr("pages_dir") {
            let base = document.base_dir.clone().unwrap_or_default();
            let mut registry_guard = match pages.write() {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
            if let Err(error) = registry_guard.scan(base.join(dir)) {
                eprintln!("better-rsui: pages: {error}");
            }
        }
        // Root-node overrides apply to both palettes, so flipping dark/light
        // keeps the app's custom accent, radius and contrast settings.
        let mut theme_dark = Theme::dark();
        theme_dark.apply_node_overrides(&document.root);
        let mut theme_light = Theme::light();
        theme_light.apply_node_overrides(&document.root);
        let explicit_mode = document.root.attr("theme");
        if explicit_mode.is_none() && theme != Theme::dark() {
            theme.apply_node_overrides(&document.root);
            theme_dark = theme.clone();
        }
        let theme_mode = explicit_mode.map_or(ThemeMode::Dark, ThemeMode::parse);
        let active_theme = if matches!(theme_mode, ThemeMode::Light) {
            theme_light.clone()
        } else {
            theme_dark.clone()
        };
        let mut background = BackgroundManager::new();
        background.configure_document(
            &document.root,
            document.base_dir.as_deref(),
            &active_theme,
        );
        let backdrop = Backdrop::parse(document.root.attr("backdrop").unwrap_or("none"));
        let transparent = document.root.bool_attr("transparent", false)
            || backdrop.needs_transparency();
        let glass = document.root.bool_attr("glass", false) || backdrop.needs_transparency();
        let glass_strength = (document
            .root
            .attr("glass_alpha")
            .and_then(|value| value.trim().parse::<f32>().ok())
            .unwrap_or(168.0) as i32)
            .clamp(60, 255) as u8;
        let active_theme = if glass {
            active_theme.translucent(glass_strength)
        } else {
            active_theme
        };
        let attr_f = |name: &str, default: f32| -> f32 {
            document
                .root
                .attr(name)
                .and_then(|value| value.trim().parse::<f32>().ok())
                .filter(|value| value.is_finite())
                .unwrap_or(default)
        };
        let responsive = document.root.bool_attr("responsive", false).then(|| Responsive {
            design_width: attr_f("design_width", 1280.0).max(200.0),
            design_height: attr_f("design_height", 800.0).max(200.0),
            min: attr_f("min_zoom", 0.55).clamp(0.25, 4.0),
            max: attr_f("max_zoom", 2.2).clamp(0.25, 4.0),
        });
        let cache_mb = attr_f("cache_mb", 48.0);
        // Runtime knobs are mirrored into state so XML can bind them
        // (`{{theme.mode}}`, `{{background}}`, `{{backdrop}}`, `{{contrast}}`).
        let contrast_label = match active_theme.contrast {
            Contrast::Off => "off",
            Contrast::Auto => "auto",
            Contrast::Strong => "strong",
        };
        for (key, value) in [
            ("theme.mode", theme_mode.name().to_owned()),
            ("background", background.label().to_owned()),
            ("backdrop", backdrop.name().to_owned()),
            ("contrast", contrast_label.to_owned()),
            ("glass", if glass { "on" } else { "off" }.to_owned()),
        ] {
            if state.get(key).is_none() {
                state.set(key, value);
            }
        }
        let renderer = Renderer::with_registry(active_theme, registry.clone()).with_pages(pages.clone());
        renderer.set_cache_budget_mb(cache_mb.max(0.0) as usize);
        Self {
            document,
            state,
            renderer,
            handler: Box::new(|_, _| {}),
            watch: None,
            hot_reload: cfg!(feature = "hot-reload"),
            reload_error: None,
            stats: FrameStats::default(),
            registry,
            installed: Vec::new(),
            pages,
            window_events: WindowEvents::new(),
            window_handler: Box::new(|_, _| {}),
            background,
            theme_mode,
            theme_dark,
            theme_light,
            theme_epoch: 0,
            backdrop,
            transparent,
            glass,
            glass_strength,
            responsive,
            last_time: 0.0,
        }
    }

    /// Returns the active document.
    #[must_use]
    pub fn document(&self) -> &Document {
        &self.document
    }

    /// Replaces the document while preserving state and handlers.
    pub fn set_document(&mut self, document: Document) {
        self.document = document;
        self.reload_error = None;
    }

    /// Returns current application state.
    #[must_use]
    pub fn state(&self) -> &State {
        &self.state
    }

    /// Returns mutable application state.
    pub fn state_mut(&mut self) -> &mut State {
        &mut self.state
    }

    /// Returns the active theme.
    #[must_use]
    pub fn theme(&self) -> &Theme {
        self.renderer.theme()
    }

    /// Changes the active theme.
    pub fn set_theme(&mut self, theme: Theme) {
        self.theme_dark = theme.clone();
        self.renderer.set_theme(theme);
        self.theme_epoch = self.theme_epoch.wrapping_add(1);
    }

    /// Replaces the window background with a custom renderer (video, SVG,
    /// shader-like closure or any other `Background` implementation).
    pub fn set_background(&mut self, background: impl Background + 'static) {
        self.background.set(Box::new(background));
    }

    /// Registers a named background factory used by `background="custom:name"`
    /// and the `bg:custom:name` action.
    pub fn register_background<F>(&mut self, name: impl Into<String>, factory: F)
    where
        F: Fn() -> Box<dyn Background> + Send + 'static,
    {
        self.background.register_custom(name, factory);
    }

    /// Dynamically changes the background at runtime with any spec accepted by
    /// the root `background` attribute: `#hex`, `gradient:a,b,angle`,
    /// `image:path`, `svg:path`, `video:path`, `custom:name` or `none`.
    pub fn set_background_spec(&mut self, spec: Option<&str>) {
        let trimmed = spec.map(str::trim).unwrap_or("");
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
            self.background.clear();
            self.state.set("background", "none");
            return;
        }
        if let Some(parsed) = crate::background::parse_spec(trimmed) {
            self.background
                .set_spec(Some(parsed), BackgroundOptions::default());
            let label = self.background.label().to_owned();
            self.state.set("background", label);
        } else {
            eprintln!("better-rsui: background: cannot parse `{trimmed}`");
        }
    }

    /// Label of the background currently installed.
    #[must_use]
    pub fn background_label(&self) -> &str {
        self.background.label()
    }

    /// Shape-cache counters: `(hits, misses, cached_pages, bytes)`.
    #[must_use]
    pub fn cache_stats(&self) -> (u64, u64, usize, usize) {
        self.renderer.cache_snapshot()
    }

    /// Current theme mode (`dark`, `light` or `auto`).
    #[must_use]
    pub fn theme_mode(&self) -> ThemeMode {
        self.theme_mode
    }

    /// Switches dark/light mode. `ThemeMode::Auto` follows the operating system.
    /// The palette is applied on the next frame.
    pub fn set_theme_mode(&mut self, mode: ThemeMode) {
        self.theme_mode = mode;
        self.state.set("theme.mode", mode.name());
    }

    /// Changes the automatic text-outline strength at runtime.
    pub fn set_contrast(&mut self, contrast: Contrast) {
        self.theme_dark.contrast = contrast;
        self.theme_light.contrast = contrast;
        let mut current = self.renderer.theme().clone();
        current.contrast = contrast;
        self.renderer.set_theme(current);
        let label = match contrast {
            Contrast::Off => "off",
            Contrast::Auto => "auto",
            Contrast::Strong => "strong",
        };
        self.state.set("contrast", label);
    }

    /// Resolves the active palette for this frame. Returns whether it changed.
    fn sync_theme(&mut self, context: &egui::Context) -> bool {
        let dark = match self.theme_mode {
            ThemeMode::Dark => true,
            ThemeMode::Light => false,
            ThemeMode::Auto => context.system_theme() != Some(egui::Theme::Light),
        };
        let mut target = if dark {
            self.theme_dark.clone()
        } else {
            self.theme_light.clone()
        };
        if self.glass {
            target = target.translucent(self.glass_strength);
        }
        if target == *self.renderer.theme() {
            return false;
        }
        self.renderer.set_theme(target);
        self.theme_epoch = self.theme_epoch.wrapping_add(1);
        true
    }

    /// Switches the whole UI between translucent glass surfaces and opaque
    /// panels. When glass is on (or a backdrop is active), surfaces let the
    /// background / desktop show through.
    pub fn set_glass(&mut self, enabled: bool) {
        self.glass = enabled;
        self.state.set("glass", if enabled { "on" } else { "off" });
    }

    /// True when the native window was configured transparent (bare window or
    /// a backdrop effect), so the clear color must be fully transparent.
    #[must_use]
    pub fn is_transparent(&self) -> bool {
        self.transparent
    }

    /// Current window backdrop effect.
    #[must_use]
    pub fn backdrop(&self) -> Backdrop {
        self.backdrop
    }

    /// Installs the event callback.
    pub fn on_event<F>(&mut self, handler: F)
    where
        F: FnMut(&mut State, Event) + 'static,
    {
        self.handler = Box::new(handler);
    }

    /// Installs a callback for window lifecycle events (resize, focus, close…).
    pub fn on_window_event<F>(&mut self, handler: F)
    where
        F: FnMut(&mut State, &WindowEvent) + 'static,
    {
        self.window_handler = Box::new(handler);
    }

    /// Shared plugin registry used by `<Slot>` and `<Custom>`.
    #[must_use]
    pub fn registry(&self) -> SharedRegistry {
        self.registry.clone()
    }

    /// Installs a plugin. Seats and widgets appear on the next frame.
    pub fn register_plugin<P: Plugin + 'static>(&mut self, plugin: P) {
        let mut registry = match self.registry.write() {
            Ok(registry) => registry,
            Err(poisoned) => poisoned.into_inner(),
        };
        registry.install(&plugin);
        drop(registry);
        self.installed.push(Box::new(plugin));
    }

    /// Installs a boxed plugin, used by the builder.
    pub fn register_boxed(&mut self, plugin: Box<dyn Plugin>) {
        {
            let mut registry = match self.registry.write() {
                Ok(registry) => registry,
                Err(poisoned) => poisoned.into_inner(),
            };
            registry.install(plugin.as_ref());
        }
        self.installed.push(plugin);
    }

    /// Reinstalls a previously registered plugin by name.
    pub fn show_plugin(&mut self, name: &str) -> bool {
        let Some(index) = self
            .installed
            .iter()
            .position(|plugin| plugin.name() == name)
        else {
            return false;
        };
        let mut registry = match self.registry.write() {
            Ok(registry) => registry,
            Err(poisoned) => poisoned.into_inner(),
        };
        registry.install(self.installed[index].as_ref());
        true
    }

    /// Removes every contribution owned by `name`; state survives.
    pub fn hide_plugin(&mut self, name: &str) -> bool {
        let mut registry = match self.registry.write() {
            Ok(registry) => registry,
            Err(poisoned) => poisoned.into_inner(),
        };
        registry.unregister(name)
    }

    /// Shared page registry used by `<Pages>`.
    #[must_use]
    pub fn pages(&self) -> SharedPages {
        self.pages.clone()
    }

    /// Uses an existing page registry instead of a private one.
    pub fn set_pages(&mut self, pages: SharedPages) {
        self.pages = pages.clone();
        self.renderer = self.renderer.clone().with_pages(pages);
    }

    /// Registers one page from Rust; its XML is parsed on first display.
    pub fn add_page(&mut self, page: &dyn Page) {
        let mut registry = match self.pages.write() {
            Ok(registry) => registry,
            Err(poisoned) => poisoned.into_inner(),
        };
        registry.add(page);
    }

    /// Rescans the page directory, picking up added and deleted page files.
    ///
    /// # Errors
    /// Returns an I/O error when the page directory cannot be read.
    pub fn scan_pages(&mut self, dir: impl AsRef<Path>) -> Result<usize> {
        let mut registry = match self.pages.write() {
            Ok(registry) => registry,
            Err(poisoned) => poisoned.into_inner(),
        };
        registry.scan(dir.as_ref().to_path_buf())
    }

    /// Rescans the page directory and reloads changed pages, so pages dropped
    /// into the folder appear and deleted ones disappear.
    pub fn rescan_pages(&mut self) {
        let dir = {
            let registry = match self.pages.read() {
                Ok(registry) => registry,
                Err(poisoned) => poisoned.into_inner(),
            };
            registry.dir().map(std::path::Path::to_path_buf)
        };
        if let Some(dir) = dir
            && let Err(error) = self.scan_pages(dir)
        {
            eprintln!("better-rsui: pages: {error}");
        }
        self.refresh_pages();
    }

    /// Reloads every changed page from disk. Returns the ids that were reloaded.
    pub fn refresh_pages(&mut self) -> Vec<String> {
        let mut registry = match self.pages.write() {
            Ok(registry) => registry,
            Err(poisoned) => poisoned.into_inner(),
        };
        registry.refresh_changed()
    }

    /// Reloads one page immediately, ignoring its modification time.
    pub fn reload_page(&mut self, id: &str) -> bool {
        let mut registry = match self.pages.write() {
            Ok(registry) => registry,
            Err(poisoned) => poisoned.into_inner(),
        };
        registry.reload(id)
    }

    /// Enables XML file watching. State survives successful reloads.
    pub fn watch_file(&mut self, path: impl Into<PathBuf>) {
        self.watch = Some(FileWatch::new(path.into()));
    }

    /// Enables or disables hot reload polling.
    pub fn set_hot_reload(&mut self, enabled: bool) {
        self.hot_reload = enabled;
    }

    /// Returns the most recent hot-reload error, if any.
    #[must_use]
    pub fn reload_error(&self) -> Option<&str> {
        self.reload_error.as_deref()
    }

    /// Returns frame diagnostics.
    #[must_use]
    pub fn stats(&self) -> FrameStats {
        self.stats
    }

    /// Polls at most once every 250 ms. Invalid XML leaves the last good UI active.
    pub fn poll_reload(&mut self) -> bool {
        if !self.hot_reload {
            return false;
        }
        let should_check = self
            .watch
            .as_ref()
            .is_some_and(|watch| watch.last_check.elapsed() >= Duration::from_millis(250));
        if !should_check {
            return false;
        }
        if let Some(watch) = &mut self.watch {
            watch.last_check = Instant::now();
        }
        match self.reload_now() {
            Ok(reloaded) => reloaded,
            Err(error) => {
                self.reload_error = Some(error.to_string());
                false
            }
        }
    }

    /// Reloads the watched file immediately, regardless of its modification time.
    ///
    /// # Errors
    /// Returns an I/O or XML validation error. The previous valid document remains active.
    pub fn reload_now(&mut self) -> Result<bool> {
        let Some(watch) = &mut self.watch else {
            return Ok(false);
        };
        if !watch.changed()? {
            return Ok(false);
        }
        match Document::load(&watch.path) {
            Ok(document) => {
                self.document = document;
                self.reload_error = None;
                Ok(true)
            }
            Err(error) => {
                self.reload_error = Some(error.to_string());
                Err(error)
            }
        }
    }

    /// Draws the UI into an existing `egui::Ui` and dispatches emitted events.
    pub fn show(&mut self, ui: &mut egui::Ui) {
        // Background first, so everything else paints on top of it. It is drawn
        // on the host layer with the whole window as clip rect: the panel
        // margins belong to the background too.
        let context = ui.ctx().clone();
        // Results of background system dialogs/pickers land here.
        #[cfg(feature = "system")]
        if crate::system::drain(&mut self.state) > 0 {
            context.request_repaint();
        }
        let time = context.input(|input| input.time);
        let delta = ((time - self.last_time) as f32).clamp(0.0, 0.1);
        self.last_time = time;
        if self.background.has_background() {
            let rect = context.content_rect();
            let theme = self.renderer.theme().clone();
            let animated = crate::profile::time("phase.background", || {
                self.background.paint(
                    &context,
                    ui.layer_id(),
                    rect,
                    time,
                    delta,
                    &theme,
                    self.theme_epoch,
                )
            });
            if animated {
                context.request_repaint();
            }
            // Mirror the resolved background label into state (`{{background}}`)
            // once the background object actually exists.
            let label = self.background.label();
            if !label.is_empty() && label != "none" && self.state.text("background").as_deref() != Some(label) {
                self.state.set("background", label.to_owned());
            }
        }
        let pending = crate::renderer::take_pending_actions(&context);
        for action in pending {
            self.dispatch(Event::click(action), ui.ctx());
        }
        self.publish_window_events(ui.ctx());

        let output = crate::profile::time("phase.render", || {
            self.renderer
                .render_document(ui, &self.document, &mut self.state)
        });
        self.stats.rendered_nodes = output.rendered_nodes;
        let had_events = output.events.len();
        let context = ui.ctx().clone();
        for event in output.events {
            self.dispatch(event, &context);
        }
        if had_events > 0 {
            context.request_repaint();
        }
    }

    /// Polls the viewport, mirrors it into state and notifies the Rust handler.
    fn publish_window_events(&mut self, context: &egui::Context) {
        let events = self.window_events.poll(context);
        if events.is_empty() {
            return;
        }
        self.window_events.mirror_into(&mut self.state);
        if let Some(last) = events.last() {
            self.state.set("window.event", last.kind());
        }
        let close_action = self.document.root.attr("on_close").map(str::to_owned);
        for event in &events {
            (self.window_handler)(&mut self.state, event);
        }
        let close_requested = events
            .iter()
            .any(|event| matches!(event, WindowEvent::CloseRequested { .. }));
        if close_requested {
            // `prevent_close="true"` keeps the window alive for tray apps;
            // `close_guard="dirty"` vetoes the close while that flag is set,
            // so `on_close` can raise a confirmation modal instead.
            let guarded = self
                .document
                .root
                .attr("close_guard")
                .is_some_and(|key| self.state.boolean_or(key, false));
            if self.document.root.bool_attr("prevent_close", false) || guarded {
                context.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
        }
        if let Some(action) = close_action
            && close_requested
        {
            self.dispatch(Event::click(action), context);
        }
    }

    /// Runs `plugin:add=name`, `plugin:remove=name` or `plugin:toggle=name`.
    ///
    /// Returns whether the action was a plugin action at all, so callers can
    /// fall through to the regular declarative verbs.
    pub fn apply_plugin_action(&mut self, action: &str) -> bool {
        let Some(rest) = action.strip_prefix("plugin:") else {
            return false;
        };
        let Some((verb, name)) = rest.split_once('=') else {
            return false;
        };
        match verb.trim() {
            "remove" => {
                self.hide_plugin(name.trim());
            }
            "add" => {
                self.show_plugin(name.trim());
            }
            "toggle" => {
                let name = name.trim();
                let visible = self
                    .registry
                    .read()
                    .is_ok_and(|registry| registry.is_registered(name));
                if visible {
                    self.hide_plugin(name);
                } else {
                    // `show_plugin` re-installs a known plugin; it returns false
                    // only when the name was never installed.
                    let _ = self.show_plugin(name);
                }
            }
            _ => return false,
        }
        true
    }

    /// Runs `pages:reload`, `pages:reload=id`, `pages:scan=dir` or
    /// `pages:show=id` from a menu item or button.
    fn apply_pages_action(&mut self, rest: &str) {
        match rest.split_once('=') {
            Some(("reload", id)) if !id.trim().is_empty() => {
                self.reload_page(id.trim());
            }
            Some(("reload", _)) | None if rest.trim() == "reload" => {
                self.rescan_pages();
            }
            Some(("scan", dir)) => {
                let base = self.document.base_dir.clone().unwrap_or_default();
                if let Err(error) = self.scan_pages(base.join(dir.trim())) {
                    eprintln!("better-rsui: pages: {error}");
                }
            }
            Some(("show", id)) => {
                self.state
                    .set("page", crate::Value::Text(id.trim().to_owned()));
            }
            _ => {}
        }
    }

    /// Runs one event through, in order: plugin actions, page actions, native
    /// system actions, declarative actions, the Rust callback.
    fn dispatch(&mut self, event: Event, context: &egui::Context) {
        if std::env::var_os("BETTER_RSUI_TRACE").is_some() {
            let kind = match event.kind {
                crate::EventKind::Click => "click",
                crate::EventKind::Changed { .. } => "changed",
            };
            crate::diagnostics::trace(&event.action, kind);
        }
        if self.apply_plugin_action(&event.action) {
            context.request_repaint();
            return;
        }
        if let Some(rest) = event.action.strip_prefix("pages:") {
            self.apply_pages_action(rest);
            context.request_repaint();
            return;
        }
        if let Some(rest) = event.action.strip_prefix("theme:") {
            let mode = match rest.trim().to_ascii_lowercase().as_str() {
                "toggle" => self.theme_mode.flipped(),
                other => ThemeMode::parse(other),
            };
            self.set_theme_mode(mode);
            context.request_repaint();
            return;
        }
        if let Some(rest) = event.action.strip_prefix("contrast:") {
            self.set_contrast(Contrast::parse(rest.trim()));
            context.request_repaint();
            return;
        }
        if let Some(rest) = event.action.strip_prefix("glass:") {
            let word = rest.trim().to_ascii_lowercase();
            let on = if word == "toggle" {
                !self.glass
            } else {
                !matches!(word.as_str(), "off" | "false" | "0" | "no")
            };
            self.set_glass(on);
            context.request_repaint();
            return;
        }
        if let Some(rest) = event.action.strip_prefix("bg:") {
            self.set_background_spec(Some(rest));
            context.request_repaint();
            return;
        }
        if let Some(rest) = event.action.strip_prefix("backdrop:") {
            let backdrop = Backdrop::parse(rest.trim());
            self.backdrop = backdrop;
            self.transparent |= backdrop.needs_transparency();
            self.state.set("backdrop", backdrop.name());
            context.data_mut(|data| {
                data.insert_temp(
                    egui::Id::new("brs-pending-backdrop"),
                    backdrop.name().to_owned(),
                );
            });
            context.request_repaint();
            return;
        }
        #[cfg(feature = "system")]
        {
            // System side effects never block the UI: dialogs, pickers and
            // notifications run on a background thread and deliver their result
            // through `system::drain`. `blocking:<action>` opts into the old
            // synchronous behaviour explicitly.
            let (action, blocking) = match event.action.strip_prefix("blocking:") {
                Some(rest) => (rest, true),
                None => (event.action.as_str(), false),
            };
            if let Some(request) = crate::system::parse(action) {
                if blocking {
                    crate::system::execute_blocking(&request, &mut self.state, context);
                } else {
                    crate::system::execute(&request, &mut self.state, context);
                }
                context.request_repaint();
                return;
            }
        }
        let _ = context;
        if self.state.apply_action(&event.action) {
            return;
        }
        (self.handler)(&mut self.state, event);
    }
}

/// Gives every bound widget a sane starting value, so `{{ key }}` never shows a
/// raw placeholder on the first frame.
fn seed_bindings(node: &crate::Node, state: &mut State) {
    if let Some(key) = node.attr("bind")
        && state.get(key).is_none()
    {
        {
            let default = match node.kind {
                crate::NodeKind::Checkbox => {
                    Some(crate::Value::Bool(node.bool_attr("checked", false)))
                }
                crate::NodeKind::Slider => Some(crate::Value::Number(
                    node.number_attr("min")
                        .ok()
                        .flatten()
                        .map_or(0.0, f64::from),
                )),
                crate::NodeKind::Tabs => Some(crate::Value::Number(0.0)),
                crate::NodeKind::ComboBox => {
                    let first = node
                        .attr("options")
                        .and_then(|list| list.split(',').next())
                        .map(str::trim)
                        .filter(|value| !value.is_empty())
                        .map(str::to_owned)
                        .or_else(|| {
                            node.children
                                .iter()
                                .find(|child| child.kind == crate::NodeKind::Option)
                                .and_then(|child| child.attr("value"))
                                .map(str::to_owned)
                        });
                    Some(crate::Value::Text(first.unwrap_or_default()))
                }
                crate::NodeKind::TextInput | crate::NodeKind::TextArea => {
                    Some(crate::Value::Text(String::new()))
                }
                _ => None,
            };
            if let Some(default) = default {
                state.set(key, default);
            }
        }
    }
    for child in &node.children {
        seed_bindings(child, state);
    }
}

#[cfg(test)]
pub(crate) fn seed_bindings_for_test(node: &crate::Node, state: &mut State) {
    seed_bindings(node, state);
}

/// Configures and launches a native `wgpu` XML application.
pub struct AppBuilder {
    document: Document,
    state: State,
    theme: Theme,
    title: String,
    native_options: eframe::NativeOptions,
    handler: EventHandler,
    source: Option<PathBuf>,
    hot_reload: bool,
    setup: Option<SetupHook>,
    plugins: Vec<Box<dyn Plugin>>,
    pages: Option<SharedPages>,
    page_list: Vec<Box<dyn Page>>,
    window_handler: WindowHandler,
    background_customs: Vec<(String, Box<dyn Fn() -> Box<dyn Background> + Send>)>,
    initial_background: Option<Box<dyn Background>>,
}

impl AppBuilder {
    /// Validates inline XML and creates an application builder.
    ///
    /// # Errors
    /// Returns an XML syntax or validation error.
    pub fn from_xml(xml: &str) -> Result<Self> {
        let started = Instant::now();
        let document = Document::parse(xml)?;
        crate::diagnostics::record_parse_ms(started.elapsed().as_secs_f64() * 1000.0);
        Ok(Self::from_document(document))
    }

    /// Loads XML from disk and enables hot reload by default.
    ///
    /// # Errors
    /// Returns an I/O, XML syntax or validation error.
    pub fn from_file(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let started = Instant::now();
        let document = Document::load(path)?;
        crate::diagnostics::record_parse_ms(started.elapsed().as_secs_f64() * 1000.0);
        let mut builder = Self::from_document(document);
        builder.source = Some(path.to_path_buf());
        Ok(builder)
    }

    /// Validates inline XAML (subset) and creates an application builder.
    ///
    /// # Errors
    /// Returns an XML syntax or validation error.
    pub fn from_xaml(xaml: &str) -> Result<Self> {
        let started = Instant::now();
        let document = Document::parse_xaml(xaml)?;
        crate::diagnostics::record_parse_ms(started.elapsed().as_secs_f64() * 1000.0);
        Ok(Self::from_document(document))
    }

    /// Creates a builder from a validated document.
    #[must_use]
    pub fn from_document(document: Document) -> Self {
        let title = document
            .root
            .attr("title")
            .unwrap_or("better-rsui")
            .to_owned();
        let theme = Theme::named(document.root.attr("theme").unwrap_or("dark"));
        let (width, height) = parse_window_size(&document);
        let backdrop = Backdrop::parse(document.root.attr("backdrop").unwrap_or("none"));
        let transparent = document.root.bool_attr("transparent", false)
            || backdrop.needs_transparency();
        let mut viewport = egui::ViewportBuilder::default()
            .with_inner_size([width, height])
            .with_min_inner_size([640.0, 420.0]);
        if transparent {
            viewport = viewport.with_transparent(true);
        }
        let native_options = eframe::NativeOptions {
            renderer: eframe::Renderer::Wgpu,
            multisampling: 4,
            viewport,
            ..Default::default()
        };
        Self {
            document,
            state: State::new(),
            theme,
            title,
            native_options,
            handler: Box::new(|_, _| {}),
            source: None,
            hot_reload: cfg!(feature = "hot-reload"),
            setup: None,
            plugins: Vec::new(),
            pages: None,
            page_list: Vec::new(),
            window_handler: Box::new(|_, _| {}),
            background_customs: Vec::new(),
            initial_background: None,
        }
    }

    /// Sets the directory that `background="video:…"`, `image:…`, `svg:…` and
    /// `pages_dir` are resolved against. Defaults to the XML file's folder for
    /// `AppBuilder::from_file`; set it for embedded XML that still loads assets
    /// from disk (typically the executable's own folder).
    #[must_use]
    pub fn with_base_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.document.base_dir = Some(dir.into());
        self
    }

    /// Sets the window title.
    #[must_use]
    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }

    /// Sets an initial state value.
    #[must_use]
    pub fn with_state(mut self, key: impl Into<String>, value: impl Into<crate::Value>) -> Self {
        self.state.set(key, value);
        self
    }

    /// Replaces the complete initial state.
    #[must_use]
    pub fn with_initial_state(mut self, state: State) -> Self {
        self.state = state;
        self
    }

    /// Overrides the XML-selected theme.
    #[must_use]
    pub fn with_theme(mut self, theme: Theme) -> Self {
        self.theme = theme;
        self
    }

    /// Enables or disables hot reload for file-backed documents.
    #[must_use]
    pub fn with_hot_reload(mut self, enabled: bool) -> Self {
        self.hot_reload = enabled;
        self
    }

    /// Overrides the XML window size, in logical pixels.
    #[must_use]
    pub fn with_window_size(mut self, width: f32, height: f32) -> Self {
        self.native_options.viewport = self
            .native_options
            .viewport
            .clone()
            .with_inner_size([width, height]);
        self
    }

    /// Supplies advanced native options. The renderer is forced to `wgpu`.
    #[must_use]
    pub fn with_native_options(mut self, mut options: eframe::NativeOptions) -> Self {
        options.renderer = eframe::Renderer::Wgpu;
        self.native_options = options;
        self
    }

    /// Installs a Rust event callback.
    #[must_use]
    pub fn on_event<F>(mut self, handler: F) -> Self
    where
        F: FnMut(&mut State, Event) + 'static,
    {
        self.handler = Box::new(handler);
        self
    }

    /// Installs a plugin before the first frame, so `<Slot>` seats are filled
    /// immediately instead of flashing their fallback.
    #[must_use]
    pub fn plugin<P: Plugin + 'static>(mut self, plugin: P) -> Self {
        self.plugins.push(Box::new(plugin));
        self
    }

    /// Shares a page registry with the shell, so pages registered elsewhere
    /// (a plugin, a watcher, a test) are drawn by this window.
    #[must_use]
    pub fn pages(mut self, pages: SharedPages) -> Self {
        self.pages = Some(pages);
        self
    }

    /// Registers one page before the first frame.
    #[must_use]
    pub fn page<P: Page + 'static>(mut self, page: P) -> Self {
        self.page_list.push(Box::new(page));
        self
    }

    /// Installs a callback for window lifecycle events.
    #[must_use]
    pub fn on_window_event<F>(mut self, handler: F) -> Self
    where
        F: FnMut(&mut State, &WindowEvent) + 'static,
    {
        self.window_handler = Box::new(handler);
        self
    }

    /// Installs a `Background` for the window, replacing any XML-declared one.
    /// A background can be a video/GIF loop, an SVG, a gradient, or any custom
    /// renderer (see `crate::background`).
    #[must_use]
    pub fn with_background(mut self, background: impl Background + 'static) -> Self {
        self.initial_background = Some(Box::new(background));
        self
    }

    /// Registers a named background factory, usable from XML as
    /// `background="custom:<name>"` or at runtime with the `bg:custom:<name>`
    /// action. The factory is called each time the background is rebuilt.
    #[must_use]
    pub fn with_background_factory<F>(mut self, name: impl Into<String>, factory: F) -> Self
    where
        F: Fn() -> Box<dyn Background> + Send + 'static,
    {
        self.background_customs
            .push((name.into(), Box::new(factory)));
        self
    }

    /// Runs once with the full creation context, including `wgpu_render_state`.
    /// Use this to register custom GPU resources or install fonts.
    #[must_use]
    pub fn on_setup<F>(mut self, setup: F) -> Self
    where
        F: for<'a> FnOnce(&eframe::CreationContext<'a>) + 'static,
    {
        self.setup = Some(Box::new(setup));
        self
    }

    /// Starts the native event loop using `wgpu`.
    ///
    /// # Errors
    /// Returns a launch error when the native window or GPU context cannot be created.
    pub fn launch(self) -> Result<()> {
        for warning in &self.document.warnings {
            eprintln!("better-rsui: {}: {warning}", self.document.source_name);
        }
        let mut runtime = XmlRuntime::new(self.document, self.state, self.theme);
        if let Some(pages) = self.pages {
            runtime.set_pages(pages);
        }
        for page in self.page_list {
            runtime.add_page(page.as_ref());
        }
        runtime.handler = self.handler;
        runtime.window_handler = self.window_handler;
        for plugin in self.plugins {
            runtime.register_boxed(plugin);
        }
        runtime.hot_reload = self.hot_reload;
        if let Some(source) = self.source {
            runtime.watch_file(source);
        }
        for (name, factory) in self.background_customs {
            runtime.background.register_custom(name, move || factory());
        }
        if let Some(background) = self.initial_background {
            runtime.background.set(background);
        }
        let title = self.title;
        let setup = self.setup;
        eframe::run_native(
            &title,
            self.native_options,
            Box::new(move |creation_context| {
                if let Some(setup) = setup {
                    setup(creation_context);
                }
                Ok(Box::new(NativeApp::new(runtime)))
            }),
        )
        .map_err(|error| Error::Launch(error.to_string()))
    }
}

struct NativeApp {
    runtime: XmlRuntime,
    last_frame: Instant,
    fonts_ready: bool,
    /// Set after `apply_theme` has run; cleared on reload so the new document's
    /// theme takes effect. Rebuilding the full `Visuals`/`Style` every frame is
    /// pure waste and used to dominate the frame budget.
    theme_ready: bool,
    /// Backdrop last pushed to the window; `None` until the first frame.
    backdrop_applied: Option<Backdrop>,
    #[cfg(feature = "tray")]
    tray: Option<crate::tray::Tray>,
    #[cfg(feature = "tray")]
    tray_ready: bool,
}

impl NativeApp {
    fn new(runtime: XmlRuntime) -> Self {
        Self {
            runtime,
            last_frame: Instant::now(),
            fonts_ready: false,
            theme_ready: false,
            backdrop_applied: None,
            #[cfg(feature = "tray")]
            tray: None,
            #[cfg(feature = "tray")]
            tray_ready: false,
        }
    }

    /// Applies the declared window backdrop (blur / acrylic / mica) once the
    /// native window exists, and re-applies it after a `backdrop:` action.
    fn apply_backdrop(&mut self, context: &egui::Context, frame: &eframe::Frame) {
        let pending = context.data_mut(|data| {
            data.remove_temp::<String>(egui::Id::new("brs-pending-backdrop"))
        });
        if let Some(name) = pending {
            self.runtime.backdrop = Backdrop::parse(&name);
        }
        let backdrop = self.runtime.backdrop;
        if self.backdrop_applied == Some(backdrop) {
            return;
        }
        self.backdrop_applied = Some(backdrop);
        let _ = frame;
        #[cfg(feature = "glass")]
        if let Some(window) = frame.winit_window() {
            if backdrop == Backdrop::None {
                crate::window_fx::clear(window.as_ref());
            } else {
                let tint = self.runtime.theme().window.0;
                let ok = crate::window_fx::apply(
                    window.as_ref(),
                    backdrop,
                    (tint[0], tint[1], tint[2], tint[3]),
                );
                if !ok {
                    eprintln!(
                        "better-rsui: backdrop `{}` is not available on this system",
                        backdrop.name()
                    );
                }
            }
        }
    }

    /// Scales the whole UI when the window is resized, for documents with
    /// `responsive="true"`. Elements still scroll/clip normally, so nothing is
    /// ever pushed off-screen unreachable.
    fn apply_responsive(&self, context: &egui::Context) {
        let Some(responsive) = self.runtime.responsive else {
            return;
        };
        let native = context
            .native_pixels_per_point()
            .unwrap_or_else(|| context.pixels_per_point());
        let Some(inner) = context.input(|input| input.viewport().inner_rect) else {
            return;
        };
        let ppp = context.pixels_per_point();
        // Physical size does not change when zoom changes, so the target zoom
        // is stable frame to frame (no oscillation).
        let logical_w = inner.width() * ppp / native.max(0.1);
        let logical_h = inner.height() * ppp / native.max(0.1);
        let target = (logical_w / responsive.design_width)
            .min(logical_h / responsive.design_height)
            .clamp(responsive.min, responsive.max);
        if (target - context.zoom_factor()).abs() > 0.01 {
            context.set_zoom_factor(target);
            context.request_repaint();
        }
    }

    /// Registers a CJK-capable font once. `<Ui font="…">` names a file; without
    /// it the best system font is picked, and `BETTER_RSUI_FONT` wins over both.
    fn install_fonts(&mut self, context: &egui::Context) {
        if self.fonts_ready {
            return;
        }
        self.fonts_ready = true;
        if let Some(path) = self.runtime.document.root.attr("font")
            && path != "system"
            && let Ok(bytes) = std::fs::read(path)
        {
            let _family = crate::fonts::install_bytes(context, "document", bytes);
            return;
        }
        if let Some(path) = crate::fonts::install(context) {
            eprintln!("better-rsui: font {}", path.display());
        }
    }
}

impl eframe::App for NativeApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        if self.runtime.is_transparent() {
            return [0.0, 0.0, 0.0, 0.0];
        }
        let [red, green, blue, alpha] = self.runtime.theme().window.0;
        [
            f32::from(red) / 255.0,
            f32::from(green) / 255.0,
            f32::from(blue) / 255.0,
            f32::from(alpha) / 255.0,
        ]
    }

    fn logic(&mut self, context: &egui::Context, _frame: &mut eframe::Frame) {
        if self.runtime.poll_reload() {
            // The document changed, so its theme may have changed too.
            self.theme_ready = false;
            context.request_repaint();
        }
        if !self.runtime.refresh_pages().is_empty() {
            context.request_repaint();
        }
        if (self.runtime.watch.is_some()
            || self
                .runtime
                .pages
                .read()
                .is_ok_and(|pages| pages.dir().is_some()))
            && self.runtime.hot_reload
        {
            context.request_repaint_after(Duration::from_millis(250));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if std::env::var("BETTER_RSUI_GRID_DEBUG").is_ok() {
            eprintln!(
                "app ui avail={:?} max={:?}",
                ui.available_size(),
                ui.max_rect()
            );
        }
        self.install_fonts(ui.ctx());
        #[cfg(feature = "tray")]
        {
            if !self.tray_ready {
                self.tray_ready = true;
                if self.runtime.document.root.bool_attr("tray", false) {
                    let tooltip = self
                        .runtime
                        .document
                        .root
                        .attr("tray_tooltip")
                        .unwrap_or("better-rsui")
                        .to_owned();
                    self.tray = crate::tray::Tray::install(&tooltip);
                    if self.tray.is_none() {
                        eprintln!("better-rsui: tray icon unavailable on this desktop");
                    }
                }
            }
            if let Some(tray) = &self.tray {
                tray.poll(ui.ctx());
            }
        }
        let started = Instant::now();
        crate::profile::frame();
        let now = Instant::now();
        let delta = now.duration_since(self.last_frame).as_secs_f32();
        self.last_frame = now;
        if delta > 0.0 {
            let instantaneous = (1.0 / delta).clamp(0.0, 1000.0);
            self.runtime.stats.fps = if self.runtime.stats.fps == 0.0 {
                instantaneous
            } else {
                self.runtime.stats.fps * 0.9 + instantaneous * 0.1
            };
        }

        if self.runtime.sync_theme(ui.ctx()) {
            self.theme_ready = false;
        }
        if !self.theme_ready {
            self.theme_ready = true;
            apply_theme(ui.ctx(), self.runtime.theme());
        }
        crate::profile::time("phase.theme", || {
            self.apply_responsive(ui.ctx());
            self.apply_backdrop(ui.ctx(), _frame);
        });
        let debug = self.runtime.document.root.bool_attr("debug", false);
        if let Some(error) = self.runtime.reload_error().map(str::to_owned) {
            egui::Panel::bottom("better-rsui_reload_error").show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(color32(self.runtime.theme().danger), "XML reload failed:");
                    ui.label(error);
                });
            });
        }
        if debug {
            let stats = self.runtime.stats;
            egui::Panel::bottom("better-rsui_stats").show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.colored_label(color32(self.runtime.theme().muted), "better-rsui · wgpu");
                    ui.separator();
                    ui.label(format!("{:.0} FPS", stats.fps));
                    ui.label(format!("{:.2} ms CPU", stats.cpu_frame_ms));
                    ui.label(format!("{} nodes", stats.rendered_nodes));
                });
            });
        }
        let padding = self
            .runtime
            .document
            .root
            .number_attr("padding")
            .ok()
            .flatten()
            .unwrap_or(self.runtime.theme().spacing * 1.5);
        let mut central_layer = egui::LayerId::background();
        let bare = self.runtime.document.root.bool_attr("transparent", false);
        let fill = if bare {
            egui::Color32::TRANSPARENT
        } else if self.runtime.background.label() == "desktop" {
            // The blurred desktop wallpaper is painted behind the panels; keep
            // only a light frost tint so the wallpaper clearly shows through.
            const FROST: f32 = 0.4;
            let window = self.runtime.theme().window;
            let alpha = (f32::from(window.0[3]) * FROST).round().clamp(0.0, 255.0) as u8;
            egui::Color32::from_rgba_unmultiplied(window.0[0], window.0[1], window.0[2], alpha)
        } else {
            color32(self.runtime.theme().window)
        };
        crate::profile::time("phase.panel", || {
            egui::CentralPanel::default()
                .frame(
                    egui::Frame::central_panel(ui.style())
                        .fill(fill)
                        .inner_margin(egui::Margin::same(padding.round().clamp(0.0, 127.0) as i8)),
                )
                .show(ui, |ui| {
                    central_layer = ui.layer_id();
                    self.runtime.show(ui);
                });
        });
        // Automatic high-contrast text outline: a thin halo in the inverse of
        // the text color, injected into the painted shapes after the UI is
        // built. Default on; disable with `contrast="off"` on the root.
        let contrast = self.runtime.theme().contrast;
        if contrast.enabled() {
            crate::profile::time("phase.contrast", || {
                crate::contrast::apply(ui.ctx(), central_layer, contrast);
            });
        }
        self.runtime.stats.cpu_frame_ms = started.elapsed().as_secs_f32() * 1000.0;
        let stats = self.runtime.stats;
        if crate::diagnostics::frame(stats.cpu_frame_ms, stats.fps, stats.rendered_nodes) {
            let (hits, misses, entries, bytes) = self.runtime.cache_stats();
            eprintln!("[brs-cache] hits={hits} misses={misses} entries={entries} bytes={bytes}");
            crate::profile::dump();
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if crate::diagnostics::perf_active() {
            // A benchmark run must not idle between frames.
            ui.ctx().request_repaint();
        }
        if debug {
            ui.ctx().request_repaint_after(Duration::from_millis(16));
        }
    }
}

fn apply_theme(context: &egui::Context, theme: &Theme) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = color32(theme.window);
    // Windows and popups sit *above* cards, so they use the darker surface with
    // a visible border instead of the card fill.
    visuals.window_fill = color32(theme.surface);
    visuals.extreme_bg_color = color32(theme.surface);
    visuals.faint_bg_color = color32(theme.surface);
    visuals.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0, color32(theme.text));
    visuals.widgets.inactive.fg_stroke = egui::Stroke::new(1.0, color32(theme.text));
    visuals.widgets.active.fg_stroke = egui::Stroke::new(1.0, color32(theme.text));
    visuals.selection.bg_fill = color32(theme.accent);
    visuals.selection.stroke = egui::Stroke::new(1.0, color32(theme.on_accent));
    // Popups and context menus follow the same card language as the XML tree.
    visuals.menu_corner_radius = egui::CornerRadius::same(12);
    visuals.window_corner_radius = egui::CornerRadius::same(14);
    visuals.window_stroke = egui::Stroke::new(1.0, color32(theme.border));
    visuals.widgets.noninteractive.bg_fill = color32(theme.elevated);
    visuals.popup_shadow = egui::epaint::Shadow {
        offset: [0, 8],
        blur: 24,
        spread: 0,
        color: egui::Color32::from_black_alpha(96),
    };
    context.set_visuals(visuals.clone());
    let mut style = (*context.global_style()).clone();
    style.spacing.item_spacing = egui::Vec2::splat(theme.spacing);
    // Labels must not grab clicks by default: a text inside a row or a card
    // would otherwise swallow the click meant for its container.
    style.interaction.selectable_labels = false;
    style.visuals = visuals;
    context.set_global_style(style);
}

fn color32(color: crate::Color) -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(color.0[0], color.0[1], color.0[2], color.0[3])
}

fn parse_window_size(document: &Document) -> (f32, f32) {
    if let Some(size) = document.root.attr("size")
        && let Some((width, height)) = size.split_once(['x', '×', ','])
        && let (Ok(width), Ok(height)) = (width.trim().parse(), height.trim().parse())
    {
        return (width, height);
    }
    (1100.0, 720.0)
}

/// Launches inline XML with a Rust event callback.
///
/// # Errors
/// Returns XML validation or native launch errors.
pub fn run_xml<F>(xml: &str, handler: F) -> Result<()>
where
    F: FnMut(&mut State, Event) + 'static,
{
    AppBuilder::from_xml(xml)?.on_event(handler).launch()
}

/// Launches file-backed XML with hot reload and a Rust event callback.
///
/// # Errors
/// Returns file I/O, XML validation or native launch errors.
pub fn run_file<F>(path: impl AsRef<Path>, handler: F) -> Result<()>
where
    F: FnMut(&mut State, Event) + 'static,
{
    AppBuilder::from_file(path)?.on_event(handler).launch()
}
