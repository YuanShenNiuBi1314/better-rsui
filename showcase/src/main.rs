//! better-rsui Showcase — a deliberately complex demo: five floating plugins
//! that never overlap, animated/video backgrounds, glass surfaces, warped page
//! transitions, live dark/light switching and an automatic contrast outline.
//!
//! Environment variables:
//! - `SHOWCASE_LOG=<path>`: event log for the automated driver (default
//!   `showcase-events.log`).
//! - `SHOWCASE_DIR=<path>`: folder holding `assets/` (default: the exe's folder,
//!   falling back to the current folder).
//! - `SHOWCASE_PAGE=<id>`: initial page (`home|theme|motion|heavy|plugins`).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use better_rsui::egui::{
    self, Align2, Color32, CornerRadius, FontId, Painter, Pos2, Rect, Sense, Stroke, Vec2,
};
use better_rsui::plugin::{Plugin, RenderFn, WidgetContext};
use better_rsui::{
    AppBuilder, Color, Event, EventKind, State, Theme, Value, XmlPage, eframe,
};
use std::io::Write;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

// ---------------------------------------------------------------------------
// small helpers
// ---------------------------------------------------------------------------

fn epoch_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis())
        .unwrap_or(0)
}

static LOG_PATH: Mutex<Option<String>> = Mutex::new(None);

fn log(line: &str) {
    if let Ok(guard) = LOG_PATH.lock()
        && let Some(path) = guard.as_ref()
        && let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
    {
        let _ = writeln!(file, "{line}");
    }
}

fn col(value: Color) -> Color32 {
    Color32::from_rgba_unmultiplied(value.0[0], value.0[1], value.0[2], value.0[3])
}

fn rgba(color: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha)
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let lerp = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t) as u8;
    Color32::from_rgba_unmultiplied(
        lerp(a.r(), b.r()),
        lerp(a.g(), b.g()),
        lerp(a.b(), b.b()),
        lerp(a.a(), b.a()),
    )
}

/// Frame-rate independent exponential smoothing factor.
fn approach(dt: f32, speed: f32) -> f32 {
    1.0 - (-dt * speed).exp()
}

fn now(ctx: &egui::Context) -> f64 {
    ctx.input(|input| input.time)
}

/// Reads a `f32` animation value kept in egui temp storage.
fn anim_get(ctx: &egui::Context, key: &str) -> f32 {
    ctx.data_mut(|data| data.get_temp::<f32>(egui::Id::new(("showcase-anim", key))).unwrap_or(0.0))
}

fn anim_set(ctx: &egui::Context, key: &str, value: f32) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::new(("showcase-anim", key)), value));
}

fn anim_step(ctx: &egui::Context, key: &str, target: f32, speed: f32) -> f32 {
    let dt = ctx.input(|input| input.stable_dt).clamp(0.001, 0.05);
    let current = anim_get(ctx, key);
    let next = current + (target - current) * approach(dt, speed);
    anim_set(ctx, key, next);
    next
}

/// Soft shadow + translucent tinted card: the shared "frosted glass" look.
fn glass(
    painter: &Painter,
    rect: Rect,
    radius: u8,
    tint: Color32,
    border: Color32,
    shadow: bool,
) {
    if shadow {
        for (spread, alpha) in [(2.0_f32, 26_u8), (6.0, 16), (11.0, 9)] {
            painter.rect_filled(
                rect.expand(spread),
                CornerRadius::same(radius.saturating_add(spread as u8)),
                Color32::from_black_alpha(alpha),
            );
        }
    }
    painter.rect_filled(rect, CornerRadius::same(radius), tint);
    painter.rect_stroke(
        rect,
        CornerRadius::same(radius),
        Stroke::new(1.0, border),
        egui::StrokeKind::Inside,
    );
}

fn panel_tint(theme: &Theme) -> Color32 {
    rgba(col(theme.elevated), 208)
}

fn panel_border(theme: &Theme) -> Color32 {
    rgba(col(theme.border), 200)
}

/// Allocates a floating layer at a non-overlapping anchor position.
fn float_layer(
    ctx: &egui::Context,
    id: &str,
    anchor_name: &str,
    size: Vec2,
    margin: f32,
    add: impl FnOnce(&mut egui::Ui, Rect),
) {
    let bounds = ctx.content_rect();
    let desired = better_rsui::floating::anchor(bounds, anchor_name, size, margin);
    let rect = better_rsui::floating::place(ctx, id, bounds, size, desired, 10.0);
    egui::Area::new(egui::Id::new(("showcase-area", id)))
        .order(egui::Order::Foreground)
        .fixed_pos(rect.min)
        .constrain(false)
        .interactable(true)
        .show(ctx, |ui| {
            ui.set_min_size(size);
            let (area, _) = ui.allocate_exact_size(size, Sense::hover());
            add(ui, area);
        });
}

// ---------------------------------------------------------------------------
// plugin 1: floating orb (悬浮球)
// ---------------------------------------------------------------------------

