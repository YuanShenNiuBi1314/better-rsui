# Architecture and roadmap

## Module boundaries

- `xml`: owned, validated UI tree; stylesheet compilation and flattening. No graphics dependency.
- `xaml`: XAML subset → native tree translation, with line-numbered warnings. No graphics dependency.
- `state`: typed values, interpolation, declarative actions and event payloads. No graphics dependency.
- `theme`: color and geometry tokens. No graphics dependency.
- `animation`: easing and frame-rate-independent spring math.
- `renderer`: native `egui` widget traversal, grid track resolution, texture cache; available with `native`.
- `runtime`: event dispatch, binding seeding, hot reload, diagnostics, native wgpu window.
- `main`: `demo`, `check`, `run`, `bundle` and `--version` commands.

The split is intentional: validation and tooling do not need a GPU or display server, while the renderer can be embedded in an existing eframe application.

## Loading pipeline

```text
file (.xml/.xaml) or inline string
        │
        ├─ .xaml → xaml::translate ─┐
        └─ .xml  → roxmltree ───────┤
                                    ▼
                          owned Node tree
                                    │
                 <Styles> extracted and compiled
                                    │
                 rule attributes merged (node attrs win)
                                    │
                 semantic validation (bind, ids, numbers, tracks)
                                    ▼
                              Document
```

Styles are compiled once at load time, so rendering performs no selector matching. This is the deliberate trade-off against a runtime cascade: predictable cost per frame, and the whole sheet re-applies correctly on hot reload.

## Rendering strategy

The backend deliberately reuses egui's mature input, text shaping, tessellation and platform integrations. bettterrsui owns the document model, binding semantics, visual tokens and runtime. `AppBuilder` forces eframe's `Renderer::Wgpu` rather than its separate Glow renderer. The wgpu backend itself is selected by the platform and may be Vulkan, Metal, DX12 or GL.

### Grid layout

Tracks are resolved before any child renders:

1. fixed tracks take their pixels;
2. `auto` tracks take the widest declared child, minimum 140 px;
3. star tracks split the remainder by weight, but never below their minimum content width;
4. if the sum still exceeds the available width, every track shrinks proportionally.

Each cell then renders inside `Ui::scope_builder` with `set_clip_rect(cell)`. Clipping is the structural guarantee behind "no mutual occlusion": an oversized child is cut at the cell boundary instead of painting over its neighbour. Rows without an explicit `rows` spec are content-sized by measuring each cell's used rect and advancing by the tallest.

Repaints are event-driven in normal use. Hover animations request only the frames they need. The optional debug HUD requests continuous frames. Hot reload wakes the UI every 250 ms only for file-backed applications with the feature enabled.

## Failure model

- Initial invalid XML/XAML prevents launch and includes a source location.
- Unknown XAML attributes do not fail the load; they become warnings printed by `check` and `launch`.
- Unknown XAML elements and foreign namespaces fail the load instead of degrading silently.
- Invalid hot-reload content is reported in an overlay while the last valid tree remains visible.
- State and the Rust event callback survive reload.
- Scripts and external entities are not executed.

## Next milestones

1. Layout: `Dock` panels, `*` rows tied to container height, span cells, and CSS-like `min-content`/`max-content` beyond the current heuristic.
2. Components: menu bar, dialog/modal, toast, virtualized list, table, tree.
3. Templates: `<For each="items">` with path lookup, `<DataTemplate>`, and component includes.
4. Styles: inheritance for text tokens, pseudo-classes (`:hover`, `:disabled`) and a `Style` block that can be overridden per node.
5. XAML: `ControlTemplate` subset, `Style`/`Setter`/`BasedOn`, resource dictionaries, and a widget registry for `clr-namespace:` controls.
6. Text: font declarations, CJK fallback chain, IME and accessibility regression tests, screenshot tests.
7. Performance: borrowed/arena parse tree, parse cache, full-frame benchmarks on real GPUs.
