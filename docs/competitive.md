# 竞品调研：better-rsui 与主流桌面 GUI 框架对照

> 版本：`better-rsui 0.2.0-nt`　日期：2026-12-20
> 范围：egui、Slint、iced、Druid/Xilem、WPF / XAML / WinUI、Qt Widgets / QML、Dear ImGui、Flutter Desktop、Avalonia。
>
> **数字口径**：本文不编造跨框架性能基准。凡 better-rsui 自身数字，均来自本仓库 `docs/BENCHMARKS.md`、`docs/EGUI-VS-BETTER-RSUI.md` 与 `CHANGELOG.md` 的既有实测；尚未在 WS13/WS14 跑出的指标一律标注「待 WS13/WS14 实测填入」。竞品性能只做定性描述，不引用未经核实的第三方跑分。

## 0. English abstract

better-rsui is a Rust desktop GUI runtime with a declarative XML / XAML-subset authoring layer. It ships two backends: the mature `native` backend on egui/eframe 0.38 + wgpu, and a parallel self-written `engine` core (raw Win32 window + wgpu 30 surface + own instanced 2D painter + GDI glyph atlas, no egui/eframe/winit). This document compares it against egui, Slint, iced, Druid/Xilem, WPF/WinUI, Qt, Dear ImGui, Flutter Desktop and Avalonia across license, architecture, performance posture, declarative authoring, layout, accessibility, binary size and ecosystem, and states explicitly which ideas better-rsui does **not** copy. Quantitative cross-framework benchmarks are pending WS13/WS14 measurement.

---

## 1. 总览矩阵

| 框架 | 语言 / 运行时 | 许可证 | 界面模式 | 渲染后端 | 声明式方式 | 热重载 | 布局模型 | 可访问性 | 典型体积 | 生态成熟度 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| **egui** | Rust | MIT OR Apache-2.0 | 立即模式（immediate mode）+ egui 记忆 | eframe 壳；wgpu / Glow；CPU  tessellation | Rust 代码直接绘制，无标记语言 | 无内建文件热重载（改代码重编重启） | 立即模式水平/垂直栈、Grid、换行流式 | AccessKit 集成 | 原生二进制，依赖 eframe/wgpu；单文件实测见下文 | Rust GUI 中社区最大之一，`egui_extras`/`egui_plot` 等外围 crate 丰富 |
| **Slint** | Rust（也有 C++ / JS / TS / Python / Go 绑定解释器） | **双授权：GPLv3 或商业授权**；闭源商用需购买商业许可 | 保留模式（retained），`.slint` 标记经编译器生成代码 | 后端可换：Skia / Qt / 软件渲染 / OpenGL | 自研 `.slint` 声明式标记语言 | Slint Studio 支持预览热重载 | 响应式 flex / grid 布局 | 基于 AccessKit | 软件渲染后端占用小；Skia 后端更大 | 商业公司（SixtyFPS）背书，社区成长中 |
| **iced** | Rust | MIT | 保留模式，Elm 架构（message → update → view） | wgpu（+ tiny-skia） | Rust builder API，无标记语言 | 无内建文件热重载 | flex / grid 布局 | AccessKit 支持进行中 | 中等，带 wgpu 依赖 | 活跃 Rust 社区，示例与生态成长中 |
| **Druid / Xilem** | Rust | Apache-2.0 OR MIT | 保留模式；Xilem 为响应式框架 | Druid 走 Piet（CPU）；Xilem 计划接 Vello（GPU） | Rust 响应式代码，无标记语言 | 无 | 弹性布局 | 基本缺失 | 小 | 小团队/实验性，生态尚小 |
| **WPF / WinUI** | C# / .NET | Microsoft 专有，随 Windows / .NET 分发 | 保留模式，XAML 树 | WPF 走 DirectX / Direct2D / 3D；WinUI 3 走 Fluent 渲染 | XAML 声明式 + 代码后置 | XAML 编辑有设计器预览，无运行时热替换 | 完备的 WPF 布局（Dock/Grid/Stack/Canvas） | 成熟（UIA 自动化） | 框架随 .NET；自包含部署体积较大 | Windows 企业级生态庞大 |
| **Qt Widgets / QML** | C++（QML 含 JS 式声明脚本） | LGPLv3 / GPLv3 / 商业授权 | 保留模式；Widgets 经典控件树，QML 场景图 | Widgets 自绘；QML Scene Graph（GPU/OpenGL） | C++ 控件代码；QML 声明式标记 | Qt Quick 有预览/热重载工具 | 成熟布局系统 + QML 定位 | 成熟 | 框架庞大；部署可带运行时 | 跨平台桌面生态最成熟之一 |
| **Dear ImGui** | C++ | MIT | **纯立即模式**，无保留控件树 | 后端可插：OpenGL / DX / Metal / Vulkan / bgfx | C++ 代码直接绘制 | 无 | 简单顺序布局，无复杂响应式 | 无内建可访问性 | 代码库极小 | 游戏/工具/调试场景生态庞大 |
| **Flutter Desktop** | Dart | BSD-3-Clause | 保留模式，widget 树 → element 树 | Impeller / Skia | Dart 声明式 widget 组合 | 热重载是核心开发体验（桌面端部分支持） | 完备的响应式布局（Flex/Row/Column/Stack/Grid） | 成熟语义层 | 引擎快照较重，安装包偏大 | 跨端（移动/Web/桌面）生态庞大 |
| **Avalonia** | C# / .NET | MIT | 保留模式，XAML 树 | Skia | XAML 声明式 + 代码后置 | 设计器预览，无运行时热替换 | 类 WPF 布局系统 | 中等，UIA 支持 | 中等，带 Skia | .NET 跨平台社区成长中 |
| **better-rsui** | Rust | MIT OR Apache-2.0 | 双后端：`native`（egui/eframe 保留+立即混合）；`engine`（自研保留式声明内核） | native：eframe/wgpu；engine：wgpu 30 + 自研实例化 2D 画家 + GDI 字形图集 | **XML / XAML 子集**声明式 + 动作串 + `{{var}}` 绑定 | native 后端有文件监听热重载（250 ms 轮询，见 `EGUI-VS-BETTER-RSUI.md`）；engine 内核尚未迁移热替换 | Column/Row/Card/Grid/Dock/For/Scroll/换行流式；单元格裁剪不遮挡 | **尚未接入 AccessKit（缺口）** | Linux release 单文件 **15.0 MB**（`BENCHMARKS.md`）；engine 内核产物尺寸：**待 WS13/WS14 实测填入** | 0.2.0-nt 预览阶段，生态从零起步 |

