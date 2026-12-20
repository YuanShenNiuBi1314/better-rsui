# Changelog

## 0.2.0-nt

### Added

- **Own XML parser** `src/xmlp.rs` (zero dependencies, single pass, flat storage,
  namespaces, 1-based line/column errors). `roxmltree` removed from `[dependencies]`
  and kept only as a benchmark dev-dependency (~2.2x slower in release).
- **AOT compiler** `better_rsui::codegen`: `compile_to_rust`, `compile_file`,
  `emit_document`; CLI `better-rsui compile <file> [-o out.rs]`; `bundle` now
  emits `src/ui_data.rs` and boots with `AppBuilder::from_document`.
- **Reusable stylesheets**: `<Styles src="theme.xml" />` resolved relative to
  the document directory (nested `src` rejected).
- **Dynamic pages** `better_rsui::dynamic`: snapshot `encode`/`decode`,
  `cdylib_source`, `compile_to_library` (drives `rustc --crate-type=cdylib`),
  `load_library` (Win32 `LoadLibraryW` + `GetProcAddress`).
- **Drag-and-drop XML editor**: `tools/xml-editor/index.html` (single file) and
  `tools/xml-editor/export_demo.js` (exports its model to XML in Node).
- New showcase page `studio` (`showcase/pages/studio.xml`, 54 nodes) exported
  from the editor model.
- **Self-written native core (v0)** under `src/engine/` behind the new `engine`
  feature: `window.rs` (raw Win32 window + message pump, DPI-aware, capture only
  on physical button press), `gpu.rs` (wgpu 30 surface from raw HWND, tiny
  `block_on` executor), `text.rs` (GDI glyph atlas, 1024² R8Unorm), `painter.rs`
  (instanced SDF rounded rects / strokes + textured text, wgpu 30 API),
  `layout.rs` (declarative layout and `{{var}}` / `on_click` actions).
  Example binary `rsui-core` (`examples/core_demo.rs`) renders `studio.xml`
  without egui/eframe/winit: ~1.1 ms CPU per frame at 1180×780, ~670 fps
  without vsync; synthetic clicks verified (`hovers`, `clicks`, toast).
  Screenshot: `docs/engine-v0.png`.
- **Engine runtime v0.2 (migration layer 1)**: `engine::app::EngineApp` host
  (page registry, nav transitions, event loop, frame stats, overlay hook);
  `engine::bg` with three procedural animated backgrounds (soft radial glows:
  aurora / plain / dusk); layout palette with built-in dark/light theme,
  `theme:toggle|light|dark`, `bg:next`, `nav:<page>`, fading toast; painter
  soft-glow shader path, global alpha, auto inverse-lightness text outline;
  `showcase/pages/engine_lab.xml`; six showcase pages embedded in `rsui-core`;
  screenshots `docs/engine-v0.2-*.png`. Verified: 9 synthetic clicks,
  1 navigation, light/dark switch, 3 backgrounds, ~1.0–1.2 ms CPU/frame.
- **Engine runtime v0.2 performance pass**:
  - auto high-contrast text outline moved into the text fragment shader
    (8 neighbour atlas taps, one quad per glyph instead of 9 CPU copies);
  - persistent vertex buffers grown on demand (no per-frame `create_buffer`);
    glyph atlas uses a packed integer key + fast integer hasher;
  - numeric attributes read through the per-node `OnceLock` cache; `resolve`,
    row layout and grid tracks no longer allocate per frame; transition
    snapshots the outgoing state once instead of cloning every frame;
  - DX12 is now tried before Vulkan on Windows (Vulkan fallback kept;
    `RSUI_ENGINE_BACKEND=dx12|vulkan|gl` pins a backend);
  - perf harness: `RSUI_CORE_PERF=<frames>` writes `rsui-engine-perf.json`
    (ui/cpu/gpu p50/p95/max, finish phase breakdown, rect/text counts),
    `RSUI_CORE_SIZE=<w>x<h>`; measured on the six showcase pages at 1700×900
    vs the 0.1.0 showcase app: UI-phase 0.14–0.26 ms vs 0.35–0.80 ms,
    whole-process CPU/frame 3.5–4.5 ms vs 8.5–9.4 ms (DX12).

### Changed

- `#![forbid(unsafe_code)]` relaxed to `#![deny(unsafe_code)]`; the only
  `unsafe` code is the `dynamic::load_library` DLL entry point.
- `Node::compiled(...)` public constructor; `NodeKind::parse` public;
  `PseudoState` re-exported.

### Fixed

- **Quadratic line lookup removed**: `text_pos_at` scanned from byte 0 on every call and`n  `convert_node` called it once per node -> O(n²). Now the parser records each node's`n  line in one linear pass (O(1) `Node::line()`) and keeps a line-start offset table`n  so `text_pos_at` is O(log lines). 8 000 rows / 630 KB: 10.6 s -> 7.7 ms (~1370x);`n  scaling 16x input now ~19x time instead of ~256x. Guarded by `parse_scales_linearly`.

### Not in this release

- Replacing `eframe/egui` with a self-written renderer core (still pending).
