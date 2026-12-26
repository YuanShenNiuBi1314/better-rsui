# better-rsui

**用 XML / XAML 写 Rust 桌面程序 —— 像写网页一样简单，跑起来是原生。**
**Native Rust desktop GUI in declarative XML / XAML — web-like authoring, native speed.**

`0.3.0`（nt / unix / micro） · 默认构建仅自研引擎（无 egui） · 作者 / Author: **Beijing Academy ZiYi Zhang** · License: MIT OR Apache-2.0

[中文](#中文) · [English](#english) · [XML 参考](docs/XML.md) · [XAML 参考](docs/XAML.md) · [架构](docs/ARCHITECTURE.md) · [引擎 API](docs/ENGINE_API.md) · [竞品对照](docs/competitive.md) · [与 egui 对比](docs/EGUI-VS-BETTER-RSUI.md) · [基准](docs/BENCHMARKS.md)

![blurred desktop background](docs/images/desktop-bg-lake.png)

---

## 中文

### 0.2.0-nt 新增

- **自研 XML 解析器（零依赖）**：`src/xmlp.rs`，单遍字节扫描、扁平数组 + 索引链表存节点、支持命名空间绑定与位置报错；`roxmltree` 已从依赖中移除（只作为基准测试的 dev-dependency）。同机 release 基准稳定快于 roxmltree（showcase 小页面语料实测约 1.2–2.2×，随机器负载波动）；解析与行号查询均为线性，8000 行 / 630 KB 文档从 10.6 s 降到 7.7 ms。
- **XML 编译进产物（AOT）**：`better-rsui compile ui.xml -o ui_data.rs` 把 XML 编成纯 Rust 源码，`bundle` 也已切到这条路，运行时不再解析 XML。
- **通用样式表复用**：`<Styles src="theme.xml" />` 可引用外部样式文件（相对当前文档目录），多页面/组件共用一套 `<Style>`。
- **动态页面双轨制**：`better_rsui::dynamic` 提供二进制快照 `encode`/`decode`、生成零依赖 cdylib 源码 `cdylib_source`、`compile_to_library`（调 `rustc` 编成 `.dll`）与 `load_library`（Win32 `LoadLibraryW`/`GetProcAddress` 加载）。测试覆盖“XML → dll → 加载解码 == 解释结果”。
- **拖拽即所得编辑器**：`tools/xml-editor/index.html` 单文件即可打开（左控件栏、中画布、右属性面板、XML 实时预览/导入/保存），`showcase/pages/studio.xml` 即由它的模型导出。

- **自研原生内核（v0.2，实验性，`engine` feature）**：`src/engine/` 不再经过 egui / eframe / winit —— 手写 Win32 窗口与消息泵、wgpu 30 surface（raw-window-handle）、自研 2D 实例化渲染器（圆角矩形 + 环形描边 + 柔光径向 SDF）、GDI 字形图集、声明式布局（Column/Row/Card/Grid/Text/Button/Chip/Slider/Progress/TextInput/Checkbox，`{{var}}` 绑定与 `on_click` 动作）。**v0.2 迁移层**：可复用的 `EngineApp` 宿主（`engine::app`）——多页面注册、`nav:<page>` 滑动+淡入转场、内建深/浅色主题（`theme:toggle|light|dark`，命名颜色自动跟随）、三套程序化动画背景（`bg:next` 切 aurora 流光 / plain 纯色 / dusk 暮色，`engine::bg`）、自动高对比文字描边（按文字明度取反色细描边，默认开启）、带淡出的 toast、`overlay` 插件绘制钩子。`cargo run --release --no-default-features --features engine --bin rsui-core` 启动 `rsui-core`，内嵌 home/theme/motion/heavy/plugins/studio 六个页面与 `showcase/pages/engine_lab.xml` 实验室页（见 `docs/engine-v0.2-*.png`）。同机实测（1180×784、关垂直同步约 640 fps、约 1.0–1.2 ms CPU/帧），合成点击序列验证：9 次点击全部触发（背景切换、主题切换、计数、通知、页面跳转）。**注意：** 这是并行的新内核，`renderer.rs`/`runtime.rs` 的完整运行时（位图/SVG/视频/桌面虚化背景、浮动插件席位、页面缓存、系统事件、动态页面热替换等）尚未迁移到这层内核。

### 自研引擎（`engine`）API 速览

完整公开 API 见 [docs/ENGINE_API.md](docs/ENGINE_API.md)。下面是宿主与页面的最小用法。

**EngineApp 宿主**

- `EngineApp::new(title, width, height) -> Option<EngineApp>`：建窗口、GPU surface 与画家；任一失败返回 `None`。
- 页面注册：`page(name, xml)` 从 XML 文本注册；`page_file(name, path)` 从磁盘文件注册；`add_document(name, document)` 注册已解析文档。`show(name)` 无转场切换，`navigate(name)` 带滑动 + 淡入转场。
- 查询：`current_page()` 当前页名、`page_names()` 全部页面（注册序）、`adapter_info()` 后端/适配器/present 模式。
- 运行：`run() -> EngineStats`，返回帧计数、UI/GPU/上传/编码/提交等阶段毫秒均值、矩形/文本实例数均值、悬停/点击/转场/导航计数。
- 公开字段：`state: UiState`（绑定变量、鼠标、主题、背景变体、toast 等）；`overlay: Option<OverlayFn>`（每帧自定义绘制钩子，插件/浮层用）。

**页面与绑定**

- 内核当前支持的节点子集：容器 `Window/Page/Viewport/Column/Scroll/Row/Card/Grid/Separator/Spacer`；控件 `Text/Hyperlink/Button/Chip/Slider/Progress/TextInput/TextArea/Checkbox`（完整清单见 ENGINE_API.md 第 4.2 节）。
- `{{key}}` 插值从 `state.vars` 取值；`bind` 双向绑定；动作串 `increment / set / toast / nav / theme / bg / plugin` 在 `layout::fire` 分发。

**主题与背景**

- 深浅色：`theme:toggle | light | dark`；命名色跟随当前主题，十六进制字面量保持字面。
- 三套程序化背景：`bg:next` 循环 aurora 流光 / plain 纯色 / dusk 暮色（`engine::bg`）。
- 自动高对比文字描边默认开启（`state.auto_contrast`）；带淡出的 toast。

**动画**

- 导航转场为 0.32 s 滑动 + 淡入；背景团块按 `state.time` 动画时钟漂移。native 后端的 11 种转场与页面形状缓存尚未迁移到内核。

**插件 / 扩展**

- `overlay` 钩子每帧在页面之后、toast 之前调用；签名 `FnMut(&mut Painter, &mut UiState, f32, f32, f32)`（画家 / 状态 / 宽 / 高 / 时间秒）。
- native 后端的 `<Slot>` 插件席位、动态页面与目录扫描尚未迁移到内核（见限制）。

**系统事件**

- 内核窗口事件由 `engine::window` 投递为 `WEvent`（Resize / MouseMove / MouseDown / MouseUp / Wheel / Key / Char）。native 后端的 `window.*` 状态镜像（焦点 / 最大化 / 关闭 / 缩放）尚未迁移。

**性能数据（本仓库既有实测）**

- 1180×784、关垂直同步：约 640 fps、约 1.0–1.2 ms CPU/帧。
- 六页 1700×900：UI 阶段 0.14–0.26 ms（旧 showcase 0.35–0.80 ms）；整进程 CPU/帧 3.5–4.5 ms（旧 showcase 8.5–9.4 ms，DX12）。
- engine 内核编译产物体积、跨框架同屏基准：**待 WS13/WS14 实测填入**。

### 这是什么

`better-rsui` 是建在 `egui` / `eframe 0.38` + `wgpu` 之上的**声明式 UI 运行时**：

- **界面** 用 XML（或 WPF 风格的 XAML 子集）描述，41 种节点开箱即用；
- **样式** 用 `<Styles>` + 选择器描述（`Button.primary`、`:hover`、`:focus`、`:disabled`，类 CSS 的继承与类匹配）；
- **行为** 用动作串描述（`on_click="increment:count"`、`set:tab=0`、`theme:dark`…），只有没被识别的动作才需要写 Rust；
- **交付** 没有 Chromium、Node 或 WebView —— 产物就是一个原生可执行文件，`better-rsui bundle` 能把 XML 直接编进二进制做单文件绿色版。

一句话：**egui 的性能与零依赖 + Web 式的声明开发体验**。

### 我们觉得它好在哪（以及诚实的边界）

- **同样的界面，代码量是手写 egui 的零头。** 仓库里的对照实验用 500 行级别的界面分别手写 egui 与用 XML 驱动；两者帧率打平（60 fps），XML 版每帧 CPU 约是手写版的 1.8 倍（0.37 ms vs 0.21 ms），只占 16.7 ms 预算的 2.2%。省掉的是布局、绑定、样式与动画的样板代码。
- **egui 本身没有、我们补齐的能力**：
  - **动态背景全家桶**：渐变 / 位图 / SVG / 视频循环（GIF·APNG·WebP·MP4-H.264）/ 自定义渲染器 / **桌面壁纸实时虚化**，运行中随意切换；
  - **桌面背景虚化**：读取系统当前壁纸，按显示器坐标逐像素对齐窗口、模糊后画在窗口底层；用户换壁纸 1.5 秒内自动跟随，无需重启（这是 egui / eframe 里拿不到的能力）；
  - **插件席位**：`<Slot>` + `floating::place()`，多个插件声明到同一位置会自动排开，不重叠；
  - **页面形状缓存**：复杂页（1800+ 节点）开缓存后每帧 CPU 从 4.24 ms 降到 0.25 ms（用几十 KB 内存换的），字体图集重建时自动失效重建；
  - **自动高对比描边**：给每段文字自动加一层背景反色细描边，换成任何壁纸/视频都读得清，显式 `contrast="off"` 才关闭；
  - **11 种转场动画**（genie / swirl / unfold / fall / zoom / pop / slide…），新标签页像 macOS 启动台一样从角落扭曲飞出；
  - **响应式缩放**：窗口缩放时按设计尺寸等比缩放 UI，超出内容自动进滚动区，不会出现“缩一半拖不回来”；
  - **原生系统能力**：系统对话框、确认框、文件/目录/保存选择框、通知、剪贴板，一行动作串调用，全部后台线程非阻塞；
  - **内建深浅色**（`theme="auto|light|dark"`）、透明玻璃窗（Acrylic / Mica / Tabbed / Blur，Windows `SetWindowCompositionAttribute`）。

**边界**（不吹大）：当前是 `0.1.0-nt` 预览版；XAML 只覆盖文档化的子集（不支持 `ControlTemplate` / Storyboard，加载时会带行号报错而不是静默降级）；无绝对定位（`Area`）；无 XML→Rust 代码生成（解释执行节点树）；伪类只覆盖 `:hover/:focus/:disabled`；无完整 CSS 层叠，节点属性仍是最高优先级。详见 [docs/EGUI-VS-BETTER-RSUI.md](docs/EGUI-VS-BETTER-RSUI.md)。

### 快速开始

需要 **Rust 1.95+**（edition 2024）。

```bash
git clone https://github.com/YuanShenNiuBi1314/better-rsui.git
cd better-rsui
cargo run -- run examples/gallery.xml      # 全控件画廊
cargo run -- run examples/showcase.xml     # 栅格 + 样式表 + 标签页 + 声明式交互
cargo run -- run examples/system.xml       # 原生对话框 / 文件选择 / 通知 / 窗口事件
cargo run -- run examples/settings.xaml    # XAML 页面
cargo run -- run examples/dock.xml         # Dock 五区
cd showcase && cargo run --release         # 完整验收程序（见下文“showcase 示例”）
```

CLI：

```bash
better-rsui check ui.xml                   # 校验并报告带行号的错误/警告
better-rsui run ui.xml                     # 运行（.xaml 自动识别）
better-rsui bundle ui.xml -o build/ops     # 生成单文件绿色版 crate
```

### 最小应用

```rust,no_run
use better_rsui::AppBuilder;

fn main() -> better_rsui::Result<()> {
    AppBuilder::from_xml(r#"
        <Ui title="Counter" size="640x420" theme="dark">
            <Card>
                <Column spacing="16">
                    <Text font_size="28" strong="true">Count: {{count}}</Text>
                    <Button on_click="increment:count">Increment</Button>
                    <Slider bind="volume" min="0" max="100" />
                </Column>
            </Card>
        </Ui>
    "#)?
    .with_state("count", 0)
    .with_state("volume", 50.0)
    .launch()
}
```

### XML：布局、样式与绑定

```xml
<Ui title="Operations" size="1320x660" theme="dark" padding="20" initial="tab=0,queue=68">
  <Styles>
    <Style selector="Button.primary" background="accent" rounding="12" height="42" />
    <Style selector="Card" rounding="18" padding="18" />
    <Style selector="Text.title" font_size="26" strong="true" />
  </Styles>

  <Text class="title">Operations</Text>

  <Grid columns="250,*,300" gap="16">
    <Card fill="true">
      <Column spacing="8">
        <Text class="muted">WORKSPACES</Text>
        <Button variant="ghost" align="left" on_click="set:tab=0">Overview</Button>
      </Column>
    </Card>

    <Card fill="true">
      <Tabs bind="tab">
        <Tab title="Overview">
          <Slider bind="queue" min="0" max="100" decimals="0" />
          <ComboBox bind="region" width="180">
            <Option value="Beijing">Beijing</Option>
            <Option value="Shanghai">Shanghai</Option>
          </ComboBox>
          <Button class="primary" on_click="reset:queue=0">Drain now</Button>
        </Tab>
        <Tab title="Settings">
          <TextInput bind="note" placeholder="binds live" />
        </Tab>
      </Tabs>
    </Card>

    <Card fill="true">
      <Text>Bound: {{note}}</Text>
    </Card>
  </Grid>
</Ui>
```

三列栅格 `250,*,300`：固定像素列、吃剩余空间的权重列、固定右栏；`*` 列不会窄于内容最小宽度，溢出只裁剪不压邻居。

### 动作串速查（不用写回调）

| 动作 | 作用 |
|---|---|
| `set:key=value` / `toggle:key` / `increment:key` / `reset:key=0` | 改状态（支持插值 `{{item.id}}`） |
| `theme:toggle\|light\|dark\|auto` | 切换深浅色 / 跟随系统 |
| `contrast:auto\|strong\|off` | 自动高对比描边 |
| `glass:on\|off\|toggle`、`backdrop:acrylic\|mica\|tabbed\|blur\|none` | 玻璃面板 / 窗口材质 |
| `bg:gradient:…\|image:…\|svg:…\|video:…\|custom:name\|desktop\|desktop:path\|none` | 切换动态背景 |
| `plugin:add\|remove\|toggle=名字` | 挂载 / 卸载插件 |
| `dialog:info\|warn\|error=…`、`confirm:key=…`、`pick:file\|folder\|save=`、`notify=…`、`copy=…` | 原生系统能力，全部非阻塞 |
| `pages:reload`、`theme:*`、`window.*` 状态 | 动态页面重扫 / 窗口事件镜像（尺寸、焦点、最大化、缩放） |

### 动态背景与桌面虚化

根属性 `<Ui background="…">` 或动作 `on_click="bg:…"`：

| 写法 | 效果 |
|---|---|
| `gradient:#1b1f3a,#7166ff,135` | 多段线性渐变（可写主题令牌） |
| `image:bg.png` / `svg:bg.svg` / `video:loop.gif`（或 MP4） | 位图 / 矢量 / 循环视频，`background_blur="24"` 可整体模糊 |
| `custom:stars` | 自己写的渲染器（闭包直接拿 `egui::Painter` + 时间） |
| `desktop` / `desktop:<路径>` | **当前系统壁纸的虚化版**：按显示器坐标对齐窗口，换壁纸 1.5 s 内自动重载 |

```rust,no_run
// Rust 侧同样一行：
let app = better_rsui::AppBuilder::from_file("ui.xml")?
    .with_background(better_rsui::background::DesktopBackground::new(None).blur(24.0));
```

虚化的窗口里仍然看得见桌面：壁纸上是“BRS”，窗口里就是虚化的“BRS”，位置一模一样。

![desktop blur on a test wallpaper](docs/images/desktop-bg-live.png)

### 加载 XAML

```rust,no_run
let app = better_rsui::AppBuilder::from_xaml(r#"
    <Window xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation" Title="Hi">
        <StackPanel>
            <TextBlock Text="Hello" FontSize="24" />
            <Button Content="Click" />
        </StackPanel>
    </Window>"#)?;
app.launch()
```

`Document::load` 按扩展名自动选方言；不支持的属性不会被悄悄丢掉，而是在 `check` 与启动时打印带行号的警告。

### 动态页面、插件席位与单文件交付

- **动态页面**：`pages_dir="pages"` + `<Pages bind="page" />`，目录里每个 `<Page>` 文件就是一张页；运行中往目录里丢文件、`pages:reload` 后页签立即出现，页面共用外壳状态，坏页只在原位报错。也可从 Rust 用 `XmlPage::inline` / `PageRegistry` 推送。
- **插件席位**：`<Slot name="kpi" />` 由运行时注册表填充，`plugin:add/remove/toggle` 动态挂载卸载；同一锚点声明多个浮层会自动排开（`floating::anchor` + `floating::place`）。
- **单文件交付**：

```bash
better-rsui bundle examples/showcase.xml -o build/ops --name ops-console
cd build/ops && cargo build --release     # target/release/ops-console 即单文件，XML 已编译进去
```

### showcase 示例（`showcase/`）

![showcase](docs/images/desktop-bg-lake.png)

`showcase/` 是复杂度拉满的验收程序：1360×720，5 个页面（首页 / 主题与背景 / 动画与特效 / 重页面·缓存 / 插件）、5 个插件（悬浮球、底部 dock、媒体播放卡、性能 HUD、通知中心）、11 种转场、动态背景与桌面虚化、形状缓存（300 行 `<For>` 页 1800+ 节点）、响应式缩放、自动描边、深浅色切换。

```bash
cd showcase && cargo run --release
```

- 环境变量：`SHOWCASE_PAGE=theme`（启动进指定页）、`SHOWCASE_BG=desktop`（桌面壁纸虚化启动）、`SHOWCASE_DIR=<dir>`（assets 所在目录）。
- 在「主题与背景」页点 **桌面背景虚化** 即可看到当前桌面壁纸的虚化版（换成带大字的壁纸效果最直观）。
- Windows 可执行文件版本见 GitHub Releases 附件 `showcase-windows-x64.zip`（解压双击 `showcase.exe`）。

### 访问 wgpu / 嵌入现有应用

- `on_setup(|cc| …)` 在原生图形上下文创建后执行，可拿到共享的 `adapter / device / queue` 注册自定义 `egui_wgpu` 回调；`better_rsui::{egui, wgpu, eframe}` 直接 re-export。
- `XmlRuntime::new(document, state, theme)` 可以嵌进任何已有 `eframe::App`，在 `ui()` 里调 `runtime.show(ui)`。

### 文档

- [docs/XML.md](docs/XML.md) — 节点与属性权威参考
- [docs/XAML.md](docs/XAML.md) — XAML 子集映射与限制
- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) — 模块与数据流
- [docs/ENGINE_API.md](docs/ENGINE_API.md) — 自研引擎公开 API 参考
- [docs/competitive.md](docs/competitive.md) — 与主流桌面 GUI 框架的竞品对照
- [docs/EGUI-VS-BETTER-RSUI.md](docs/EGUI-VS-BETTER-RSUI.md) — 与 egui 的逐项能力对比和优化点
- [docs/BENCHMARKS.md](docs/BENCHMARKS.md) / [docs/COMPARISON.md](docs/COMPARISON.md) — 性能数字与复现方式

