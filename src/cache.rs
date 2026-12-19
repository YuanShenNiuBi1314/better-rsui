//! In-memory page cache.
//!
//! A complex page is hundreds or thousands of nodes; drawing it costs real
//! frames every time. The cache keeps the *painted result* of a page — the
//! tessellation-ready shapes egui would emit — in memory (tens of megabytes
//! for a very heavy dashboard), keyed by page, viewport rectangle and state
//! version. Switching back to a cached page replays those shapes in one pass
//! instead of walking the widget tree.
//!
//! Correctness rules:
//! * any state change bumps the state version and invalidates the entry;
//! * a resize changes the rectangle and invalidates the entry;
//! * while the pointer is inside the page area the page is always rendered
//!   live, because hover and click feedback need real widgets.
//!
//! So the cache is invisible to interaction and simply removes the "complex
//! page is slow every time I switch to it" cost.

use eframe::egui::{self, LayerId, Rect};
use std::collections::HashMap;

/// One cached page snapshot.
#[derive(Clone)]
pub struct CachedPage {
    shapes: Vec<egui::epaint::ClippedShape>,
    rect: Rect,
    state_version: u64,
    bytes: usize,
    last_used: u64,
    /// Number of XML nodes the snapshot was produced from.
    pub nodes: usize,
}

/// Budgeted LRU cache of rendered pages.
#[derive(Clone, Default)]
pub struct ShapeCache {
    entries: HashMap<String, CachedPage>,
    budget_bytes: usize,
    clock: u64,
    hits: u64,
    misses: u64,
}

impl ShapeCache {
    /// Creates a cache with a 48 MB default budget.
    #[must_use]
    pub fn new() -> Self {
        Self {
            entries: HashMap::new(),
            budget_bytes: 48 * 1024 * 1024,
            clock: 0,
            hits: 0,
            misses: 0,
        }
    }

    /// Sets the memory budget in megabytes.
    pub fn set_budget_mb(&mut self, megabytes: usize) {
        self.budget_bytes = megabytes.max(1) * 1024 * 1024;
        self.evict();
    }

    /// Number of cached pages.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether nothing is cached.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Approximate memory held by cached snapshots.
    #[must_use]
    pub fn bytes(&self) -> usize {
        self.entries.values().map(|entry| entry.bytes).sum()
    }

    /// Cache hits and misses since start.
    #[must_use]
    pub fn stats(&self) -> (u64, u64) {
        (self.hits, self.misses)
    }

    /// Forgets every snapshot (called when the document reloads).
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Marks the entry for `key` as used and reports whether it is still valid
    /// for `rect` and `state_version`.
    pub fn get(&mut self, key: &str, rect: Rect, state_version: u64) -> bool {
        self.clock += 1;
        let clock = self.clock;
        let valid = self.entries.get(key).is_some_and(|entry| {
            entry.state_version == state_version
                && (entry.rect.width() - rect.width()).abs() < 0.5
                && (entry.rect.height() - rect.height()).abs() < 0.5
                && (entry.rect.min.x - rect.min.x).abs() < 0.5
                && (entry.rect.min.y - rect.min.y).abs() < 0.5
        });
        if valid {
            if let Some(entry) = self.entries.get_mut(key) {
                entry.last_used = clock;
            }
            self.hits += 1;
            return true;
        }
        self.misses += 1;
        false
    }

    /// Read-only access to a cached snapshot.
    #[must_use]
    pub fn peek(&self, key: &str) -> Option<&CachedPage> {
        self.entries.get(key)
    }

    /// Stores a freshly rendered snapshot, evicting least-recently-used pages
    /// until the budget is respected.
    pub fn store(
        &mut self,
        key: String,
        rect: Rect,
        state_version: u64,
        shapes: Vec<egui::epaint::ClippedShape>,
        nodes: usize,
    ) {
        let bytes: usize = shapes.iter().map(|shape| shape_bytes(&shape.shape)).sum();
        self.clock += 1;
        let clock = self.clock;
        self.entries.insert(
            key,
            CachedPage {
                shapes,
                rect,
                state_version,
                bytes,
                last_used: clock,
                nodes,
            },
        );
        self.evict();
    }