fn orb_plugin(context: &mut WidgetContext<'_>) -> Option<Event> {
    let state = &*context.state;
    let theme = context.theme;
    let open = state.boolean_or("orb.open", false);
    let ctx = context.ui.ctx().clone();
    let progress = anim_step(&ctx, "orb.open", if open { 1.0 } else { 0.0 }, 16.0);
    let size = Vec2::new(60.0 + progress * 188.0, 60.0);
    let accent = col(theme.accent);
    let accent_hover = col(theme.accent_hover);
    let on_accent = col(theme.on_accent);
    let mut clicked: Option<&'static str> = None;

    float_layer(&ctx, "orb", "bottom-right", size, 18.0, |ui, area| {
        let orb_center = Pos2::new(area.right() - 30.0, area.center().y);
        let orb_rect = Rect::from_center_size(orb_center, Vec2::splat(56.0));
        let orb_response = ui.interact(orb_rect, ui.id().with("orb-main"), Sense::click());
        let hover = anim_step(
            &ctx,
            "orb.hover",
            if orb_response.hovered() || open { 1.0 } else { 0.0 },
            14.0,
        );
        // Satellites slide out to the left of the orb.
        let satellites: [(&str, &str, &str); 3] = [
            ("orb-sat-menu", "菜单", "orb:menu"),
            ("orb-sat-toast", "通知", "orb:toast"),
            ("orb-sat-theme", "主题", "orb:theme"),
        ];
        if progress > 0.02 {
            for (index, (id, label, action)) in satellites.iter().enumerate() {
                let travel = progress * (210.0 - index as f32 * 64.0);
                let center = Pos2::new(orb_center.x - travel, orb_center.y);
                let alpha = (progress * 1.4 - 0.2).clamp(0.0, 1.0);
                let cell = Rect::from_center_size(center, Vec2::splat(46.0 * (0.6 + 0.4 * alpha)));
                let hit = ui.interact(cell, ui.id().with(id), Sense::click());
                let hov = anim_step(&ctx, id, if hit.hovered() { 1.0 } else { 0.0 }, 16.0);
                let fill = rgba(mix(col(theme.surface), accent_hover, hov), (200.0 * alpha) as u8);
                glass(&ui.painter(), cell, 14, fill, rgba(col(theme.border), (160.0 * alpha) as u8), true);
                ui.painter().text(
                    center,
                    Align2::CENTER_CENTER,
                    *label,
                    FontId::proportional(13.0),
                    rgba(col(theme.text), (255.0 * alpha) as u8),
                );
                if hit.clicked() {
                    clicked = Some(match *action {
                        "orb:menu" => "orb:menu",
                        "orb:toast" => "orb:toast",
                        _ => "orb:theme",
                    });
                }
            }
        }
        // The orb itself: accent bubble with a soft halo while hovered.
        let r = 26.0 + hover * 2.5;
        let halo = 34.0 + hover * 10.0;
        ui.painter().circle_filled(
            orb_center,
            halo,
            rgba(accent, ((1.0 - hover) * 22.0 + 12.0) as u8),
        );
        let fill = mix(accent, accent_hover, hover);
        ui.painter().circle_filled(orb_center, r + 3.0, rgba(Color32::BLACK, 40));
        ui.painter().circle_filled(orb_center, r, fill);
        // Three little dots / a chevron that rotates when opened.
        let angle = progress * std::f32::consts::FRAC_PI_2;
        let (s, c) = (angle.sin(), angle.cos());
        for offset in [-7.0_f32, 0.0, 7.0] {
            let p = Pos2::new(
                orb_center.x + (offset * c - 0.0 * s),
                orb_center.y + offset * s,
            );
            ui.painter().circle_filled(p, 2.4, on_accent);
        }
        if orb_response.clicked() {
            clicked = Some("orb:toggle");
        }
    });

    clicked.map(|action| Event::click(action))
}

// ---------------------------------------------------------------------------
// plugin 2: quick dock (bottom-center, hover magnify)
// ---------------------------------------------------------------------------

