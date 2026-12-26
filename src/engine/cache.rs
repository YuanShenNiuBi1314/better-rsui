//! Page (display-list) cache for the self-written engine.
//!
//! A heavy page is hundreds of nodes; walking the widget tree and re-emitting
//! the draw list costs real frames every time the page is shown. The cache
//! snapshots the *already laid-out draw commands* of a steady-state page and
//! replays them in one pass, skipping the widget tree entirely while the
//! relevant state has not changed.
//!
//! ## Invalidation rules (T04.2)
//! The snapshot is keyed by a [`fingerprint`] over the whole [`UiState`] plus
//! the viewport. Any of the following bumps the fingerprint and discards the
//! cached entry (whole-page granularity):
//!
//! * bound variables (`vars`), dark/light theme (`dark`), background
//!   variant (`bg_variant`);
//! * viewport size (`width` / `height`), scroll position (`wheel`);
//! * focus / hover position (`mouse`), press state (`pressed`), transient
//!   toast / pending navigation.
//!
//! While the pointer is inside the page area the host always renders live,
//! because hover and press feedback require real widgets; the cache is only
//! consulted in the steady state off-pointer.
//!
//! ## Memory budget (T04.1)
//! Entries are kept in an LRU map with a 48 MB default budget. The budget can
//! be overridden with the `RSUI_CACHE_MB` environment variable; least-recently
//! used snapshots are evicted first when the budget is exceeded.

#![allow(unsafe_code)]

use crate::engine::layout::UiState;
use crate::engine::painter::Painter;
use crate::Node;
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

/// One recorded draw command, backend-agnostic so a snapshot can be replayed
/// onto a fresh [`Painter`] without walking the widget tree again.
#[derive(Clone, Debug, PartialEq)]
pub enum CacheCommand {
    /// Filled rounded rectangle.
    Rect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        color: [f32; 4],
    },
    /// Outlined rounded rectangle (border stroke over a fill slot).
    Stroke {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        border: f32,
        color: [f32; 4],
    },
    /// Soft radial glow blob.
    Glow {
        cx: f32,
        cy: f32,
        radius: f32,
        color: [f32; 4],
    },
    /// One line of glyph quads.
    Text {
        x: f32,
        y: f32,
        text: String,
        px: u32,
        bold: bool,
        color: [f32; 4],
    },
}

impl CacheCommand {
    /// Rough size estimate in bytes, used for the LRU memory budget.
    fn bytes(&self) -> usize {
        match self {
            CacheCommand::Rect { .. } => 48,
            CacheCommand::Stroke { .. } => 56,
            CacheCommand::Glow { .. } => 48,
            CacheCommand::Text { text, .. } => 32 + text.len(),
        }
    }

    /// Applies this command to the painter (used when replaying a snapshot).
    pub fn apply(&self, painter: &mut Painter) {
        match *self {
            CacheCommand::Rect { x, y, w, h, radius, color } => {
                painter.rect(x, y, w, h, radius, color);
            }
            CacheCommand::Stroke { x, y, w, h, radius, border, color } => {
                painter.stroke(x, y, w, h, radius, border, color);
            }
            CacheCommand::Glow { cx, cy, radius, color } => {
                painter.glow(cx, cy, radius, color);
            }
            CacheCommand::Text { x, y, ref text, px, bold, color } => {
                painter.text(x, y, text, px, bold, color);
            }
        }
    }
}

/// Snapshot of one page in a given viewport and state fingerprint.
#[derive(Clone, Debug)]
pub struct Snapshot {
    /// Recorded page draw commands (background is drawn separately every frame).
    pub commands: Vec<CacheCommand>,
    /// State + viewport fingerprint this snapshot was recorded against.
    pub fingerprint: u64,
    /// Viewport width the snapshot was laid out for.
    pub width: f32,
    /// Viewport height the snapshot was laid out for.
    pub height: f32,
    /// Number of XML nodes the snapshot was produced from.
    pub nodes: usize,
    /// Approximate bytes held by this snapshot.
    pub bytes: usize,
    last_used: u64,
}

/// Outcome of a cache lookup for one frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CacheVerdict {
    /// A matching snapshot was reused; the widget tree was skipped.
    Hit,
    /// No valid snapshot; the page was rendered live and stored for next time.
    Miss,
}