    fn evict(&mut self) {
        while self.bytes() > self.budget_bytes && !self.entries.is_empty() {
            if let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(key, _)| key.clone())
            {
                self.entries.remove(&oldest);
            } else {
                break;
            }
        }
    }

    /// Appends a snapshot's shapes to a layer, in paint order.
    pub fn replay(ctx: &egui::Context, layer: LayerId, cached: &CachedPage) {
        ctx.graphics_mut(|graphics| {
            let list = graphics.entry(layer);
            for shape in &cached.shapes {
                list.add(shape.clip_rect, shape.shape.clone());
            }
        });
    }
}

/// Rough memory estimate for one shape, in bytes.
fn shape_bytes(shape: &egui::Shape) -> usize {
    match shape {
        egui::Shape::Vec(items) => 24 + items.iter().map(shape_bytes).sum::<usize>(),
        egui::Shape::Text(text) => {
            let glyphs: usize = text.galley.rows.iter().map(|row| row.glyphs.len()).sum();
            96 + glyphs * 16 + text.galley.job.text.len()
        }
        egui::Shape::Mesh(mesh) => 48 + mesh.vertices.len() * 20 + mesh.indices.len() * 4,
        egui::Shape::Path(path) => 48 + path.points.len() * 8,
        egui::Shape::Circle(_) | egui::Shape::Ellipse(_) | egui::Shape::Rect(_) => 64,
        egui::Shape::LineSegment { .. } => 32,
        _ => 64,
    }
}

/// Captures the shapes a layer gained since `start` was recorded.
#[must_use]
pub fn capture_since(
    ctx: &egui::Context,
    layer: LayerId,
    start: egui::layers::ShapeIdx,
) -> Vec<egui::epaint::ClippedShape> {
    ctx.graphics(|graphics| {
        graphics.get(layer).map_or_else(Vec::new, |list| {
            list.all_entries()
                .skip(start.0)
                .filter(|entry| !matches!(entry.shape, egui::Shape::Noop))
                .cloned()
                .collect()
        })
    })
}

/// Index of the next shape that will be added to a layer.
#[must_use]
pub fn cursor(ctx: &egui::Context, layer: LayerId) -> egui::layers::ShapeIdx {
    ctx.graphics(|graphics| {
        graphics
            .get(layer)
            .map_or(egui::layers::ShapeIdx(0), |list| list.next_idx())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Pos2, Shape, Vec2};

    fn dummy_shapes(count: usize) -> Vec<egui::epaint::ClippedShape> {
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(10.0, 10.0));
        (0..count)
            .map(|_| egui::epaint::ClippedShape::new(rect, Shape::Circle(egui::epaint::CircleShape::filled(Pos2::ZERO, 2.0, egui::Color32::WHITE))))
            .collect()
    }

    #[test]
    fn stores_and_validates_entries() {
        let mut cache = ShapeCache::new();
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(200.0, 100.0));
        cache.store("a".into(), rect, 1, dummy_shapes(4), 12);
        assert!(cache.get("a", rect, 1));
        // State change invalidates.
        assert!(!cache.get("a", rect, 2));
        // Resize invalidates.
        let bigger = Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 100.0));
        cache.store("a".into(), rect, 1, dummy_shapes(4), 12);
        assert!(!cache.get("a", bigger, 1));
    }

    #[test]
    fn evicts_least_recently_used_over_budget() {
        let mut cache = ShapeCache::new();
        cache.set_budget_mb(0); // 1 MB
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(20.0, 20.0));
        // Each shape estimates to 64 bytes, so 9000 shapes ≈ 0.58 MB.
        cache.store("a".into(), rect, 1, dummy_shapes(9000), 1);
        cache.store("b".into(), rect, 1, dummy_shapes(9000), 1);
        assert!(cache.get("b", rect, 1));
        cache.store("c".into(), rect, 1, dummy_shapes(9000), 1);
        // Budget 1 MB holds one entry; the least recently used must go.
        assert!(cache.len() <= 1);
        assert!(cache.get("c", rect, 1));
    }
}