fn dock_plugin(context: &mut WidgetContext<'_>) -> Option<Event> {
    let theme = context.theme;
    let active_page = context.state.text("page").unwrap_or_default();
    let ctx = context.ui.ctx().clone();
    let items: [(&str, &str, &str); 5] = [
        ("home", "首", "home"),
        ("theme", "题", "theme"),
        ("motion", "动", "motion"),
        ("heavy", "重", "heavy"),
        ("plugins", "插", "plugins"),
    ];
    let base = 46.0;
    let gap = 10.0;
    let pad = 12.0;
    let width = items.len() as f32 * base + (items.len() - 1) as f32 * gap + pad * 2.0;
    let size = Vec2::new(width, 72.0);
    let mut clicked: Option<String> = None;

    float_layer(&ctx, "dock", "bottom-center", size, 16.0, |ui, area| {
        let lift = anim_step(&ctx, "dock.lift", 1.0, 10.0);
        let bar = Rect::from_min_size(
            Pos2::new(area.left(), area.top() + (1.0 - lift) * 14.0),
            Vec2::new(area.width(), 64.0),
        );
        glass(
            &ui.painter(),
            bar,
            20,
            rgba(col(theme.elevated), 196),
            rgba(col(theme.border), 190),
            true,
        );
        for (index, (id, glyph, page)) in items.iter().enumerate() {
            let slot_center = Pos2::new(
                bar.left() + pad + base / 2.0 + index as f32 * (base + gap),
                bar.center().y,
            );
            let hit_rect = Rect::from_center_size(slot_center, Vec2::new(base + gap, 64.0));
            let hit = ui.interact(hit_rect, ui.id().with(("dock-item", *id)), Sense::click());
            let hover = anim_step(&ctx, &format!("dock.{id}"), if hit.hovered() { 1.0 } else { 0.0 }, 18.0);
            let selected = active_page == *page;
            let scale = 1.0 + hover * 0.22;
            let half = base * 0.5 * scale;
            let center = Pos2::new(slot_center.x, slot_center.y - hover * 9.0);
            let cell = Rect::from_center_size(center, Vec2::splat(half * 2.0));
            let fill = if selected {
                col(theme.accent)
            } else {
                rgba(mix(col(theme.surface), col(theme.accent), hover * 0.55), 255)
            };
            let radius = (14.0 * scale) as u8;
            if hover > 0.02 {
                ui.painter().circle_filled(
                    center + Vec2::new(0.0, 2.0),
                    half * 0.9,
                    rgba(col(theme.accent), (40.0 * hover) as u8),
                );
            }
            ui.painter().rect_filled(cell, CornerRadius::same(radius), fill);
            ui.painter().rect_stroke(
                cell,
                CornerRadius::same(radius),
                Stroke::new(1.0, rgba(col(theme.text), 26 + (60.0 * hover) as u8)),
                egui::StrokeKind::Inside,
            );
            let text_color = if selected {
                col(theme.on_accent)
            } else {
                col(theme.text)
            };
            ui.painter().text(
                center,
                Align2::CENTER_CENTER,
                *glyph,
                FontId::proportional(18.0 * scale),
                text_color,
            );
            if selected {
                ui.painter().circle_filled(
                    Pos2::new(center.x, bar.bottom() - 6.0),
                    2.2,
                    col(theme.accent),
                );
            }
            if hover > 0.3 {
                let label = match *page {
                    "home" => "首页",
                    "theme" => "主题与背景",
                    "motion" => "动画与特效",
                    "heavy" => "重页面（缓存）",
                    _ => "插件",
                };
                let tip_rect = Rect::from_center_size(
                    Pos2::new(center.x, bar.top() - 16.0),
                    Vec2::new(label.chars().count() as f32 * 13.0 + 18.0, 24.0),
                );
                glass(
                    &ui.painter(),
                    tip_rect,
                    10,
                    rgba(col(theme.elevated), (225.0 * hover) as u8),
                    rgba(col(theme.border), (170.0 * hover) as u8),
                    false,
                );
                ui.painter().text(
                    tip_rect.center(),
                    Align2::CENTER_CENTER,
                    label,
                    FontId::proportional(11.5),
                    rgba(col(theme.text), (255.0 * hover) as u8),
                );
            }
            if hit.clicked() && !selected {
                clicked = Some(format!("nav:{page}"));
            }
        }
    });

    clicked.map(Event::click)
}

// ---------------------------------------------------------------------------
// plugin 3: now playing (bottom-left)
// ---------------------------------------------------------------------------