### 测试

```
cargo test --lib           # 61 项单元测试
cargo test                 # 另含集成测试（native / pages / templates）
```

### License

MIT OR Apache-2.0 © Beijing Academy ZiYi Zhang

---

## English

### New in 0.2.0-nt

- **Own zero-dependency XML parser** (`src/xmlp.rs`): single-pass byte scanner, flat node/attribute arrays with index-linked children, namespace bindings and line/column errors. `roxmltree` is gone from the dependency list (kept only as a dev-dependency for the benchmark): consistently faster than roxmltree in release (about 1.2–2.2x on the small showcase-page corpus, depending on machine load); parsing and line lookup are linear — an 8,000-row / 630 KB document went from 10.6 s to 7.7 ms.
- **Ahead-of-time compilation**: `better-rsui compile ui.xml -o ui_data.rs` emits plain Rust, and `bundle` now uses it — no XML parsing at runtime.
- **Reusable stylesheets**: `<Styles src="theme.xml" />` pulls in an external rule file relative to the document.
- **Dynamic pages, two tracks**: `better_rsui::dynamic` provides snapshot `encode`/`decode`, dependency-free cdylib source generation, `compile_to_library` (drives `rustc`) and `load_library` (Win32 `LoadLibraryW`/`GetProcAddress`). Tested end-to-end: XML → dll → decoded document equals the interpreted one.
- **Drag-and-drop XML editor**: single-file `tools/xml-editor/index.html`; `showcase/pages/studio.xml` was exported from its model.