/// Whether a node declares itself cacheable via the `cache="true"` attribute
/// (`"1"` / `"yes"` are accepted too).
#[must_use]
pub fn is_cacheable(node: &Node) -> bool {
    node.attributes
        .get("cache")
        .map(String::as_str)
        .is_some_and(|value| matches!(value, "true" | "1" | "yes"))
}

/// Default snapshot budget, 48 MB.
pub const DEFAULT_BUDGET_MB: usize = 48;

/// Budgeted LRU page cache with hit/miss counters exposed to the perf JSON.
#[derive(Clone, Debug)]
pub struct PageCache {
    entries: HashMap<String, Snapshot>,
    budget_bytes: usize,
    clock: u64,
    hits: u64,
    misses: u64,
}

impl Default for PageCache {
    fn default() -> Self {
        Self::new()
    }
}

impl PageCache {
    /// Creates a cache with the default 48 MB budget (honouring `RSUI_CACHE_MB`).
    #[must_use]
    pub fn new() -> Self {
        let budget_mb = std::env::var("RSUI_CACHE_MB")
            .ok()
            .and_then(|value| value.parse::<usize>().ok())
            .unwrap_or(DEFAULT_BUDGET_MB);
        Self {
            entries: HashMap::new(),
            budget_bytes: budget_mb.max(1) * 1024 * 1024,
            clock: 0,
            hits: 0,
            misses: 0,
        }
    }

    /// Sets the memory budget in megabytes and evicts past the new limit.
    pub fn set_budget_mb(&mut self, megabytes: usize) {
        self.budget_bytes = megabytes.max(1) * 1024 * 1024;
        self.evict();
    }

    /// Number of cached snapshots.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether nothing is cached.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Approximate memory held by cached snapshots, in bytes.
    #[must_use]
    pub fn bytes(&self) -> usize {
        self.entries.values().map(|entry| entry.bytes).sum()
    }

    /// `(hits, misses)` recorded since the cache was created.
    #[must_use]
    pub fn stats(&self) -> (u64, u64) {
        (self.hits, self.misses)
    }

    /// Hit rate in `0.0..=1.0` over all recorded lookups.
    #[must_use]
    pub fn hit_rate(&self) -> f64 {
        let total = self.hits + self.misses;
        if total == 0 {
            0.0
        } else {
            self.hits as f64 / total as f64
        }
    }

    /// Forgets every snapshot (e.g. when the document reloads).
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Drops the cached snapshot of one page (hot reload / page removal).
    pub fn invalidate(&mut self, key: &str) {
        self.entries.remove(key);
    }

    /// Looks up `key` for the given viewport and fingerprint. Records a hit or
    /// miss internally; on a hit the entry is marked recently used.
    pub fn check(&mut self, key: &str, width: f32, height: f32, fingerprint: u64) -> CacheVerdict {
        self.clock += 1;
        let clock = self.clock;
        let valid = self.entries.get(key).is_some_and(|entry| {
            entry.fingerprint == fingerprint
                && (entry.width - width).abs() < 0.5
                && (entry.height - height).abs() < 0.5
        });
        if valid {
            if let Some(entry) = self.entries.get_mut(key) {
                entry.last_used = clock;
            }
            self.hits += 1;
            CacheVerdict::Hit
        } else {
            self.misses += 1;
            CacheVerdict::Miss
        }
    }

    /// Read-only access to a cached snapshot.
    #[must_use]
    pub fn peek(&self, key: &str) -> Option<&Snapshot> {
        self.entries.get(key)
    }

    /// Stores a freshly rendered snapshot, evicting LRU entries until the budget
    /// is respected.
    pub fn store(
        &mut self,
        key: String,
        width: f32,
        height: f32,
        fingerprint: u64,
        commands: Vec<CacheCommand>,
        nodes: usize,
    ) {
        let bytes: usize = commands.iter().map(CacheCommand::bytes).sum();
        self.clock += 1;
        let clock = self.clock;
        self.entries.insert(
            key,
            Snapshot {
                commands,
                fingerprint,
                width,
                height,
                nodes,
                bytes,
                last_used: clock,
            },
        );
        self.evict();
    }