fn media_plugin(context: &mut WidgetContext<'_>) -> Option<Event> {
    let theme = context.theme;
    let playing = context.state.boolean_or("media.playing", true);
    let track = context.state.number("media.track").unwrap_or(0.0) as i64;
    let ctx = context.ui.ctx().clone();
    let time = now(&ctx);
    let size = Vec2::new(268.0, 62.0);
    let accent = col(theme.accent);
    let mut action: Option<&'static str> = None;

    float_layer(&ctx, "media", "bottom-left", size, 18.0, |ui, area| {
        let hover_in = anim_step(
            &ctx,
            "media.hover",
            if area.contains(ui.ctx().pointer_latest_pos().unwrap_or(Pos2::new(-999.0, -999.0))) { 1.0 } else { 0.0 },
            12.0,
        );
        glass(
            &ui.painter(),
            area,
            18,
            panel_tint(theme),
            rgba(mix(col(theme.border), accent, hover_in * 0.5), 210),
            true,
        );
        let painter = ui.painter();
        // Album art: a slowly rotating gradient tile.
        let art_rect = Rect::from_min_size(area.min + Vec2::new(10.0, 9.0), Vec2::splat(44.0));
        painter.rect_filled(art_rect, CornerRadius::same(12), mix(accent, col(theme.surface), 0.45));
        let spin = time * if playing { 0.9 } else { 0.0 };
        for k in 0..3 {
            let a = spin + k as f64 * 2.094;
            let p = art_rect.center() + Vec2::new(a.cos() as f32, a.sin() as f32) * 12.0;
            painter.circle_filled(p, 5.0, rgba(col(theme.on_accent), 70 + k as u8 * 40));
        }
        painter.circle_filled(art_rect.center(), 4.0, col(theme.window));
        let titles = ["Aurora Drift", "Glass Horizon", "Paper Planes"];
        let title = titles[(track.rem_euclid(3)) as usize];
        painter.text(
            Pos2::new(art_rect.right() + 10.0, area.top() + 17.0),
            Align2::LEFT_CENTER,
            title,
            FontId::proportional(13.5),
            col(theme.text),
        );
        painter.text(
            Pos2::new(art_rect.right() + 10.0, area.top() + 33.0),
            Align2::LEFT_CENTER,
            format!("better-rsui audio · {} of 3", track.rem_euclid(3) + 1),
            FontId::proportional(10.5),
            col(theme.muted),
        );
        // Animated equaliser bars.
        let bars = 14;
        let progress = ((time * 0.08 + track as f64 * 0.31) % 1.0) as f32;
        for b in 0..bars {
            let x = art_rect.right() + 10.0 + b as f32 * 9.0;
            let phase = time as f32 * 5.0 + b as f32 * 0.7;
            let amp = if playing {
                0.25 + 0.75 * (phase.sin() * 0.5 + 0.5).powi(2)
            } else {
                0.14
            };
            let played = (b as f32 / bars as f32) < progress;
            let h = 4.0 + amp * 14.0;
            painter.rect_filled(
                Rect::from_min_max(
                    Pos2::new(x, area.bottom() - 12.0 - h),
                    Pos2::new(x + 5.0, area.bottom() - 12.0),
                ),
                CornerRadius::same(2),
                if played { accent } else { rgba(col(theme.text), 54) },
            );
        }
        // Play / pause control.
        let button_center = Pos2::new(area.right() - 26.0, area.center().y);
        let button = Rect::from_center_size(button_center, Vec2::splat(34.0));
        let hit = ui.interact(button, ui.id().with("media-toggle"), Sense::click());
        let bounce = anim_step(&ctx, "media.btn", if hit.hovered() { 1.0 } else { 0.0 }, 18.0);
        painter.circle_filled(button_center, 17.0, mix(accent, col(theme.accent_hover), bounce));
        if playing {
            for dx in [-3.5_f32, 1.0] {
                painter.rect_filled(
                    Rect::from_center_size(button_center + Vec2::new(dx, 0.0), Vec2::new(3.6, 12.0)),
                    CornerRadius::same(1),
                    col(theme.on_accent),
                );
            }
        } else {
            painter.add(egui::Shape::convex_polygon(
                vec![
                    button_center + Vec2::new(-3.5, -6.0),
                    button_center + Vec2::new(-3.5, 6.0),
                    button_center + Vec2::new(6.0, 0.0),
                ],
                col(theme.on_accent),
                Stroke::NONE,
            ));
        }
        if hit.clicked() {
            action = Some("media:toggle");
        }
        // Clicking the title area skips to the next track.
        let info_rect = Rect::from_min_max(art_rect.right_top(), Pos2::new(button.left(), area.bottom()));
        let info_hit = ui.interact(info_rect, ui.id().with("media-info"), Sense::click());
        if info_hit.clicked() {
            action = Some("media:next");
        }
    });

    action.map(Event::click)
}

// ---------------------------------------------------------------------------
// plugin 4: performance HUD (top-right)
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct HudHistory(Vec<f32>);