---

## 2. 逐项档案

### 2.1 egui（ immediate-mode Rust GUI ）

- **定位**：Rust 生态最知名的立即模式 GUI 库，`eframe` 提供原生窗口壳，渲染走 wgpu 或 Glow。
- **架构**：每一帧直接在代码里绘制控件；控件状态由 egui 内部记忆（`egui::Memory`）持久化。文本排版、曲面 tessellation、平台集成均复用 egui 成熟实现。
- **声明式 / 热重载**：没有标记语言，界面即 Rust 代码；没有内建文件热重载，改界面需重编重启。
- **布局**：`vertical` / `horizontal` / `horizontal_wrapped` / `Grid`，立即模式逐处提交光标；流式换行要手写分块循环。
- **可访问性**：通过 AccessKit 提供语义树。
- **体积 / 生态**：原生二进制，依赖 eframe/wgpu；外围 crate（`egui_extras`、`egui_plot`、`egui_dock` 等）丰富。
- **与 better-rsui 的关系**：better-rsui 的 `native` 后端直接建在 egui/eframe 之上；文档模型、绑定语义、视觉令牌与运行时由 better-rsui 自有。对照实验见 `docs/COMPARISON.md` 与 `docs/EGUI-VS-BETTER-RSUI.md`：同屏手写 egui 与 XML 驱动帧率打平，XML 版每帧 CPU 约为手写版 1.8 倍（0.37 ms vs 0.21 ms，占 16.7 ms 预算的 2.2%），省下的是布局、绑定、样式与动画样板。
- **better-rsui 不照抄**：不回到纯立即模式手写界面；保留声明式文档模型与加载期样式编译。

### 2.2 Slint（自研声明式标记 + 双授权）

- **定位**：面向嵌入式与桌面的声明式 UI 工具包，用自研 `.slint` 标记语言，编译器生成 Rust/C++ 等代码。
- **架构**：保留模式控件树；渲染后端可切换 Skia、Qt、软件渲染或 OpenGL。
- **许可证边界（重要）**：双授权——**GPLv3** 或 **商业授权**；闭源商用必须购买商业许可。这是与 better-rsui（MIT OR Apache-2.0，无商业门槛）最实质的差异之一。
- **声明式 / 热重载**：`.slint` 专用 DSL；Slint Studio 提供预览热重载。
- **布局**：响应式 flex / grid，尺寸约束与对齐内建。
- **可访问性**：基于 AccessKit。
- **体积 / 生态**：软件渲染后端占用小；商业公司背书，社区成长中。
- **better-rsui 不照抄**：不引入第四种专有标记语言；界面沿用 XML / XAML 子集，与 WPF/Web 既有经验对齐，不要求用户学一套新 DSL。