- **Self-written native core (v0.2, experimental, `engine` feature)**: `src/engine/` bypasses egui / eframe / winit entirely — hand-written Win32 window + message pump, wgpu 30 surface via raw-window-handle, own instanced 2D painter (rounded rects + ring strokes + soft radial glows), GDI glyph atlas, and a declarative layout pass (Column/Row/Card/Grid/Text/Button/Chip/Slider/Progress/TextInput/Checkbox with `{{var}}` bindings and `on_click` actions). **v0.2 migration layer**: a reusable `EngineApp` host (`engine::app`) — multi-page registry, `nav:<page>` slide+fade transitions, built-in dark/light theme (`theme:toggle|light|dark`, named colours follow automatically), three procedural animated backgrounds (`bg:next` cycles aurora / plain / dusk via `engine::bg`), automatic high-contrast text outline (thin inverse-lightness halo, on by default), fading toast, and an `overlay` hook for plugin drawing. `cargo run --release --no-default-features --features engine --bin rsui-core` launches `rsui-core` with the six embedded showcase pages plus `showcase/pages/engine_lab.xml` (`docs/engine-v0.2-*.png`). Measured on the dev machine (1180×784, ~640 fps without vsync, ~1.0–1.2 ms CPU/frame); a synthetic click sequence verified all 9 clicks (background cycle, theme toggle, counter, toast, page navigation). **Note:** this is a parallel new core — the remaining runtime features (bitmap/SVG/video/desktop-blur backgrounds, floating plugin seats, page cache, system events, dynamic page hot-swap) are not yet migrated onto it.

