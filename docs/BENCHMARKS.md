# Benchmarks

Measured on the development cloud host on 2026-12-10. These are repeatable engineering measurements, not cross-hardware performance claims.

## XML parse microbenchmark

Input: 500 cards, each containing text and a button; 1,502 total XML nodes including the root and containers. 200 parse iterations.

Command:

```bash
cargo run --release --no-default-features --example benchmark
```

Current result on this host, including syntax parsing, owned-node construction, stylesheet flattening and semantic validation:

- Optimized core-only build: **34.75 ms/document average** (6.95 s for 200 documents).
- Previous run before the stylesheet pass: 36.08 ms/document.
- Initial optimized result before semantic validation was expanded: 24.14 ms/document.
- Earlier unoptimized debug result: 692.63 ms/document average; use release mode for meaningful numbers.

The benchmark covers document parsing only. It does not measure shaping, tessellation, GPU submission or presentation.

## Binary size

`--release` profile with `lto = "thin"`, `codegen-units = 1`, `strip = "symbols"`:

| Build | Size |
| --- | --- |
| Linux x86_64, `bettterrsui` CLI + runtime + wgpu + image decoder | 15.0 MB |
| After `strip` (already stripped by the profile) | 15.0 MB |

The bulk is `wgpu` + `naga` (runtime WGSL translation) and the default font set. A WPF self-contained deployment of a comparable app is typically 80–150 MB plus the .NET runtime, so the single-file property is a real advantage rather than a slogan. Disabling `default_fonts` or shipping fewer backends lowers this further.

## Native smoke test

The showcase, clickable and XAML examples were launched under the cloud host's virtual display, driven with real mouse events through `xdotool`, and captured. Verified behaviours:

- clicking `Refresh` incremented `clicks` in state (`Clicks: 2` after two clicks);
- clicking a tab switched the visible page without relayout jumps;
- the three-track grid stayed aligned at 1320 px and clipped instead of overlapping when a cell was too narrow.

Cloud adapter: Mesa llvmpipe, CPU device, wgpu GL backend. This verifies compatibility and execution, not hardware-GPU frame rate. Run the examples locally to evaluate actual GPU presentation performance.

## Test suite

```bash
cargo test --all-features
cargo clippy --all-targets --all-features -- -D warnings
```

41 tests: 29 unit tests (parser, stylesheet compilation, grid track resolution, state actions, theme colors, animations), 8 headless integration tests (rendering without a window, wrapping, grid clipping, stylesheet merge, XAML loading, hot reload) and 4 documentation tests. Clippy runs clean with `-D warnings`.