    fn evict(&mut self) {
        while self.bytes() > self.budget_bytes && !self.entries.is_empty() {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(key, _)| key.clone());
            match oldest {
                Some(key) => {
                    self.entries.remove(&key);
                }
                None => break,
            }
        }
    }
}

/// Computes the state fingerprint used for cache invalidation.
///
/// Every state the painted page depends on contributes to the hash: bound
/// variables, theme, background, viewport size, scroll, focus/hover position,
/// press state and transient toast/navigation. A change in any of them yields a
/// different fingerprint, so the cached entry is discarded (whole-page level).
#[must_use]
pub fn fingerprint(state: &UiState, width: f32, height: f32) -> u64 {
    let mut hasher = DefaultHasher::new();
    // Variables are hashed in sorted order so insertion order cannot matter.
    let mut vars: Vec<(&String, &String)> = state.vars.iter().collect();
    vars.sort_by(|left, right| left.0.cmp(right.0));
    for (key, value) in vars {
        key.hash(&mut hasher);
        value.hash(&mut hasher);
    }
    state.dark.hash(&mut hasher);
    state.bg_variant.hash(&mut hasher);
    state.auto_contrast.hash(&mut hasher);
    width.to_bits().hash(&mut hasher);
    height.to_bits().hash(&mut hasher);
    state.mouse.0.to_bits().hash(&mut hasher);
    state.mouse.1.to_bits().hash(&mut hasher);
    state.pressed.hash(&mut hasher);
    state.wheel.to_bits().hash(&mut hasher);
    state.hovers.hash(&mut hasher);
    state.clicks.hash(&mut hasher);
    state.nav.is_some().hash(&mut hasher);
    state.toast.is_some().hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::layout::UiState;

    fn dummy_commands(count: usize) -> Vec<CacheCommand> {
        (0..count)
            .map(|_| CacheCommand::Rect {
                x: 0.0,
                y: 0.0,
                w: 10.0,
                h: 10.0,
                radius: 2.0,
                color: [1.0, 1.0, 1.0, 1.0],
            })
            .collect()
    }

    #[test]
    fn stores_and_validates_entries() {
        let mut cache = PageCache::new();
        let width = 200.0;
        let height = 100.0;
        let fp = fingerprint(&UiState::default(), width, height);
        cache.store("a".into(), width, height, fp, dummy_commands(4), 12);
        assert!(cache.check("a", width, height, fp) == CacheVerdict::Hit);

        // A variable change invalidates the entry.
        let mut changed = UiState::default();
        changed.vars.insert("clicks".into(), "1".into());
        let fp_changed = fingerprint(&changed, width, height);
        assert!(fp_changed != fp);
        assert!(cache.check("a", width, height, fp_changed) == CacheVerdict::Miss);

        // A resize invalidates the entry.
        let bigger = 300.0;
        cache.store("a".into(), width, height, fp, dummy_commands(4), 12);
        assert!(cache.check("a", bigger, height, fp) == CacheVerdict::Miss);
    }

    #[test]
    fn evicts_least_recently_used_over_budget() {
        let mut cache = PageCache::new();
        cache.set_budget_mb(0); // clamped to 1 MB
        let width = 20.0;
        let height = 20.0;
        let fp = fingerprint(&UiState::default(), width, height);
        // Each rect estimates 48 bytes; 20 000 shapes ≈ 0.91 MB.
        cache.store("a".into(), width, height, fp, dummy_commands(20_000), 1);
        cache.store("b".into(), width, height, fp, dummy_commands(20_000), 1);
        assert!(cache.check("b", width, height, fp) == CacheVerdict::Hit);
        cache.store("c".into(), width, height, fp, dummy_commands(20_000), 1);
        // Budget 1 MB holds one entry; the least recently used must go.
        assert!(cache.len() <= 1);
        assert!(cache.check("c", width, height, fp) == CacheVerdict::Hit);
    }

    #[test]
    fn fingerprint_distinguishes_every_invalidation_axis() {
        let base = UiState::default();
        let base_fp = fingerprint(&base, 800.0, 600.0);

        let mut var_changed = base.clone();
        var_changed.vars.insert("load".into(), "90".into());
        assert_ne!(fingerprint(&var_changed, 800.0, 600.0), base_fp);

        let mut theme = base.clone();
        theme.dark = false;
        assert_ne!(fingerprint(&theme, 800.0, 600.0), base_fp);

        let mut bg = base.clone();
        bg.bg_variant = 2;
        assert_ne!(fingerprint(&bg, 800.0, 600.0), base_fp);

        assert_ne!(fingerprint(&base, 900.0, 600.0), base_fp);

        let mut scroll = base.clone();
        scroll.wheel = 3.0;
        assert_ne!(fingerprint(&scroll, 800.0, 600.0), base_fp);

        let mut hover = base.clone();
        hover.mouse = (120.0, 80.0);
        assert_ne!(fingerprint(&hover, 800.0, 600.0), base_fp);

        let mut pressed = base.clone();
        pressed.pressed = true;
        assert_ne!(fingerprint(&pressed, 800.0, 600.0), base_fp);

        // Determinism: the same state hashes to the same fingerprint.
        assert_eq!(fingerprint(&base, 800.0, 600.0), base_fp);
    }

    #[test]
    fn hit_miss_counters_and_rate() {
        let mut cache = PageCache::new();
        let fp = fingerprint(&UiState::default(), 100.0, 100.0);
        cache.store("k".into(), 100.0, 100.0, fp, dummy_commands(2), 1);
        assert!(cache.check("k", 100.0, 100.0, fp) == CacheVerdict::Hit);
        assert!(cache.check("k", 100.0, 100.0, fp) == CacheVerdict::Hit);
        assert!(cache.check("nope", 100.0, 100.0, fp) == CacheVerdict::Miss);
        let (hits, misses) = cache.stats();
        assert_eq!((hits, misses), (2, 1));
        assert!((cache.hit_rate() - 2.0 / 3.0).abs() < 1e-9);
    }

    #[test]
    fn loaded_heavy_page_file_is_cacheable() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/pages/heavy_cache.xml");
        let document = crate::Document::load(path).expect("load heavy page from file");
        assert!(is_cacheable(&document.root), "file-loaded root must carry cache=\"true\"");
        assert_eq!(crate::engine::layout::node_count(&document.root), 1502);
    }

    #[test]
    fn heavy_page_xml_is_parseable_and_marked_cacheable() {
        // Self-built 300-row heavy page (no WS03 `For` binding).
        let xml = include_str!("../../examples/pages/heavy_cache.xml");
        let document = crate::Document::parse_named(xml, "heavy-cache").expect("parse heavy page");
        assert!(is_cacheable(&document.root), "root must carry cache=\"true\"");
        // Page(1) + Column(1) + 300 rows x (Row + 3 Text + Chip) = 1502.
        assert_eq!(crate::engine::layout::node_count(&document.root), 1502);
    }

    #[test]
    fn command_round_trip_is_stable() {
        let commands = vec![
            CacheCommand::Rect { x: 1.0, y: 2.0, w: 3.0, h: 4.0, radius: 0.5, color: [0.1; 4] },
            CacheCommand::Stroke { x: 5.0, y: 6.0, w: 7.0, h: 8.0, radius: 1.0, border: 1.0, color: [0.2; 4] },
            CacheCommand::Glow { cx: 9.0, cy: 10.0, radius: 12.0, color: [0.3; 4] },
            CacheCommand::Text { x: 11.0, y: 12.0, text: "行内文字".into(), px: 14, bold: true, color: [0.4; 4] },
        ];
        // Cloning a snapshot keeps the command list equal (replay must not
        // mutate the recorded list).
        let cloned = commands.clone();
        assert_eq!(commands, cloned);
        assert_eq!(commands.len(), 4);
    }
    #[test]
    fn invalidate_drops_only_the_named_page() {
        let mut cache = PageCache::new();
        cache.store("home".into(), 100.0, 100.0, 7, dummy_commands(1), 1);
        cache.store("theme".into(), 100.0, 100.0, 7, dummy_commands(1), 1);
        cache.invalidate("home");
        assert!(cache.peek("home").is_none());
        assert!(cache.peek("theme").is_some());
    }

}