### Engine (`engine`) API overview

The full public API is documented in [docs/ENGINE_API.md](docs/ENGINE_API.md). The host and page basics follow.

**EngineApp host**

- `EngineApp::new(title, width, height) -> Option<EngineApp>`: creates the window, GPU surface and painter; returns `None` if any step fails.
- Page registration: `page(name, xml)` from XML text; `page_file(name, path)` from a file; `add_document(name, document)` for an already-parsed document. `show(name)` switches instantly (no transition); `navigate(name)` switches with a slide + fade transition.
- Inspection: `current_page()`, `page_names()` (registration order), `adapter_info()` (backend / adapter / present mode).
- Run: `run() -> EngineStats` returns frame counts, per-phase millisecond averages (UI / GPU / upload / pass encode / submit), average rect/text instance counts, and hover/click/transition/navigation counters.
- Public fields: `state: UiState` (bound vars, mouse, theme, background variant, toast, …); `overlay: Option<OverlayFn>` (per-frame custom draw hook for plugins/overlays).

**Pages and bindings**

- Current engine node subset: containers `Window/Page/Viewport/Column/Scroll/Row/Card/Grid/Separator/Spacer`; controls `Text/Hyperlink/Button/Chip/Slider/Progress/TextInput/TextArea/Checkbox` (full list in ENGINE_API.md §4.2).
- `{{key}}` interpolation reads from `state.vars`; `bind` is two-way; action verbs `increment / set / toast / nav / theme / bg / plugin` dispatch through `layout::fire`.

