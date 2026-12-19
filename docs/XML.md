# XML component reference

All documents have one `<Ui>` or `<Window>` root. Tags are ASCII case-insensitive. Unknown tags are validation errors.

Every `<Style>` inside `<Styles>` is compiled into the tree at load time and then removed, so it never reaches the renderer.

## Shared attributes

- `id`: stable application identifier; buttons also use it as a fallback action.
- `class`: one or more space-separated style classes; matched by `<Style selector="Button.primary">`.
- `width`, `height`: logical pixels. Card width includes padding and border; rows default to a 40 px initial content height and grow for taller children.
- `min_width`, `max_width`: used when `width` is absent, so a child can stay flexible inside a row.
- `fill="true"`: block-level behaviour — take the available width instead of hugging content (ignored when `width` is set).
- `spacing`: child gap for containers.
- `disabled`: `true/false`, `yes/no`, `on/off`, `1/0` where applicable.
- `enabled`: literal or `{{ key }}` binding; resolves to `false` to grey out a widget.
- `text`: widget text; `<Text>content</Text>` is equivalent for text widgets.
- `font_size`, `color`: text appearance. Color roles: `text`, `muted`, `accent`, `success`, `warning`, `danger`, `surface`, `elevated`, `on_accent`; hex colors are also accepted.
- `rounding`, `padding`, `background`: surface appearance where applicable.

## Containers

- `<Row>` / `<HStack>`: horizontal children; `align="top|center|bottom"`. Add `wrap="true"` to pack children into new lines when their declared widths exceed the available width, instead of overflowing.
- `<Column>` / `<VStack>`: vertical children.
- `<Card>` / `<Panel>` / `<Border>`: rounded raised surface; `border="false"` removes the outline, `border_color` overrides it.
- `<Grid>`: two-dimensional tracks (see below).
- `<Scroll height="320" id="unique">`: vertical scrolling children.
- `<If when="enabled">` or `<If when="{{enabled}}">`: renders children only when the condition resolves to true.
- `<Dock>` / `<Split>`: five-region shell (see below).
- `<For>` / `<Each>` / `<Repeat>`: data template (see below).
- `<Spacer width="0" height="12" />`: fixed blank space.
- `<Separator />` / `<Divider />`: separator line.

## Grid

```xml
<Grid columns="250,*,300" gap="16" rows="auto">
  <Card /><Card /><Card />
</Grid>
```

- `columns`: comma-separated tracks. `240` is fixed pixels, `*` and `2*` share the remaining width by weight, `auto` takes the widest declared child width (minimum 140 px).
- `rows`: optional. Without it every row is content-sized. With it, fixed rows take their pixels and `*` rows split the declared `height`.
- `gap`: both-axis gap; `spacing` is the fallback.
- Child placement: `row` / `col` are zero-based. When omitted, children flow left-to-right and wrap to the next row.
- Spanning: `colspan="2"` merges columns, `rowspan="2"` merges rows (an explicit `rows="..."` track list is required; without it the span degrades to 1). Occupied cells are tracked in a set, so nothing ever lands on top of a spanning cell.
- A star column never becomes narrower than its children's minimum content width. If the tracks still do not fit, all tracks shrink proportionally and each cell clips its content, so a cell can never paint over its neighbour.

```xml
<Grid columns="*,*,*" rows="auto,auto,auto" gap="14">
  <Card colspan="2">wide</Card>
  <Card rowspan="2">tall</Card>
  <Card>row 1 col 2</Card>
</Grid>
```

## Dock

`<Dock>` splits the window into up to five non-overlapping regions — the WPF `DockPanel` + `GridSplitter` idea, expressed as attributes:

```xml
<Dock>
  <SideBar dock="left" size="220" resizable="true">…</SideBar>
  <TopBar  dock="top"  size="64">…</TopBar>
  <Panel   dock="right" size="260" resizable="true">…</Panel>
  <StatusBar dock="bottom" size="48">…</StatusBar>
  <Card>centre eats the rest</Card>
</Dock>
```

- `dock="left|right|top|bottom"`; children without `dock` go into the centre region.
- `size` is the panel's extent (points). Strips are carved from the parent rectangle in document order, and every strip clips its children, so two regions can never paint over each other.
- The centre takes exactly what the edges left behind; it never reclaims the strips.
- A `<Dialog>` child of a `<Dock>` is a floating layer: it takes no dock space and is drawn last.

## Dialogs, tray and close behaviour