### 2.3 iced（ Elm 架构 Rust GUI ）

- **定位**：Rust 保留模式 GUI 框架，Elm 架构（`Message → update → view → subscription`）。
- **架构**：widget 树保留在运行时；渲染走 wgpu（文本/2D 可叠加 tiny-skia）。
- **声明式 / 热重载**：Rust builder API，无标记语言；无内建文件热重载。
- **布局**：flex / grid 布局系统。
- **可访问性**：AccessKit 支持进行中。
- **体积 / 生态**：中等，带 wgpu 依赖；活跃 Rust 社区。
- **与 better-rsui 的关系**：同属 Rust 桌面赛道；better-rsui 用 XML/XAML 子集把界面从 Rust 代码里剥离出来，状态通过 `{{var}}` 绑定与动作串驱动，未识别动作才落到 Rust 回调。
- **better-rsui 不照抄**：不把 Elm 的 message/update 循环作为唯一交互范式；动作串优先，Rust 回调可选。

### 2.4 Druid / Xilem（ Rust 响应式实验性框架 ）

- **定位**：Rust 实验性 GUI 框架谱系；Druid 基于 Piet 2D 渲染，Xilem 是其下一代响应式设计，计划接 Vello GPU 渲染。
- **架构**：保留/响应式；控件与状态以 Rust 代码描述。
- **声明式 / 热重载**：无标记语言；无内建热重载。
- **布局**：弹性布局。
- **可访问性**：基本缺失。
- **体积 / 生态**：小；小团队/实验性，生态尚小。
- **与 better-rsui 的关系**：同为自研 Rust 方向；better-rsui 在其上层补了声明式文档层、样式表、动作串与双后端运行时。
- **better-rsui 不照抄**：不把框架定位成纯 Rust 响应式库；文档模型是 XML/XAML，可被工具链（如拖拽编辑器）消费。

### 2.5 WPF / XAML / WinUI（ Microsoft 桌面体系 ）

- **定位**：Windows 企业级桌面 UI 体系；WPF 基于 .NET + XAML，WinUI 3 是现代 Fluent 体验的 XAML 框架。
- **架构**：保留模式 XAML 树；WPF 走 DirectX/Direct2D/3D 渲染管线；代码后置（code-behind）+ 数据绑定。
- **许可证**：Microsoft 专有，随 Windows / .NET 分发。
- **声明式 / 热重载**：XAML 声明式完备；设计器有预览，无运行时页面热替换。
- **布局**：完备的 DockPanel / Grid / StackPanel / Canvas / 自适应布局。
- **可访问性**：成熟（UIA 自动化）。
- **体积 / 生态**：框架随 .NET；自包含部署体积较大；Windows 企业生态庞大。
- **与 better-rsui 的关系**：better-rsui 的 XAML 是**文档化子集**——`Window/Page/UserControl`、`StackPanel`、`WrapPanel`、`Border`、`TextBlock`、`Button`、`TextBox`、`CheckBox`、`Slider`、`ProgressBar`、`ScrollViewer`、`Image`、`ComboBox`、`TabControl`、`Grid.Row/Column`、`{Binding}` 等；完整清单与不支持项见 `docs/XAML.md`。
- **better-rsui 不照抄的边界**：
  - 不实现 WPF 完整模板体系：`ControlTemplate`、`DataTemplate`、`Trigger`、`Storyboard`、资源字典当前不支持；加载时带行号报错，而不是静默降级。
  - 不引入 .NET 运行时与 Windows 专有依赖作为交付前提。
  - 不做 WPF 式完整数据绑定表达式（当前为 `{{var}}` 插值与 `bind` 双向绑定）。

### 2.6 Qt Widgets / QML（ 跨平台 C++ 成熟体系 ）

