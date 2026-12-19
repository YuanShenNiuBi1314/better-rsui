# egui vs better-rsui: the same screen twice

The demo answers one question: what does the declarative layer actually remove?

- `examples/compare_egui.rs` — the screen hand-written with plain `egui` / `eframe`.
- `examples/flow.xml` — the same screen as XML, rendered by `better-rsui`.

Run both, then resize the window.

```bash
# declarative: one attribute drives reflow
cargo run -- run examples/flow.xml --size 1180x760
cargo run -- run examples/flow.xml --size 700x760

# plain egui, competent version: chunking written by hand
cargo run --example compare_egui -- 1180x760

# plain egui, first attempt: a single horizontal row
cargo run --example compare_egui -- 700x760 --naive
```

## What differs, concretely

| | plain egui | better-rsui |
| --- | --- | --- |
| Reflow on resize | `horizontal` never wraps; fitting cards into lines is a manual `chunks(per_row)` loop recomputed every frame | `wrap="true"` on the row |
| Card layout | the card body inherits the row's horizontal layout, so it must open `ui.vertical` and re-apply its own spacing | `<Card>` always stacks its children vertically |
| Card width | `set_min_width` **and** `set_max_width` by hand, otherwise labels wrap to the row's full width | `width="258"` means the outer width, padding included |
| Styling | fill, radius, margin, shadow and text colors repeated per widget | theme tokens, overridable per node (`rounding`, `padding`, `background`) |
| Binding | read the value, render it, then mutate and re-render | `{{ key }}` interpolation and `bind` on inputs |
| Reload | rebuild and restart the process | file watch keeps the last valid tree and the current state |

## The failure the demo reproduces

`--naive` renders all six cards in one `ui.horizontal`. At 700 px the fifth card is clipped at the panel edge and the sixth is not drawn at all: immediate-mode layout has already committed the cursor, so there is nothing to push down.

The same window with `flow.xml` produces two cards per line, three lines, all inside the window. `tests/native.rs::wrapped_rows_reflow_without_overflow` locks that behaviour down: at 1260 px the row is one line, at 640 px it grows taller, and the used width never exceeds the window.

## What stays true

- Both versions use the same egui tessellation and the same `wgpu` swapchain. better-rsui does not replace the rendering stack.
- Flow layout comes from the renderer, not from a browser engine: there is no CSS cascade, no float, no absolute positioning, no `z-index` layering.
- Wrapping is decided from each child's declared width. Children without `width` or `min_width` keep the remaining space instead of asking for a new line.
- This is a `0.1.0-nt` preview. `docs/XML.md` is the authoritative list of attributes.