fn hud_plugin(context: &mut WidgetContext<'_>) -> Option<Event> {
    let theme = context.theme;
    let ctx = context.ui.ctx().clone();
    let dt = ctx.input(|input| input.stable_dt).clamp(0.000_5, 0.25);
    let mut history: HudHistory = ctx
        .data_mut(|data| data.get_temp(egui::Id::new("showcase-hud-history")))
        .unwrap_or(HudHistory(Vec::new()));
    history.0.push(dt * 1000.0);
    if history.0.len() > 56 {
        history.0.remove(0);
    }
    let avg: f32 = history.0.iter().sum::<f32>() / history.0.len().max(1) as f32;
    let peak = history.0.iter().copied().fold(0.1_f32, f32::max);
    ctx.data_mut(|data| data.insert_temp(egui::Id::new("showcase-hud-history"), history.clone()));
    let frames = context.state.number("frames").unwrap_or(0.0) as u64;
    let clicks = context.state.number("clicks").unwrap_or(0.0) as u64;
    let size = Vec2::new(226.0, 46.0);
    let accent = col(theme.accent);
    let ok = col(theme.success);
    let warn = col(theme.warning);

    float_layer(&ctx, "hud", "top-right", size, 16.0, |ui, area| {
        glass(&ui.painter(), area, 15, panel_tint(theme), panel_border(theme), true);
        let painter = ui.painter();
        let fps = if avg > 0.01 { 1000.0 / avg } else { 0.0 };
        let dot = if avg < 12.0 { ok } else if avg < 24.0 { warn } else { col(theme.danger) };
        painter.circle_filled(Pos2::new(area.left() + 16.0, area.center().y), 4.5, dot);
        painter.text(
            Pos2::new(area.left() + 27.0, area.top() + 15.0),
            Align2::LEFT_CENTER,
            format!("{fps:.0} FPS · {avg:.2} ms"),
            FontId::proportional(12.5),
            col(theme.text),
        );
        painter.text(
            Pos2::new(area.left() + 27.0, area.top() + 32.0),
            Align2::LEFT_CENTER,
            format!("峰值 {peak:.1} ms · {frames} 帧 · {clicks} 次点击"),
            FontId::proportional(10.0),
            col(theme.muted),
        );
        // Sparkline column chart: each bar is one recent frame time.
        let chart_left = area.right() - 74.0;
        let chart_bottom = area.bottom() - 10.0;
        let count = history.0.len().min(22);
        for (index, ms) in history.0.iter().rev().take(count).enumerate().rev() {
            let x = chart_left + index as f32 * 3.1;
            let h = ((ms / 33.0).clamp(0.08, 1.0)) * 24.0;
            let color = if *ms < 12.0 { accent } else if *ms < 24.0 { warn } else { col(theme.danger) };
            painter.rect_filled(
                Rect::from_min_max(Pos2::new(x, chart_bottom - h), Pos2::new(x + 2.0, chart_bottom)),
                CornerRadius::same(1),
                rgba(color, 210),
            );
        }
    });
    // Keep the HUD (and the animations behind it) alive.
    ctx.request_repaint();
    None
}

// ---------------------------------------------------------------------------
// plugin 5: toast notifications (top-center)
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct ToastList {
    seen_seq: f64,
    items: Vec<(String, String, f64)>,
}

fn toast_plugin(context: &mut WidgetContext<'_>) -> Option<Event> {
    let theme = context.theme;
    let ctx = context.ui.ctx().clone();
    let time = now(&ctx);
    let seq = context.state.number("toast.seq").unwrap_or(0.0);
    let last = context.state.text("toast.last").unwrap_or_default().to_owned();
    let title = context.state.text("toast.title").unwrap_or_else(|| "better-rsui".to_owned()).to_owned();
    let mut list: ToastList = ctx
        .data_mut(|data| data.get_temp(egui::Id::new("showcase-toasts")))
        .unwrap_or(ToastList {
            seen_seq: seq,
            items: Vec::new(),
        });
    if seq > list.seen_seq + 0.5 && !last.is_empty() {
        list.seen_seq = seq;
        list.items.push((title, last, time));
        if list.items.len() > 4 {
            list.items.remove(0);
        }
    }
    let life = 3.6;
    let before = list.items.len();
    list.items.retain(|(_, _, born)| time - born < life);
    let count = list.items.len();
    ctx.data_mut(|data| data.insert_temp(egui::Id::new("showcase-toasts"), list.clone()));
    if count == 0 {
        let _ = before;
        return None;
    }
    let size = Vec2::new(320.0, count as f32 * 62.0 + 8.0);
    let accent = col(theme.accent);
    let ok = col(theme.success);
    let items = list.items.clone();

    float_layer(&ctx, "toasts", "top-center", size, 62.0, |ui, area| {
        ui.painter().add(egui::Shape::Noop);
        for (index, (title, body, born)) in items.iter().enumerate() {
            let age = (time - born) as f32;
            let enter = (age / 0.22).clamp(0.0, 1.0);
            let exit = ((life as f32 - age) / 0.5).clamp(0.0, 1.0);
            let alpha = enter.min(exit);
            let slide = (1.0 - enter) * -26.0 + (1.0 - exit) * 26.0;
            let top = area.top() + 4.0 + index as f32 * 62.0;
            let rect = Rect::from_min_size(Pos2::new(area.left(), top + slide), Vec2::new(320.0, 54.0));
            glass(
                &ui.painter(),
                rect,
                15,
                rgba(col(theme.elevated), (215.0 * alpha) as u8),
                rgba(accent, (170.0 * alpha) as u8),
                alpha > 0.5,
            );
            ui.painter().rect_filled(
                Rect::from_min_size(rect.min + Vec2::new(8.0, 10.0), Vec2::new(4.0, 34.0)),
                CornerRadius::same(2),
                rgba(ok, (255.0 * alpha) as u8),
            );
            ui.painter().text(
                Pos2::new(rect.left() + 22.0, rect.top() + 18.0),
                Align2::LEFT_CENTER,
                title,
                FontId::proportional(13.0),
                rgba(col(theme.text), (255.0 * alpha) as u8),
            );
            ui.painter().text(
                Pos2::new(rect.left() + 22.0, rect.top() + 37.0),
                Align2::LEFT_CENTER,
                body,
                FontId::proportional(11.0),
                rgba(col(theme.muted), (255.0 * alpha) as u8),
            );
        }
    });
    ctx.request_repaint();
    None
}