**Theme and backgrounds**

- Light/dark: `theme:toggle | light | dark`; named colours follow the active theme, hex literals stay literal.
- Three procedural backgrounds: `bg:next` cycles aurora / plain / dusk (`engine::bg`).
- Automatic high-contrast text outline is on by default (`state.auto_contrast`); fading toast included.

**Animation**

- Navigation transitions are 0.32 s slide + fade; background blobs drift on the `state.time` animation clock. The native backend's 11 transitions and per-page shape cache are not yet migrated to the engine core.

**Plugins / extension**

- The `overlay` hook runs every frame after the page, before the toast; signature `FnMut(&mut Painter, &mut UiState, f32, f32, f32)` (painter / state / width / height / time in seconds).
- The native backend's `<Slot>` plugin seats, dynamic pages and directory scan are not yet migrated to the engine core (see limits).

**System events**

- Engine window events are delivered by `engine::window` as `WEvent` (Resize / MouseMove / MouseDown / MouseUp / Wheel / Key / Char). The native backend's `window.*` state mirror (focus / maximized / close / scale) is not yet migrated.

**Performance (measurements already in this repo)**

- 1180×784, without vsync: ~640 fps, ~1.0–1.2 ms CPU/frame.
- Six pages at 1700×900: UI phase 0.14–0.26 ms (old showcase 0.35–0.80 ms); whole-process CPU/frame 3.5–4.5 ms (old showcase 8.5–9.4 ms, DX12).
- Engine-core binary size and cross-framework head-to-head benchmarks: **pending WS13/WS14 measurement**.

