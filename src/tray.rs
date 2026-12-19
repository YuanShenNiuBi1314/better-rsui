//! System tray icon, menu and click handling.
//!
//! Enabled by the `tray` feature and by writing `tray="true"` on the root
//! `<Ui>`. The menu mirrors the two things every desktop app needs: show or
//! hide the window, and quit. Clicking the icon toggles visibility, which is
//! what users expect on Windows; pair it with `prevent_close="true"` so the
//! window survives being closed.

use eframe::egui;
use std::cell::Cell;
use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder, TrayIconEvent};

/// A live tray icon plus its menu items.
pub struct Tray {
    _icon: TrayIcon,
    show_item: MenuItem,
    quit_item: MenuItem,
    hidden: Cell<bool>,
    tooltip: String,
}

impl Tray {
    /// Creates the tray icon with `tooltip` as its hover text.
    #[must_use]
    pub fn install(tooltip: &str) -> Option<Self> {
        let menu = Menu::new();
        let show_item = MenuItem::new("显示 / 隐藏窗口", true, None);
        let quit_item = MenuItem::new("退出", true, None);
        menu.append(&show_item).ok()?;
        menu.append(&quit_item).ok()?;
        let icon = Icon::from_rgba(icon_rgba(32)?, 32, 32).ok()?;
        let icon = TrayIconBuilder::new()
            .with_tooltip(tooltip)
            .with_menu(Box::new(menu))
            .with_icon(icon)
            .build()
            .ok()?;
        Some(Self {
            _icon: icon,
            show_item,
            quit_item,
            hidden: Cell::new(false),
            tooltip: tooltip.to_owned(),
        })
    }

    /// Drains this frame's tray events and applies them to the viewport.
    pub fn poll(&self, context: &egui::Context) {
        while let Ok(event) = MenuEvent::receiver().try_recv() {
            if event.id == self.show_item.id() {
                self.toggle(context);
            } else if event.id == self.quit_item.id() {
                context.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        while TrayIconEvent::receiver().try_recv().is_ok() {
            self.toggle(context);
        }
    }

    /// Flips window visibility and keeps the tooltip in sync.
    fn toggle(&self, context: &egui::Context) {
        let hidden = !self.hidden.get();
        self.hidden.set(hidden);
        context.send_viewport_cmd(egui::ViewportCommand::Visible(!hidden));
        if !hidden {
            context.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        if let Some(icon) = &Some(&self._icon) {
            let _ = icon.set_tooltip(Some(if hidden {
                format!("{} (已隐藏)", self.tooltip)
            } else {
                self.tooltip.clone()
            }));
        }
    }
}

/// A rounded accent square with a lighter core, drawn into an RGBA buffer.
fn icon_rgba(size: u32) -> Option<Vec<u8>> {
    let mut pixels = vec![0_u8; (size * size * 4) as usize];
    let radius = size as f32 / 2.0;
    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 + 0.5 - radius;
            let dy = y as f32 + 0.5 - radius;
            let distance = (dx * dx + dy * dy).sqrt();
            let index = ((y * size + x) * 4) as usize;
            let inside = distance <= radius - 1.0;
            let core = distance <= radius * 0.46;
            pixels[index] = if core { 237 } else { 113 };
            pixels[index + 1] = if core { 241 } else { 102 };
            pixels[index + 2] = if core { 248 } else { 255 };
            pixels[index + 3] = if inside { 255 } else { 0 };
        }
    }
    Some(pixels)
}