- **定位**：跨平台桌面/嵌入式成熟框架；Widgets 为经典 C++ 控件树，QML 为声明式 JS 式场景图。
- **架构**：保留模式；Widgets 自绘控件，QML Scene Graph 走 GPU/OpenGL。
- **许可证**：LGPLv3 / GPLv3 / 商业授权；动态链接与商用授权条款需逐条核对。
- **声明式 / 热重载**：C++ 控件代码；QML 声明式标记 + JS 脚本绑定；Qt Quick 工具链支持预览/热重载。
- **布局**：成熟布局系统 + QML 定位锚点。
- **可访问性**：成熟。
- **体积 / 生态**：框架庞大；部署可带运行时；跨平台桌面生态最成熟之一。
- **与 better-rsui 的关系**：目标场景有重叠（原生桌面应用）；better-rsui 选择 Rust + XML/XAML 子集，不引入 C++ 工具链与 JS 脚本层。
- **better-rsui 不照抄**：不做 QML 式 JS 脚本绑定层；不做 Qt 式巨型控件套件（当前节点集合为文档化的 41 类，见 `docs/XML.md`）。

### 2.7 Dear ImGui（ 纯立即模式 C++ 工具库 ）

- **定位**：游戏/工具/调试场景广泛使用的 C++ 立即模式 UI 库。
- **架构**：纯立即模式，无保留控件树；后端可插 OpenGL / DX / Metal / Vulkan / bgfx。
- **声明式 / 热重载**：C++ 代码直接绘制；无标记语言；无热重载。
- **布局**：简单顺序布局，无复杂响应式/流式排版。
- **可访问性**：无内建可访问性。
- **体积 / 生态**：代码库极小；游戏与工具生态庞大。
- **与 better-rsui 的关系**：better-rsui 的 `engine` 内核画家（`engine::painter`）在实例化矩形/描边/柔光/文本的层面与 ImGui 的绘制思路相通，但上层是声明式文档树。
- **better-rsui 不照抄**：不把交互全部压成立即模式回调；保留状态绑定、样式表与页面注册。

### 2.8 Flutter Desktop（ Dart 声明式跨端框架 ）

- **定位**：Google 跨端框架，移动端为主，桌面端为支持目标；Dart 声明式 widget 树。
- **架构**：widget 树 → element 树 → 渲染对象；渲染走 Impeller / Skia。
- **许可证**：BSD-3-Clause。
- **声明式 / 热重载**：Dart widget 组合即声明；热重载是核心开发体验（桌面端支持程度低于移动端）。
- **布局**：完备响应式布局（Flex/Row/Column/Stack/Grid/流式）。
- **可访问性**：成熟语义层。
- **体积 / 生态**：引擎快照较重，安装包偏大；跨端生态庞大。
- **与 better-rsui 的关系**：better-rsui 不引入 Dart 运行时与引擎快照；交付物是 Rust 原生可执行文件，无 Chromium / Node / WebView 依赖。
- **better-rsui 不照抄**：不做 Flutter 式每帧全量 widget 重建；不追求移动/Web/桌面一套渲染栈。

### 2.9 Avalonia（ .NET 跨平台 XAML ）

- **定位**：.NET 跨平台 XAML 框架，渲染走 Skia，目标对齐 WPF 体验。
- **架构**：保留模式 XAML 树 + 代码后置；Skia 渲染。
- **许可证**：MIT。
- **声明式 / 热重载**：XAML 声明式；设计器预览，无运行时热替换。
- **布局**：类 WPF 布局系统。
- **可访问性**：中等，UIA 支持。
- **体积 / 生态**：中等，带 Skia；.NET 跨平台社区成长中。
- **与 better-rsui 的关系**：XAML 子集思路相近；better-rsui 走 Rust 原生交付，不依赖 .NET 运行时。
- **better-rsui 不照抄**：不照搬 Avalonia/WPF 的控件完备度承诺；当前以文档化子集为界，缺什么在 `docs/XML.md` / `docs/XAML.md` 如实标注。

---

## 3. better-rsui 的差异化定位

1. **XML / XAML 子集声明式**：界面用 XML（或 WPF 风格 XAML 子集）描述，样式用选择器表，行为用动作串；只有未被识别的动作才需要写 Rust。41 类节点开箱即用（清单见 `docs/XML.md`）。
2. **双后端运行时**：
   - `native`（默认）：建在 egui / eframe 0.38 + wgpu 之上，复用成熟的输入、文本排版与平台集成；
   - `engine`（实验性，`engine` feature）：并行自研原生内核——手写 Win32 窗口与消息泵、wgpu 30 surface（raw-window-handle）、自研实例化 2D 画家（圆角矩形 / 环形描边 / 柔光径向 SDF）、GDI 字形图集；**不经过 egui / eframe / winit**。