### What is better-rsui?

`better-rsui` is a **declarative UI runtime** built on top of `egui` / `eframe 0.38` + `wgpu`.

- **UI** is described in XML (or a WPF-style **XAML subset**) — 41 built-in node types.
- **Styles** are `<Styles>` sheets with selectors (`Button.primary`, `:hover`, `:focus`, `:disabled`), CSS-like inheritance and class matching.
- **Behaviour** is action strings (`on_click="increment:count"`, `set:tab=0`, `theme:dark`, …). Rust callbacks are only needed for actions you invent yourself.
- **Shipping**: no Chromium, no Node, no WebView. A release build is a single native executable; `better-rsui bundle` compiles XML into the binary with `include_str!`.

In one sentence: **egui's performance and zero-dependency footprint with a web-like declarative authoring experience.**

### Why it feels good (and where the limits are)

- **The same screen takes a fraction of hand-written egui code.** Our 500-line duel (same UI hand-coded with egui vs. driven by XML) runs at the same 60 fps; the XML version spends ~1.8× the per-frame CPU of the hand-written one (0.37 ms vs 0.21 ms) — 2.2% of the 16.7 ms budget. What you save is layout, binding, styling and animation boilerplate.
- **Things egui does not ship that we add:**
  - **Dynamic backgrounds**: gradient / bitmap / SVG / looping video (GIF · APNG · WebP · MP4-H.264) / custom painter / **live blurred desktop wallpaper**, switchable at runtime;
  - **Desktop wallpaper blur**: reads the current Windows wallpaper, aligns it to the window in monitor coordinates, blurs it and paints it behind the UI; follows wallpaper changes within 1.5 s, no restart required;
  - **Plugin seats**: `<Slot>` + `floating::place()` — plugins declaring the same anchor are arranged automatically and never overlap;
  - **Per-page shape cache**: a heavy page (1800+ nodes) drops from 4.24 ms to 0.25 ms per frame of CPU for a few dozen KB of memory; invalidated automatically when the font atlas is rebuilt;
  - **Auto contrast outline**: every text run gets a thin inverted outline, so it stays readable over any wallpaper or video — opt out with `contrast="off"`;
  - **11 transition animations** (genie / swirl / unfold / fall / zoom / pop / slide …);
  - **Responsive scaling**: the UI scales with the window around a design size; overflowing content goes into a scroll area instead of getting clipped off-screen;
  - **Native system capabilities**: message boxes, confirm dialogs, file/folder/save pickers, notifications and clipboard — one action string each, all on background threads (non-blocking);
  - **Built-in light/dark** (`theme="auto|light|dark"`) and translucent windows (Acrylic / Mica / Tabbed / Blur via Windows `SetWindowCompositionAttribute`).