// ---------------------------------------------------------------------------
// plugin 6 (in-page widget): dependency-free area chart for the heavy page
// ---------------------------------------------------------------------------

fn spark_widget(context: &mut WidgetContext<'_>) -> Option<Event> {
    let theme = context.theme;
    let load = context.state.number("load").unwrap_or(50.0) as f32;
    let width = context.ui.available_width().max(160.0);
    let (rect, _) = context.ui.allocate_exact_size(Vec2::new(width, 96.0), Sense::hover());
    let painter = context.ui.painter();
    painter.rect_filled(rect, CornerRadius::same(12), rgba(col(theme.surface), 170));
    let accent = col(theme.accent);
    let points: Vec<Pos2> = (0..48)
        .map(|i| {
            let x = i as f32 / 47.0;
            let wave = ((x * 9.0 + load * 0.06).sin() * 0.5 + 0.5) * 0.55
                + ((x * 23.0 + load * 0.11).cos() * 0.5 + 0.5) * 0.25
                + 0.12;
            Pos2::new(
                rect.left() + 10.0 + x * (rect.width() - 20.0),
                rect.bottom() - 12.0 - wave * (rect.height() - 26.0),
            )
        })
        .collect();
    let mut polygon = points.clone();
    polygon.push(Pos2::new(rect.right() - 10.0, rect.bottom() - 12.0));
    polygon.push(Pos2::new(rect.left() + 10.0, rect.bottom() - 12.0));
    painter.add(egui::Shape::convex_polygon(polygon, rgba(accent, 44), Stroke::NONE));
    painter.add(egui::Shape::line(points, Stroke::new(2.0, accent)));
    painter.text(
        rect.left_top() + Vec2::new(12.0, 14.0),
        Align2::LEFT_CENTER,
        format!("实时负载 · {load:.0}%"),
        FontId::proportional(11.0),
        col(theme.muted),
    );
    None
}

struct ShowcasePlugins;

impl Plugin for ShowcasePlugins {
    fn name(&self) -> &'static str {
        "showcase"
    }

    fn widgets(&self) -> Vec<(&'static str, RenderFn)> {
        vec![("spark", spark_widget as RenderFn)]
    }
}

/// Five separate plugins so the XML can mount/unmount each one individually
/// with `action="plugin:toggle=<name>"` — the Electron-style dynamic
/// registration demo. All five contribute to the same `showcase-floats` seat in
/// registration order; `floating::place` guarantees they never overlap even
/// when two of them ask for the very same anchor.
struct OrbPlugin;
struct DockPlugin;
struct MediaPlugin;
struct HudPlugin;
struct ToastPlugin;

impl Plugin for OrbPlugin {
    fn name(&self) -> &'static str {
        "orb"
    }
    fn slots(&self) -> Vec<(&'static str, RenderFn)> {
        vec![("showcase-floats", orb_plugin as RenderFn)]
    }
}
impl Plugin for DockPlugin {
    fn name(&self) -> &'static str {
        "dock"
    }
    fn slots(&self) -> Vec<(&'static str, RenderFn)> {
        vec![("showcase-floats", dock_plugin as RenderFn)]
    }
}
impl Plugin for MediaPlugin {
    fn name(&self) -> &'static str {
        "media"
    }
    fn slots(&self) -> Vec<(&'static str, RenderFn)> {
        vec![("showcase-floats", media_plugin as RenderFn)]
    }
}
impl Plugin for HudPlugin {
    fn name(&self) -> &'static str {
        "hud"
    }
    fn slots(&self) -> Vec<(&'static str, RenderFn)> {
        vec![("showcase-floats", hud_plugin as RenderFn)]
    }
}
impl Plugin for ToastPlugin {
    fn name(&self) -> &'static str {
        "toast"
    }
    fn slots(&self) -> Vec<(&'static str, RenderFn)> {
        vec![("showcase-floats", toast_plugin as RenderFn)]
    }
}

// ---------------------------------------------------------------------------
// a custom background renderer registered as `custom:stars`
// ---------------------------------------------------------------------------