3. **声明式状态与动作**：`{{var}}` 插值、`bind` 双向绑定、`on_click` 动作串（`increment:count`、`set:tab=0`、`theme:dark`、`nav:home`、`bg:next` …），动作可在模板行内插值。
4. **native 后端补齐的 egui 没有的能力**（详见 `docs/EGUI-VS-BETTER-RSUI.md`）：动态背景全家桶（渐变/位图/SVG/视频循环/自定义渲染器/桌面壁纸实时虚化）、插件席位与自动排开、页面形状缓存、自动高对比文字描边、11 种转场、响应式缩放、原生对话框/文件选择/通知/剪贴板（后台线程非阻塞）、深浅色主题与透明玻璃窗。
5. **单文件交付**：`better-rsui bundle` 把 XML AOT 编译进二进制（`codegen` 生成纯 Rust 源码），运行时不再解析 XML；产物为原生可执行文件。
6. **许可无商业门槛**：MIT OR Apache-2.0，不像 Slint/Qt 那样对闭源商用另收授权费。

### 自有实测数字（仅引用本仓库既有实测）

| 指标 | 数值 | 来源 |
| --- | --- | --- |
| XML 解析（1502 节点，release，含样式表折叠与语义校验） | 34.75 ms/文档（200 文档 6.95 s） | `docs/BENCHMARKS.md` |
| Linux release 单文件（CLI + 运行时 + wgpu + 图像解码） | 15.0 MB | `docs/BENCHMARKS.md` |
| engine 内核帧率（1180×784，关垂直同步） | 约 640 fps；约 1.0–1.2 ms CPU/帧 | `README.md` / `CHANGELOG.md` |
| engine 六页 1700×900，UI 阶段 | 0.14–0.26 ms（对比旧 showcase 0.35–0.80 ms） | `CHANGELOG.md` |
| engine 整进程 CPU/帧（DX12） | 3.5–4.5 ms（对比旧 showcase 8.5–9.4 ms） | `CHANGELOG.md` |
| engine 内核编译产物体积 | **待 WS13/WS14 实测填入** | — |
| 与 egui/iced/Slint/Qt 等的同屏基准对比 | **待 WS13/WS14 实测填入**；本文不给出未核实的跨框架跑分 | — |

---

## 4. 不照抄的边界（明确声明）

- **不做第四种专有 DSL**：不引入 Slint 式 `.slint` 专用标记；界面只走 XML / XAML 子集。
- **不做 Dart 运行时与引擎快照**：不复制 Flutter 的全量 widget 重建与跨端引擎方案。
- **不做 JS 脚本绑定层**：不引入 QML 式 JS 表达式/脚本作为行为层。
- **不承诺 WPF 模板完备度**：`ControlTemplate` / `DataTemplate` / `Trigger` / `Storyboard` / 资源字典不在当前子集内；遇到即带行号报错，不静默降级。
- **不回到纯立即模式**：保留声明式文档模型、加载期样式编译与页面注册表；不做 ImGui 式逐帧手写回调。
- **engine 内核平台范围**：当前 `engine` 模块仅在 Windows 编译（`#[cfg(all(windows, feature = "engine"))]`）；macOS / Linux 仍走 `native` 后端，跨平台内核移植**未完成**。
- **可访问性缺口**：尚未接入 AccessKit，无 XML 语义角色/ Tab 顺序映射；这是已知未完成项，不做「已支持无障碍」的表述。
- **不编造性能对比**：跨框架基准成绩以 WS13/WS14 实测为准；在此之前竞品性能只做定性描述。
- **未迁移到 engine 内核的 native 能力**（截至 0.2.0-nt）：位图/SVG/视频/桌面虚化背景、浮动插件席位、页面缓存、系统事件、动态页面热替换等仍在 `native` 运行时；engine 层仅迁移了多页面注册、导航转场、深浅色主题、三套程序化动画背景、自动高对比描边、淡出 toast 与 overlay 插件绘制钩子。

---

## 5. 参考与核对方式

- 框架许可证与功能描述以各框架官方仓库/文档为准；本表为 2026-12 时点的工程对照，后续随 WS13/WS14 基准与引擎迁移更新。
- 本仓库内交叉核对：
  - `docs/XML.md` — 节点与属性权威参考
  - `docs/XAML.md` — XAML 子集映射与限制
  - `docs/ARCHITECTURE.md` — 模块与数据流
  - `docs/EGUI-VS-BETTER-RSUI.md` — 与 egui 的逐项能力对比
  - `docs/BENCHMARKS.md` / `docs/COMPARISON.md` — 性能数字与复现方式
  - `docs/ENGINE_API.md` — 自研引擎公开 API 参考