**Honest limits** (`0.1.0-nt` preview): XAML covers a documented subset only (`ControlTemplate` / Storyboard are rejected with a line number, not silently ignored); no absolute positioning (`Area`); no XML→Rust code generation (the tree is interpreted); pseudo-classes are limited to `:hover/:focus/:disabled`; there is no full CSS cascade — node attributes still win. See [docs/EGUI-VS-BETTER-RSUI.md](docs/EGUI-VS-BETTER-RSUI.md).

### Quick start

Requires **Rust 1.95+** (edition 2024).

```bash
git clone https://github.com/YuanShenNiuBi1314/better-rsui.git
cd better-rsui
cargo run -- run examples/gallery.xml      # all-widgets gallery
cargo run -- run examples/showcase.xml     # grid + stylesheet + tabs + actions
cargo run -- run examples/system.xml       # native dialogs / pickers / notifications / window events
cargo run -- run examples/settings.xaml    # XAML page
cargo run -- run examples/dock.xml         # 5-region dock
cd showcase && cargo run --release         # the full showcase app
```

CLI:

```bash
better-rsui check ui.xml                   # validate, with line-numbered errors/warnings
better-rsui run ui.xml                     # run (.xaml auto-detected)
better-rsui bundle ui.xml -o build/ops     # single-file portable crate
```

### Minimal app

```rust,no_run
use better_rsui::AppBuilder;

fn main() -> better_rsui::Result<()> {
    AppBuilder::from_xml(r#"
        <Ui title="Counter" size="640x420" theme="dark">
            <Card>
                <Column spacing="16">
                    <Text font_size="28" strong="true">Count: {{count}}</Text>
                    <Button on_click="increment:count">Increment</Button>
                    <Slider bind="volume" min="0" max="100" />
                </Column>
            </Card>
        </Ui>
    "#)?
    .with_state("count", 0)
    .with_state("volume", 50.0)
    .launch()
}
```

### Actions cheat sheet

| Action | Effect |
|---|---|
| `set:key=value` / `toggle:key` / `increment:key` / `reset:key=0` | mutate state (supports `{{item.field}}` interpolation) |
| `theme:toggle\|light\|dark\|auto` | switch light / dark / follow-system |
| `contrast:auto\|strong\|off` | auto contrast outline for text |
| `glass:on\|off\|toggle`, `backdrop:acrylic\|mica\|tabbed\|blur\|none` | glass panels / window material |
| `bg:gradient:…\|image:…\|svg:…\|video:…\|custom:name\|desktop\|desktop:path\|none` | switch dynamic background |
| `plugin:add\|remove\|toggle=name` | mount / unmount a plugin |
| `dialog:info\|warn\|error=…`, `confirm:key=…`, `pick:file\|folder\|save=`, `notify=…`, `copy=…` | native OS features, non-blocking |
| `pages:reload`, `theme:*`, `window.*` state | rescan dynamic pages / window facts (size, focus, maximize, scale) |