fn stars_background() -> Box<dyn better_rsui::background::Background> {
    let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
    let mut stars = Vec::new();
    for _ in 0..140 {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let x = ((seed >> 33) as f32) / (1u64 << 31) as f32;
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let y = ((seed >> 33) as f32) / (1u64 << 31) as f32;
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let speed = 0.02 + (((seed >> 40) as f32) / (1u64 << 24) as f32) * 0.08;
        stars.push((x, y, speed));
    }
    Box::new(
        better_rsui::background::custom(move |cx| {
            let t = cx.time as f32;
            let rect = cx.rect;
            cx.painter.rect_filled(rect, CornerRadius::ZERO, Color32::from_rgb(6, 8, 22));
            // Slow nebula glow.
            let glow_center = rect.center() + Vec2::new((t * 0.2).sin() * rect.width() * 0.2, (t * 0.13).cos() * rect.height() * 0.15);
            for step in (1..=6).rev() {
                let radius = rect.width() * 0.07 * step as f32;
                cx.painter.circle_filled(glow_center, radius, Color32::from_rgba_unmultiplied(70, 50, 160, 9));
            }
            for (x, y, speed) in &stars {
                let px = rect.left() + x * rect.width();
                let py = rect.top() + (y + t * speed * 0.15).fract() * rect.height();
                let twinkle = ((t * 2.2 + x * 40.0).sin() * 0.5 + 0.5) * 0.7 + 0.3;
                let radius = 0.8 + (1.0 - y) * 1.5;
                cx.painter.circle_filled(
                    Pos2::new(px, py),
                    radius,
                    Color32::from_rgba_unmultiplied(220, 226, 255, (twinkle * 190.0) as u8),
                );
            }
        })
        .animated(true)
        .with_label("custom:stars"),
    )
}

fn resolve_dir() -> std::path::PathBuf {
    if let Ok(dir) = std::env::var("SHOWCASE_DIR") {
        return std::path::PathBuf::from(dir);
    }
    // Walk up from the executable so `cargo run` from the repository root
    // (exe in showcase/target/release) still finds `showcase/assets`.
    if let Ok(exe) = std::env::current_exe() {
        let mut cursor = exe.parent();
        while let Some(dir) = cursor {
            if dir.join("assets").is_dir() {
                return dir.to_path_buf();
            }
            cursor = dir.parent();
        }
    }
    std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."))
}

