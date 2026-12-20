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

### Engine parity — 16 workstreams merged

- **WS01 scrolling/clipping**, **WS02 text input/IME**, **WS03 controls**
  (Tabs, ComboBox, Radio, Switch, Segmented, DragValue, Menu, Tooltip, Modal,
  Table, Image), **WS04 page cache**, **WS05 image/GIF/SVG backgrounds**,
  **WS06 desktop blur (Acrylic/Mica/Tabbed/Blur)**, **WS07 five floating plugin
  seats**, **WS08 animation/transitions**, **WS09 system-event mirroring**,
  **WS10 dynamic pages**, **WS11 AOT compile**, **WS12 XAML/tokens**,
  **WS13 showcase/engine examples**, **WS14 perf harness**, **WS15 QA session +
  snapshot baselines + CI/perf scripts**, **WS16 docs/benchmarks**.
- Integration fixes found during end-to-end acceptance: `layout::overlay`
  always paints deferred controls (was skipped without an active toast);
  `toggle:` action implemented; TextInput commits on key/char; `Painter`
  draws image backgrounds before the UI rect/text passes; glass FFI uses
  `GetModuleHandleA`/`GetProcAddress` (no static link to
  `SetWindowCompositionAttribute`).
- Verification: engine-only lib **204 tests passed** (41 baseline + 163 added
  across workstreams + 1 overlay regression); `engine_qa` integration
  **2 passed**; default features (`cargo check --release --lib`) and
  `showcase-engine` example build clean. E2E screenshots under `docs/e2e/`
  cover scroll, input, controls, menus, modal, plugins, theme, image/GIF
  backgrounds, transitions, glass page and 300-row heavy page.
- Measured performance (from workstream reports): WS04 page cache A/B ui_ms
  mean 9.6492 -> 2.4335 ms (-74.8%), p50 2.7465 -> 0.6946 ms (-74.7%), p95
  24.78 -> 2.84 ms (-88.5%, hit rate 0.9833); WS14 DX12 steady-state CPU
  home 3.068 -> 2.261 ms (-26%), theme 3.411 -> 1.539 ms (-55%), heavy
  3.720 -> 2.345 ms (-37%); WS12 parsing 8000 rows 16.6 ms, full pipeline
  98-207 ms; WS13 6-page showcase ui mean 0.177-2.995 ms. WS15 baseline
  snapshots use RGBA `.rsui-snap` with channel tolerance 4 / diff ratio 2% /
  max channel diff 64. Engine-only E2E on a DWM-occluded window reports ~4 FPS
  and inflated mean `ui_ms` (one-time UI work amortized over ~40 frames); on
  a normal foreground run the same pages are ~0.10-0.20 ms UI/frame.

### Docs & release preparation

- **`docs/ENGINE_API.md`** — full public API reference for the self-written
  engine (`EngineApp` / `UiState` / layout / `bg` / `gpu` / `window` /
  `painter` / `text`), action verbs, environment variables, measured numbers
  and known limits.
- **`docs/competitive.md`** — competitive comparison against egui, Slint, iced,
  Druid/Xilem, WPF/WinUI, Qt Widgets/QML, Dear ImGui, Flutter Desktop and
  Avalonia across license, architecture, performance posture, declarative
  authoring, layout, accessibility, binary size and ecosystem, with the stated
  non-copy boundaries.
- **`README.md`** — bilingual (中文 / English) engine API overview linked from
  the navigation and documentation lists.
- **`scripts/release.ps1`** — release packaging helper: builds the showcase
  release binary and produces a showcase zip plus a source zip under `release/`.
- **`scripts/RELEASE_CHECKLIST.md`** — `v0.2.0-nt` tag re-tag checklist:
  pre-release gates, artifact build, local tag steps (push deferred), and the
  maintainer-only crates.io dry-run/publish steps.

> **Release status for this workstream:** no `cargo publish`, no git tag push
> and no crates.io upload were executed here. Publishing is a maintainer step
> performed after the gates in `scripts/RELEASE_CHECKLIST.md` pass.

### Changed

- `#![forbid(unsafe_code)]` relaxed to `#![deny(unsafe_code)]`; the only
  `unsafe` code is the `dynamic::load_library` DLL entry point.
- `Node::compiled(...)` public constructor; `NodeKind::parse` public;
  `PseudoState` re-exported.

### Fixed

- **Quadratic line lookup removed**: `text_pos_at` scanned from byte 0 on every
  call and `convert_node` called it once per node, giving O(n²). Now the parser
  records each node's line in one linear pass (O(1) `Node::line()`) and keeps a
  line-start offset table so `text_pos_at` is O(log lines). 8 000 rows / 630 KB:
  10.6 s -> 7.7 ms (~1370x); scaling 16x input now ~19x time instead of ~256x.
  Guarded by `parse_scales_linearly`.

### Not in this release / known limits

- **Built-in heavy page "生成 300 行"** (`heavy:load`) still has no `fire()`
  branch and WS03 `for_items` does not expand record fields
  (`{{item.id}}/{{item.title}}/{{item.state}}/{{item.tone}}`); 300 rows was
  verified with the static `heavy_cache.xml` page and `showcase-engine` heavy
  page instead.
- **MP4 video background** is not wired yet (GIF loop works).
- **WS08 rotation/skew/scale** descriptors are emitted but not applied to the
  grid/deformed path.
- **DWM desktop blur** cannot be visually captured through `PrintWindow`;
  E2E verified action dispatch (toasts), page rendering and glass panel
  opacity, not the compositor blur itself.
- **Default (egui) renderer** only has fallback arms for the new WS03 control
  kinds, not full egui rendering.
- **`images`/`svg` cargo features** must be enabled explicitly for bitmap/SVG
  background decoding; engine-only builds show an explanatory toast.
- **Empty notification plugin seat** (300×170 top-centre) keeps click priority
  as designed by WS07, so page controls under that invisible seat do not
  receive clicks while no toast is shown.
- AccessKit accessibility semantics and Tab-order mapping are not yet wired up.