```xml
<Ui tray="true" tray_tooltip="Ops Console" close_guard="dirty" on_close="ask_save">

  <Dialog bind="confirm_open" title="删除工单" width="360" modal="true">
    <Text>删除后不可恢复，确认删除？</Text>
    <Row><Spacer /><Button on_click="set:confirm_open=false">取消</Button>
         <Button on_click="confirm_delete">确认删除</Button></Row>
  </Dialog>
```

- `modal="true"` (the default) blocks the window behind it: the backdrop eats pointer input and `Esc` / a click outside closes it. `modal="false"` falls back to a free-floating window.
- `bind` names the boolean that owns the dialog; closing writes `false` back and emits a `close` event.
- `tray="true"` (feature `tray`) installs a system tray icon with a “显示/隐藏窗口” and “退出” menu; clicking the icon toggles the window.
- `prevent_close="true"` ignores window close requests — pair it with the tray so the app keeps running hidden.
- `close_guard="dirty"` vetoes the close only while that flag is true, so `on_close` can raise a confirmation modal.

## Extra windows

```xml
<Viewport id="log" open="show_log" title="活动日志" width="520" height="360"
          resizable="true" padding="12">
  <Text>This is a real second OS window, not an overlay.</Text>
</Viewport>
```

- Opens an immediate child window through `ctx.show_viewport_immediate`. It shares the same state, styles and action dispatch, so a `<Button on_click="…">` inside it behaves exactly like one in the main window.
- `open` binds a boolean (or an expression); closing the window writes `false` back.
- `title`, `width`, `height`, `resizable`, `borderless` and `padding` are optional; `borderless="true"` also drops the decorations for splash-screen style windows.
- Inside a `<Dock>` a `<Viewport>` is a floater: it takes no grid space.

## Clickable rows

`<Row>` owns its rectangle, so list rows are real hit targets:

```xml
<For bind="rows">
  <Row height="38" on_click="select:{{item.id}}"
       context="open:{{item.id}};done:{{item.id}}"
       context_label="Open;Mark done">
    <Text width="60">{{item.id}}</Text>
    <Text>{{item.title}}</Text>
  </Row>
</For>
```

- The row registers its hit area **before** its children, so a button inside a row still wins the click; the row only receives clicks on its own padding.
- `on_click` emits one action per click; `context` opens the right-click menu at the pointer.
- Container hit areas (cards, rows) never cover their children: egui resolves the pointer against the last registered widget, and containers register first.

## Data templates

`<For>` repeats its children once per item and rebinds the row on every iteration.

```xml
<For bind="tickets" empty="No tickets">
  <Row gap="12">
    <Text width="220">{{item.title}}</Text>
    <Chip>{{item.state}}</Chip>
    <Button on_click="set:picked={{item.id}}">open</Button>
  </Row>
</For>
```

- `bind` reads a `List` from state; `items="a,b,c"` works for a literal list.
- Inside the row: `{{item}}` (scalar or rendered text), `{{item.value}}`, `{{item.index}}`, and `{{item.<field>}}` for `Map` items.
- Actions inside the row can interpolate too — `set:picked={{item.id}}` writes the row's own value.
- `empty` is the fallback text when the list is empty.
- `virtualized="true" row_height="34" height="520"` renders only the visible slice of a long list (tested with 1 000 rows, 34 px each, inside a fixed-height scroll area).

## Content and input

- `<Text>` / `<Label>`: `strong`, `wrap`, `font_size`, `color`.
- `<Button>`: `on_click`, `variant="primary|secondary|ghost|danger"`, `align="left"`, `tooltip`.
- `<TextInput>` / `<Input>`: required `bind`; optional `placeholder`, `password`, `on_change`.
- `<TextArea>` / `<Multiline>`: required `bind`; `rows`, `width`, `on_change`.
- `<Slider>`: required `bind`; `min`, `max`, `decimals`, `text`, `on_change`.
- `<Checkbox>`: required `bind`; `text`, `checked`, `on_change`.
- `<ComboBox>` / `<Select>`: required `bind`; either `options="a,b,c"` or `<Option value="a">Label</Option>` children; `width`.
- `<Tabs>`: required `bind` storing the active index; `<Tab title="...">` children.
- `<Progress>` / `<ProgressBar>`: `value`, `max`, `text`, `show_percentage`.
- `<Image>`: required `src`; `width`, `height`, `fit="contain|cover"`, `rounding`. Relative paths resolve against the document directory, then the executable directory.
- `<Chip>` / `<Badge>` / `<Tag>`: pill label with `background`, `color`, `font_size`.

## State expressions

Text and progress values accept `{{ key }}` interpolation:

```xml
<Text>Count: {{count}}</Text>
<Progress value="{{completed}}" max="{{total}}" />
```

Input widgets use direct binding instead:

```xml
<TextInput bind="name" />
<Slider bind="volume" min="0" max="100" />
<Checkbox bind="enabled" />
```

`initial="clicks=0,enabled=false,note=hello"` on the root seeds state before the first frame. Bindings that still have no value are seeded by widget kind (slider → `min`, checkbox → `false`, combo → first option, text → empty string), so `{{ key }}` never renders a raw placeholder.

## Declarative actions

`on_click` and `on_change` accept either a bare action name (handled in Rust) or one of these built-ins:

| Action | Effect |
| --- | --- |
| `increment:key` / `increment:key=2` | add 1 or 2 |
| `decrement:key` / `decrement:key=0.5` | subtract |
| `toggle:key` | flip a boolean |
| `set:key=value` | replace a value |
| `reset:key=value` | alias of `set` |

Anything else is delivered to `AppBuilder::on_event` / `XmlRuntime::on_event`.

## Stylesheets

```xml
<Styles>
  <Style selector="Button.primary" background="accent" rounding="12" height="42" />
  <Style selector="Card, #hero" padding="28" />
  <Style target="Text" class="muted" color="muted" font_size="13" />
</Styles>
```

- Selectors: `Tag`, `.class`, `Tag.class`, `#id`, `*`, and comma-separated lists.
- `target` + `class` is sugar for `Tag.class`.
- Precedence: theme token → stylesheet rule (later rules win) → node attribute. A node attribute always beats a rule.
- Pseudo-classes: `Button:hover`, `Button:focus`, `Button:disabled` (also `:active`, treated as focus). Rules with a state are compiled into prefixed attributes at load time (`hover.background`, `focus.color`, `disabled.background`), and the renderer consults them per frame — a hovered card paints `hover.background` as its outline, a disabled button paints `disabled.color`.
- Inheritance: `color`, `font_size` and `font_family` flow from a parent node to every child that does not set them itself, so one `<Card color="muted">` mutes the whole subtree. An explicit attribute on the child still wins; nothing is inherited across `<Page>` or `<Dialog>` boundaries.
- Rules only inject attributes; they cannot restructure the tree.

## Themes

The root accepts `theme="dark"` or `theme="light"`. Rust callers can replace every color and geometry token through `AppBuilder::with_theme` or `XmlRuntime::set_theme`.

Set `debug="true"` on the root for the wgpu/FPS/node-count status bar.


## Menus and dialogs

```xml
<MenuBar>
  <Menu label="File">
    <MenuItem text="Open…" on_click="dialog:info=Open|Ctrl+O" />
    <MenuItem text="Quit"  on_click="confirm:quit=Quit?|Unsaved changes" />
  </Menu>
</MenuBar>

<Dialog title="Settings" bind="settings" width="420">
  <Text>Floating window; closing writes `false` back to `settings`.</Text>
</Dialog>
```

`<Menu>` accepts `label` or `text`. `<Dialog>` needs `title`; `bind` keeps it open while the key is true.

Right-click menus attach to any node with `context`:

```xml
<Card context="increment:threads" context_label="+1 thread">
  right-click me
</Card>

<Button context="notify=done|Thread added;toggle:busy" context_label="Toggle busy">
  click me, right-click me too
</Button>
```

- `context` is a `;`-separated list of normal action strings; `context_label` is the menu item's text and may also be `;`-separated (`"Open;Close"`).
- The menu is an egui popup: rounded 12 px corners, a real border, a drop shadow, and it floats **above** the card instead of being clipped by it.
- Actions fired from the menu are queued into egui memory and dispatched by the runtime on the next frame, so they behave exactly like an inline `on_click`.

## Additional controls

| Tag | Key attributes |
| --- | --- |
| `Selectable` | `bind`, `value`, `text` — one selected row in a list |
| `Radio` | `bind`, `value`, `text` — mutually exclusive group |
| `Spinner` | `size` — indeterminate activity |
| `Hyperlink` | `text` / `href` — emits the action, does not open a browser |
| `DragValue` | `bind`, `min`, `max`, `speed` |
| `Collapsing` | `text`, `open` (alias `Tree`) |
| `ColorPicker` | `bind` — stores `#RRGGBBAA` in state |
| `Slot` | `name`, `fallback`, `placeholder` — plugin seat |
| `Custom` | `widget` — widget resolved from the plugin registry |

## Plugin seats