fn main() -> better_rsui::Result<()> {
    let log_path = std::env::var("SHOWCASE_LOG").unwrap_or_else(|_| "showcase-events.log".to_owned());
    let _ = std::fs::write(&log_path, String::new());
    if let Ok(mut guard) = LOG_PATH.lock() {
        *guard = Some(log_path.clone());
    }
    log(&format!("[showcase] t={} boot", epoch_ms()));

    let mut state = State::new();
    state.set(
        "page",
        std::env::var("SHOWCASE_PAGE").unwrap_or_else(|_| "home".to_owned()),
    );
    state.set("orb.open", false);
    state.set("media.playing", true);
    state.set("media.track", 0.0);
    state.set("toast.seq", 0.0);
    state.set("toast.last", "");
    state.set("toast.title", "better-rsui");
    state.set("clicks", 0.0);
    state.set("status", "就绪");
    state.set("tab", 0.0);
    state.set("seg", 0.0);
    state.set("load", 48.0);
    state.set("query", "");
    state.set("rows", 0.0);
    state.set("frames", 0.0);
    state.set("nodes", 0.0);
    state.set("volume", 64.0);
    state.set("notify-ok", false);

    let dir = resolve_dir();
    state.set("dir", dir.display().to_string());
    log(&format!("[showcase] dir={}", dir.display()));
    // `SHOWCASE_LOAD=1` (or starting on the heavy page) pre-fills the list, so
    // a benchmark or a screenshot run does not need a click first.
    if std::env::var("SHOWCASE_LOAD").is_ok() || state.text("page").as_deref() == Some("heavy") {
        load_items(&mut state);
    }

    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        persist_window: false,
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1360.0, 720.0])
            .with_min_inner_size([900.0, 520.0])
            .with_position([30.0, 6.0])
            .with_title("better-rsui · Showcase"),
        ..Default::default()
    };

    let mut frames_since = 0u32;
    let mut builder = AppBuilder::from_xml(include_str!("../ui.xml"))?
        .with_base_dir(dir)
        .with_native_options(options)
        .page(XmlPage::inline("home", "首页", include_str!("../pages/home.xml")))
        .page(XmlPage::inline("theme", "主题与背景", include_str!("../pages/theme.xml")))
        .page(XmlPage::inline("motion", "动画与特效", include_str!("../pages/motion.xml")))
        .page(XmlPage::inline("heavy", "重页面 · 缓存", include_str!("../pages/heavy.xml")))
        .page(XmlPage::inline("plugins", "插件", include_str!("../pages/plugins.xml")))
        .with_initial_state(state)
        .with_background_factory("stars", stars_background)
        .plugin(ShowcasePlugins)
        .plugin(OrbPlugin)
        .plugin(DockPlugin)
        .plugin(MediaPlugin)
        .plugin(HudPlugin)
        .plugin(ToastPlugin);
    // `SHOWCASE_BG=desktop` lets an automated run start on the blurred desktop
    // wallpaper without clicking the button first.
    if let Ok(spec) = std::env::var("SHOWCASE_BG") {
        match spec.trim() {
            "desktop" | "wallpaper" => {
                builder = builder
                    .with_background(better_rsui::background::DesktopBackground::new(None));
            }
            other if other.starts_with("desktop:") => {
                let path = other.trim_start_matches("desktop:").trim();
                builder = builder.with_background(
                    better_rsui::background::DesktopBackground::new(Some(path.into())),
                );
            }
            other => log(&format!("[showcase] SHOWCASE_BG `{other}` ignored (use `desktop`)")),
        }
    }
    builder
        .on_event(move |state, event| {
            let is_click = matches!(event.kind, EventKind::Click);
            let clicks = state.number("clicks").unwrap_or(0.0) + if is_click { 1.0 } else { 0.0 };
            state.set("clicks", clicks);
            frames_since += 1;
            if frames_since.is_multiple_of(20) {
                state.set("frames", state.number("frames").unwrap_or(0.0) + 20.0);
            }
            let action = event.action.clone();
            let kind = match &event.kind {
                EventKind::Click => "click".to_owned(),
                EventKind::Changed { key, value } => format!("changed {key}={value:?}"),
            };
            log(&format!(
                "[showcase] t={} kind={} action={} clicks={:.0} page={}",
                epoch_ms(),
                kind,
                action,
                clicks,
                state.text("page").unwrap_or_default(),
            ));

            if let Some(page) = action.strip_prefix("nav:") {
                state.set("page", page.to_owned());
                state.set("status", format!("切到页面：{page}"));
            } else if action == "orb:toggle" {
                let open = !state.boolean_or("orb.open", false);
                state.set("orb.open", open);
                state.set("status", if open { "悬浮球展开" } else { "悬浮球收起" });
            } else if action == "orb:menu" {
                state.set("orb.open", false);
                push_toast(state, "悬浮球菜单", "点击了「菜单」卫星按钮");
            } else if action == "orb:toast" {
                state.set("orb.open", false);
                push_toast(state, "悬浮球通知", "这是一条由悬浮球触发的通知");
                log(&format!("[showcase] t={} kind=toast text=orb-notify", epoch_ms()));
            } else if action == "orb:theme" {
                // The runtime consumed the actual switch; this branch mirrors
                // what the user sees in the status bar.
                state.set("orb.open", false);
                state.set("status", "悬浮球：切换深浅色");
            } else if action == "media:toggle" {
                let playing = !state.boolean_or("media.playing", true);
                state.set("media.playing", playing);
                state.set("status", if playing { "播放" } else { "暂停" });
            } else if action == "media:next" {
                let next = state.number("media.track").unwrap_or(0.0) + 1.0;
                state.set("media.track", next);
                state.set("status", format!("下一首：{}", next as i64 % 3 + 1));
            } else if let Some(text) = action.strip_prefix("toast:") {
                let (title, body) = text.split_once('|').unwrap_or(("better-rsui", text));
                push_toast(state, title.trim(), body.trim());
                log(&format!("[showcase] t={} kind=toast text={}", epoch_ms(), text));
            } else if action == "heavy:load" {
                load_items(state);
            } else if let Some(id) = action.strip_prefix("heavy:pick:") {
                state.set("picked", id.to_owned());
                state.set("status", format!("选中 {id}"));
            } else if action == "sys:notify" {
                push_toast(state, "系统通知", "已请求桌面通知（后台线程）");
            }
        })
        .launch()
}

fn push_toast(state: &mut State, title: &str, body: &str) {
    let seq = state.number("toast.seq").unwrap_or(0.0) + 1.0;
    state.set("toast.seq", seq);
    state.set("toast.title", title.to_owned());
    state.set("toast.last", body.to_owned());
    state.set("status", format!("通知：{title} — {body}"));
}

/// Fills the heavy page's list (optionally filtered by `query`).
fn load_items(state: &mut State) {
    let mut items = Vec::new();
    let query = state.text("query").unwrap_or_default().to_lowercase();
    for i in 0..300u32 {
        let title = format!("工作项 #{:04} · 负载采样 {}", 1000 + i, i * 7 % 97);
        if !query.is_empty() && !title.to_lowercase().contains(&query) {
            continue;
        }
        let tone = match i % 4 {
            0 => "danger",
            1 => "warning",
            2 => "success",
            _ => "accent",
        };
        items.push(Value::map([
            ("id", format!("item-{i}")),
            ("title", title),
            ("state", match i % 4 { 0 => "阻塞", 1 => "等待", 2 => "完成", _ => "进行中" }.to_owned()),
            ("tone", tone.to_owned()),
            ("value", format!("{:.1} ms", 2.0 + (i as f32 * 1.7).sin().abs() * 9.0)),
        ]));
    }
    state.set("rows", items.len() as f64);
    state.set("items", Value::list(items));
    let rows = state.number("rows").unwrap_or(0.0);
    state.set("status", format!("已生成 {rows} 行"));
}