### Dynamic background & desktop blur

`<Ui background="…">` or `on_click="bg:…"`:

| Value | Result |
|---|---|
| `gradient:#1b1f3a,#7166ff,135` | multi-stop linear gradient (theme tokens allowed) |
| `image:bg.png` / `svg:bg.svg` / `video:loop.gif` (or MP4) | bitmap / vector / looping video; `background_blur="24"` blurs it |
| `custom:stars` | your own painter closure (`egui::Painter` + time) |
| `desktop` / `desktop:path` | **blurred version of the current system wallpaper**, aligned to the window in monitor coordinates; reloads automatically within 1.5 s |

```rust,no_run
let app = better_rsui::AppBuilder::from_file("ui.xml")?
    .with_background(better_rsui::background::DesktopBackground::new(None).blur(24.0));
```

The blurred text on the wallpaper lines up pixel-for-pixel with the real desktop:

![desktop blur on a test wallpaper](docs/images/desktop-bg-live.png)

### Loading XAML

```rust,no_run
let app = better_rsui::AppBuilder::from_xaml(r#"
    <Window xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation" Title="Hi">
        <StackPanel>
            <TextBlock Text="Hello" FontSize="24" />
            <Button Content="Click" />
        </StackPanel>
    </Window>"#)?;
app.launch()
```

`Document::load` picks the dialect from the extension. Unsupported attributes are reported with line numbers during `check` and at startup — never silently dropped.

### Dynamic pages, plugin seats, single-file builds

- **Dynamic pages**: `pages_dir="pages"` + `<Pages bind="page" />` — every `<Page>` file in the folder is a page. Drop a file in while running, `pages:reload`, and the tab appears; pages share shell state and a broken page reports in place. Also pushable from Rust via `XmlPage::inline` / `PageRegistry`.
- **Plugin seats**: `<Slot name="kpi" />` is filled from the runtime registry with `plugin:add/remove/toggle`; multiple floating plugins claiming one anchor are arranged automatically.
- **Single-file build**:

```bash
better-rsui bundle examples/showcase.xml -o build/ops --name ops-console
cd build/ops && cargo build --release     # target/release/ops-console, XML compiled in
```

### The showcase app (`showcase/`)

`showcase/` is the complexity-heavy acceptance app: 1360×720, 5 pages, 5 plugins (floating orb, dock, media card, FPS HUD, toast center), 11 transitions, dynamic backgrounds + desktop blur, shape cache (a 300-row `<For>` page with 1800+ nodes), responsive scaling, auto contrast and theme switching.

```bash
cd showcase && cargo run --release
```

Env vars: `SHOWCASE_PAGE=theme`, `SHOWCASE_BG=desktop`, `SHOWCASE_DIR=<dir>`.
On the “主题与背景” page press **桌面背景虚化** to see the blurred live wallpaper. A prebuilt Windows binary is attached to GitHub Releases as `showcase-windows-x64.zip`.

### Embedding / accessing wgpu

- `on_setup(|cc| …)` runs once the native graphics context exists — grab the shared `adapter / device / queue` and register custom `egui_wgpu` callbacks. `better_rsui::{egui, wgpu, eframe}` are re-exported.
- `XmlRuntime::new(document, state, theme)` embeds into any existing `eframe::App`; call `runtime.show(ui)` inside `ui()`.

### Documentation

- [docs/XML.md](docs/XML.md) — authoritative node & attribute reference
- [docs/XAML.md](docs/XAML.md) — XAML subset mapping and limits
- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) — modules and data flow
- [docs/ENGINE_API.md](docs/ENGINE_API.md) — self-written engine public API reference
- [docs/competitive.md](docs/competitive.md) — competitive comparison with mainstream desktop GUI frameworks
- [docs/EGUI-VS-BETTER-RSUI.md](docs/EGUI-VS-BETTER-RSUI.md) — capability-by-capability comparison with egui
- [docs/BENCHMARKS.md](docs/BENCHMARKS.md) / [docs/COMPARISON.md](docs/COMPARISON.md) — numbers and how to reproduce

### Tests

```
cargo test --lib           # 61 unit tests
cargo test                 # plus integration tests (native / pages / templates)
```

### License

MIT OR Apache-2.0 © Beijing Academy ZiYi Zhang