```xml
<Slot name="kpi" fallback="true">
  <Text>Shown when no plugin registered into `kpi`.</Text>
</Slot>
<Custom widget="gauge" bind="load" />
```

Rust side: implement `better_rsui::Plugin`, then `AppBuilder::plugin(...)` or `XmlRuntime::register_plugin(...)`. `plugin:add=name`, `plugin:remove=name`, `plugin:toggle=name` work from any `on_click`, so the document can mount and unmount its own extensions at runtime.

## Dynamic pages

A shell can host pages that live in their own files. Nothing is compiled in, so a
new screen is "write an XML file, drop it into the folder".

```xml
<Ui pages_dir="pages" initial="page=overview">
  <Row height="44"><Text>Console</Text><Spacer /><Button on_click="pages:reload">Rescan</Button></Row>
  <Pages bind="page" />
</Ui>
```

```xml
<!-- pages/overview.xml -->
<Page id="overview" title="Overview">
  <Card><Column><Text>requests {{requests}}</Text></Column></Card>
</Page>
```

| Piece | Meaning |
| --- | --- |
| `pages_dir` | folder scanned at startup, relative to the document's own directory |
| `<Pages bind="page">` | draws a page strip plus the active page; the binding holds the page id |
| `<Page id title>` | root of a page document; its content is drawn where `<Pages>` is |
| `pages:reload` | rescans the folder, picks up added/removed files, reloads changed ones |
| `pages:reload=id` | re-reads one page immediately |
| `pages:scan=dir` | scans another folder at runtime |
| `pages:show=id` | switches the active page from any widget or menu item |

Pages are loaded lazily, share the shell's `State` (so bindings and actions inside a
page reach the same values), and are refreshed every 250 ms while the feature is on.
A page with a syntax error is reported in its own panel and never takes the shell
down; the tab is marked `⚠`.

Rust side:

```rust
use better_rsui::{AppBuilder, XmlPage};

AppBuilder::from_file("examples/pages.xml")?
    .page(XmlPage::inline("metrics", "Metrics", r#"<Page id="metrics"><Text>hi</Text></Page>"#))
    .launch()?;
```

`XmlRuntime::pages()` exposes the shared `PageRegistry` (`scan`, `add`, `remove`,
`reload`, `refresh_changed`, `set_active`), so a plugin or a file watcher can push
pages in while the window is open. `examples/pages.xml` + `examples/pages/*.xml` is a
working shell with three pages.

## Fonts

`egui` ships Latin-only fonts. On the first frame the runtime looks for a CJK font
(`msyh.ttc` on Windows, `PingFang.ttc` on macOS, `NotoSansCJK`/WenQuanYi on Linux)
and registers it as a fallback for proportional and monospace text, plus a `cjk`
family that `font_family="cjk"` can select. Nothing is embedded, so the crate stays
small and Chinese, Japanese and Korean text renders out of the box.

- `<Ui font="/path/font.ttf">` pins a specific face; `font="system"` forces discovery.
- `BETTER_RSUI_FONT=/path/font.ttf` overrides both.
- `better_rsui::install_system_font(&ctx)` / `install_font_bytes(&ctx, "name", bytes)`
  do the same for hand-built `egui` apps.

## Native system actions

| Action | Effect |
| --- | --- |
| `dialog:info=Title\|Body` | message box (also `warn`, `error`) |
| `confirm:key=Title\|Body` | yes/no; result written to `key` as boolean |
| `pick:file=key=*.png` | open-file dialog; path written to `key` |
| `pick:files=key` | multi-select; paths joined with newlines |
| `pick:folder=key` | folder picker |
| `pick:save=key=report.txt` | save dialog |
| `notify=Title\|Body` | desktop notification |
| `copy=key` | copy the state value to the clipboard |

These require the `system` feature (on by default). Without it the actions are logged to stderr and everything else keeps working.

## Window state

`window.width`, `window.height`, `window.focused`, `window.minimized`, `window.maximized` and `window.event` are updated every frame, so `<Text>{{window.width}}</Text>` and `<If when="window.focused">` just work. Add `on_close="..."` to the root to run an action when the OS asks to close.

## Full picture

`examples/gallery.xml` shows every node type; `examples/pages.xml` plus
`examples/pages/` is the dynamic-page shell; `examples/plugins.xml` with `examples/plugins.rs` shows seats; `examples/system.xml` shows dialogs, pickers and notifications. `examples/showcase.xml` uses a stylesheet, a three-track grid, tabs, a combo box, chips and declarative actions in one file; `examples/settings.xaml` renders the same runtime from XAML.
