# better-rsui 自研引擎（`engine`）API 参考

> 版本：`better-rsui 0.2.0-nt`　日期：2026-12-20
> 适用范围：`src/engine/` 下并行自研原生内核（Win32 窗口 + wgpu 30 surface + 自研实例化 2D 画家 + GDI 字形图集）。
> 本文只写代码里真实存在的公开项；性能数字来自本仓库既有实测，未跑出的指标标注「待 WS13/WS14 实测填入」。

## 1. 概述与启用方式

- **Feature gate**：`engine`。在 `Cargo.toml` 中 `engine = ["dep:wgpu"]`；库侧模块由 `#[cfg(all(windows, feature = "engine"))]` 门控。
- **平台**：当前内核仅在 **Windows** 编译运行；macOS / Linux 仍走 `native`（egui/eframe）后端，跨平台内核移植未完成（见第 10 节）。
- **依赖边界**：engine 内核**不经过 egui / eframe / winit**；窗口与消息泵为手写 Win32，GPU 走 wgpu 30 + `raw-window-handle`，文本走 GDI 字形图集。
- **入口类型**：`better_rsui::engine::app::EngineApp` —— 持有窗口、GPU、画家、页面注册表、转场、主题与背景，页面用 XML 描述。

### 1.1 最小嵌入示例

```rust,no_run
use better_rsui::engine::app::EngineApp;

fn main() {
    let Some(mut app) = EngineApp::new("我的内核应用", 1180, 784) else {
        eprintln!("engine: failed to create window/GPU");
        return;
    };

    app.page("home", r#"
        <Ui title="Home">
            <Card>
                <Column spacing="12">
                    <Text font_size="26" strong="true">Count: {{count}}</Text>
                    <Button on_click="increment:count">Increment</Button>
                    <Button on_click="nav:theme">Go to theme page</Button>
                </Column>
            </Card>
        </Ui>"#)
        .expect("home page");

    app.page("theme", r#"
        <Ui title="Theme">
            <Card><Column spacing="12">
                <Text>主题页</Text>
                <Button on_click="theme:toggle">Toggle theme</Button>
                <Button on_click="bg:next">Next background</Button>
                <Button on_click="nav:home">Back home</Button>
            </Column></Card>
        </Ui>"#)
        .expect("theme page");

    let stats = app.run();
    println!("frames={} cpu_ms={:.3} clicks={}",
        stats.frames, stats.avg_cpu_frame_ms, stats.clicks);
}
```

### 1.2 内置演示二进制 `rsui-core`

`examples/core_demo.rs` 注册六个内嵌页面（home / theme / motion / heavy / plugins / studio）并运行引擎循环：

```powershell
$env:CARGO_TARGET_DIR='<shared-target>'
& 'C:\Users\zhang\.cargo\bin\cargo.exe' run --release --no-default-features --features engine --bin rsui-core
```

> 按工作流纪律，除截图/验收工作流外不要启动可见窗口；自动退出可用 `RSUI_CORE_DEMO_MS=<毫秒>`。

## 2. 模块地图

| 模块 | 路径 | 职责 |
| --- | --- | --- |
| `engine::app` | `src/engine/app.rs` | `EngineApp` 宿主：窗口/GPU/画家持有、页面注册表、导航转场、主题、背景、toast、overlay 钩子、帧统计与 perf JSON |
| `engine::bg` | `src/engine/bg.rs` | 三套程序化动画背景（aurora / plain / dusk）、清屏色与感知亮度 |
| `engine::gpu` | `src/engine/gpu.rs` | wgpu 实例 / surface / adapter / device / queue 建立、resize、帧获取；极简 `block_on` 执行器 |
| `engine::layout` | `src/engine/layout.rs` | 声明式布局与绘制分发、`{{var}}` 绑定、动作串分发、`UiState`、配色板 |
| `engine::painter` | `src/engine/painter.rs` | 绘制列表记录器：实例化矩形/描边/柔光/文本，持久实例缓冲，图集同步，pass 编码与提交 |
| `engine::text` | `src/engine/text.rs` | GDI 字形图集：按 `(char, px, bold)` 缓存，CPU 阴影副本 + wgpu 纹理 |
| `engine::window` | `src/engine/window.rs` | 裸 Win32 窗口 + 消息泵；DPI 感知；事件队列 |

## 3. `EngineApp`（`engine::app`）

### 3.1 构造与信息

| 签名 | 说明 |
| --- | --- |
| `EngineApp::new(title: &str, width: u32, height: u32) -> Option<Self>` | 创建窗口、GPU surface 与画家；任一失败返回 `None`。客户端尺寸逻辑像素 = 物理像素。 |
| `adapter_info(&self) -> String` | 后端 / 适配器名 / present 模式，形如 `backend=Dx12 adapter=... present=AutoVsync`。 |

### 3.2 页面注册

| 签名 | 说明 |
| --- | --- |
| `page(&mut self, name: &str, xml: &str) -> Result<(), String>` | 从 XML 文本注册页面；第一个注册的页面成为当前页。解析失败返回 `Err`（带错误字符串）。 |
| `page_file(&mut self, name: &str, path: &str) -> Result<(), String>` | 从磁盘文件注册页面，启动时解析。 |
| `add_document(&mut self, name: &str, document: Document)` | 注册一个已解析好的 `Document`（重复注册同名会覆盖但不重复进顺序表）。 |
| `show(&mut self, name: &str)` | 立即切换页面（**无转场**）；未注册的名字被忽略。 |
| `current_page(&self) -> &str` | 当前显示页面名。 |
| `page_names(&self) -> &[String]` | 全部已注册页面，按注册顺序。 |

### 3.3 导航与运行

| 签名 | 说明 |
| --- | --- |
| `navigate(&mut self, name: &str)` | 带滑动 + 淡入转场切换页面；转场时长 0.32 s， outgoing 状态快照在转场开始时克隆一次。 |
| `run(mut self) -> EngineStats` | 进入事件循环，直到窗口关闭或 `RSUI_CORE_DEMO_MS` 到期；返回逐帧累计统计。 |

### 3.3 公开字段

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `state` | `UiState` | 引擎循环持有的可变 UI 状态（可在运行前读写，如 `app.state.dark = false`）。 |
| `overlay` | `Option<OverlayFn>` | 每帧在页面之后、toast 之前调用的自定义绘制钩子（插件/浮层）。 |

### 3.4 `OverlayFn` 钩子签名

```rust
pub type OverlayFn = Box<dyn FnMut(&mut Painter, &mut UiState, f32, f32, f32)>;
//                                          画家        状态        宽      高      时间(秒)
```

### 3.5 `EngineStats` 统计字段

`run()` 返回的逐帧均值与计数（均为 `pub`）：

| 字段 | 类型 | 含义 |
| --- | --- | --- |
| `frames` | `u32` | 累计帧数 |
| `elapsed_ms` | `u128` | 循环经过的毫秒数 |
| `avg_cpu_frame_ms` | `f64` | 整帧 CPU 均值（含 UI 记录 + 上传/编码/提交） |
| `avg_present_ms` | `f64` | present 耗时均值 |
| `avg_ui_ms` | `f64` | 记录帧（布局 + 绘制列表）阶段均值 |
| `avg_gpu_ms` | `f64` | 实例缓冲上传、编码与提交阶段均值 |
| `avg_rects` / `avg_texts` | `f64` | 每帧矩形 / 字形实例数均值 |
| `avg_atlas_ms` | `f64` | 图集同步阶段均值（`avg_gpu_ms` 细分） |
| `avg_write_ms` | `f64` | 实例缓冲写入阶段均值 |
| `avg_pass_ms` | `f64` | pass 编码阶段均值 |
| `avg_submit_ms` | `f64` | 队列提交阶段均值 |
| `avg_pump_ms` | `f64` | 排空 Win32 消息队列均值（vsync 等待在此显现） |
| `avg_acquire_ms` | `f64` | 获取下一帧交换链图像均值 |
| `hovers` / `clicks` | `u32` | 悬停 / 点击累计计数 |
| `transitions` | `u32` | 转场次数累计 |
| `navigations` | `u32` | 导航次数累计 |

## 4. `UiState`（`engine::layout`）

引擎循环持有的可变状态（可按帧廉价克隆）：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `vars` | `HashMap<String, String>` | 绑定变量；`{{key}}` 从这里插值，输入控件回写这里。 |
| `mouse` | `(f32, f32)` | 鼠标物理像素坐标；初始 `(-1.0, -1.0)`。 |
| `pressed` | `bool` | 本帧鼠标按下且尚未被控件消费。 |
| `wheel` | `f32` | 本帧滚轮增量；每帧结束清零。 |
| `toast` | `Option<String>` |  transient toast 消息。 |
| `toast_until` | `f32` | toast 消失的动画时钟时刻（秒）。 |
| `nav` | `Option<String>` | `nav:<name>` 动作请求的目标页，由宿主消费。 |
| `time` | `f32` | 应用启动以来秒数（动画时钟）。 |
| `dark` | `bool` | 深浅色模式；`theme:toggle` 翻转，`theme:light/dark` 直设。 |
| `auto_contrast` | `bool` | 自动反色细描边，默认开启。 |
| `bg_variant` | `u8` | 背景变体：`0` aurora、`1` plain、`2` dusk；`bg:next` 循环。 |
| `hovers` / `clicks` / `transitions` | `u32` | 计数累计。 |

### 4.1 布局与分发函数

| 签名 | 说明 |
| --- | --- |
| `render(painter: &mut Painter, state: &mut UiState, node: &Node, x: f32, y: f32, width: f32) -> f32` | 布局并绘制 `node`，返回底部 y 坐标。 |
| `overlay(painter: &mut Painter, state: &mut UiState, width: f32, height: f32)` | 绘制 transient 浮层（toast），临近结束淡出。 |
| `fire(state: &mut UiState, action: &str)` | 应用一条声明式动作串。 |
| `node_count(node: &Node) -> usize` | 子树节点计数（诊断 / perf 报告）。 |
| `color(spec: &str) -> Option<[f32; 4]>` | 命名色与 `#rrggbb[aa]` 解析；命名色跟随当前深浅主题，十六进制字面量保持字面。 |

### 4.2 支持的节点子集（`render` 分发）

容器：`Window` / `Page` / `Viewport` / `Column` / `Scroll` / `Row` / `Card` / `Grid` / `Separator` / `Spacer`。
控件：`Text` / `Hyperlink` / `Button` / `Chip` / `Slider` / `Progress` / `TextInput` / `TextArea` / `Checkbox`。

> 这是 engine 内核当前迁移的子集；`native` 运行时的完整 41 类节点清单见 `docs/XML.md`。

### 4.3 动作串（`fire` 支持的动词）

| 动作 | 行为 |
| --- | --- |
| `increment:<key>` | 变量按整数 +1（缺失按 0 起算）。 |
| `set:<key>=<value>` | 写变量。 |
| `toast:<title>\|<body>` | 弹 toast（取 `|` 后正文；无 `|` 时整串为消息）。 |
| `nav:<name>` | 请求导航到 `name` 页；宿主在帧首消费。 |
| `theme:toggle` / `theme:light` / `theme:dark` | 翻转 / 直设深浅色。 |
| `bg:next` / `bg:aurora` / `bg:plain` / `bg:dusk` | 循环 / 直设背景变体；切换后附 toast。 |
| `plugin:<...>` | 占位钩子：当前记录一条 toast（插件席位尚未迁移到内核，见第 10 节）。 |

未识别动词被忽略；`fire` 每调用一次 `clicks` 计数 +1。

## 5. 背景（`engine::bg`）

三套程序化变体，由 `bg:next` 循环：

| 变体 | `bg_variant` | 描述 |
| --- | --- | --- |
| `aurora` | 0 | 深渐变上漂移的柔光团（深浅色自适应）。 |
| `plain` | 1 | 纯色主题色。 |
| `dusk` | 2 | 暖色双色调柔光。 |

| 签名 | 说明 |
| --- | --- |
| `clear_color(variant: u8, dark: bool) -> [f64; 4]` | 变体对应的 wgpu 清屏色。 |
| `base_luma(variant: u8, dark: bool) -> f32` | 背景感知亮度（0..1），供自动描边取反色。 |
| `draw(painter: &mut Painter, variant: u8, dark: bool, width: f32, height: f32, time: f32)` | 按动画时钟 `time`（秒）绘制全屏背景。 |

## 6. GPU（`engine::gpu`）

### 6.1 `Gpu` 公开字段

| 字段 | 类型 |
| --- | --- |
| `surface` | `wgpu::Surface<'static>` |
| `adapter` | `wgpu::Adapter` |
| `device` | `wgpu::Device` |
| `queue` | `wgpu::Queue` |
| `config` | `wgpu::SurfaceConfiguration` |

### 6.2 方法

| 签名 | 说明 |
| --- | --- |
| `Gpu::new(hwnd: isize, hinstance: isize, width: u32, height: u32) -> Result<Self, String>` | 为 `hwnd` 建 surface，请求高性能适配器。Windows 优先尝试 DX12，失败回退 wgpu 主后端集。 |
| `resize(&mut self, width: u32, height: u32)` | 客户端尺寸变化后重配交换链（0 尺寸跳过）。 |
| `acquire(&mut self) -> Option<wgpu::SurfaceTexture>` | 获取下一帧图像；Outdated/Lost 时先重配再取；Timeout/Occluded/Validation 返回 `None`。 |
| `block_on<F: Future>(future: F) -> F::Output` | 极简执行器：wgpu 原生 future 无需异步运行时即可 resolved。 |

后端选择由环境变量 `RSUI_ENGINE_BACKEND=dx12|vulkan|gl` 固定（基准测试用）；不设时 Windows 走 `DX12 → PRIMARY`，其他平台走 `PRIMARY`。

## 7. 窗口（`engine::window`）

### 7.1 类型

| 类型 / 别名 | 说明 |
| --- | --- |
| `Hwnd = *mut c_void` | 原生窗口句柄别名。 |
| `Window` | 经典重叠 Win32 窗口，自定义客户区。 |
| `WEvent` | 输入 / 生命周期事件枚举。 |

### 7.2 `WEvent` 变体

```rust
pub enum WEvent {
    Resize(u32, u32),
    MouseMove(f32, f32),
    MouseDown(f32, f32),
    MouseUp(f32, f32),
    Wheel(f32),
    Key(u32),
    Char(char),
}
```

### 7.3 `Window` 公开字段与方法

| 成员 | 说明 |
| --- | --- |
| `hwnd: Hwnd` | 原生句柄。 |
| `instance: *mut c_void` | 模块实例句柄。 |
| `width: u32` / `height: u32` | 客户区尺寸（物理像素）。 |
| `Window::new(title, width, height) -> Option<Self>` | 创建并显示窗口；DPI 感知（PER_MONITOR_AWARE_V2）。 |
| `pump(&mut self) -> (Vec<WEvent>, bool)` | 排空挂起消息；窗口关闭后返回 `alive = false`。 |

> 鼠标捕获仅在物理按键按住时抓取（自动化投递的消息不会劫持真实光标）。

## 8. 画家（`engine::painter`）

### 8.1 帧流程

每帧：`begin(queue, w, h)` → 发出矩形/描边/柔光/文本 → `finish(device, queue, view, clear)`。实例缓冲跨帧复用，仅在容量不足时扩容。

### 8.2 绘制方法

| 签名 | 说明 |
| --- | --- |
| `Painter::new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self` | 建管线、全局缓冲、图集与绑定组。 |
| `begin(&mut self, queue: &wgpu::Queue, width: f32, height: f32)` | 开始一帧：清绘制列表，尺寸变化时写全局 uniform。 |
| `rect(&mut self, x, y, width, height, radius: f32, color: [f32; 4])` | 填充圆角矩形（`radius` px）；零尺寸 / 零透明度丢弃。 |
| `glow(&mut self, cx, cy, radius: f32, color: [f32; 4])` | 径向柔光，边缘平滑衰减到透明。 |
| `reserve(&mut self) -> usize` | 预留一个矩形槽位（卡片高度要等子节点排完才知道）。 |
| `fill_reserved(&mut self, slot: usize, x, y, width, height, radius: f32, color: [f32; 4])` | 回填/替换预留槽位。 |
| `stroke(&mut self, x, y, width, height, radius: f32, border: f32, color: [f32; 4])` | 描边圆角矩形（`border` px）。 |
| `text_width(&mut self, text: &str, px: u32, bold: bool) -> f32` | 文本宽度（缺失字形按需光栅化；px 钳制 6..160）。 |
| `text(&mut self, x, y, text: &str, px: u32, bold: bool, color: [f32; 4])` | 推一行字形四边形；`outline` 启用时 GPU 合成反色细描边。 |
| `finish(&mut self, device, queue, view: &wgpu::TextureView, clear: [f64; 4])` | 图集同步、缓冲上传、pass 编码与提交。 |
| `last_counts(&self) -> (usize, usize)` | 上一帧矩形 / 文本实例数。 |

### 8.3 公开字段

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `outline` | `Option<[f32; 4]>` | 每个字形背后的细描边色（自动高对比）；`None` 关闭。 |
| `alpha` | `f32` | 本帧所有图元的全局 alpha 倍率。 |
| `write_secs` / `pass_secs` / `submit_secs` | `f64` | `finish` 各阶段累计秒数（诊断）。 |
| `atlas_syncs` | `u32` | 图集同步次数累计。 |
| `atlas_secs` | `f64` | 图集同步累计秒数。 |
| `atlas` | `GlyphAtlas` | 字形图集实例。 |

## 9. 字形图集（`engine::text`）

| 成员 | 说明 |
| --- | --- |
| `ATLAS_SIZE: u32 = 1024` | 图集边长（texels），单通道 R8Unorm 风格缓存。 |
| `Glyph { x, y, width, height: u32, advance: f32 }` | 图集内位置、单元格尺寸与笔锋前进宽度。 |
| `GlyphAtlas::new(device: &wgpu::Device) -> Self` | 建 GDI DC、位图、CPU 阴影副本与 wgpu 纹理/视图/采样器。 |
| `glyph(&mut self, character: char, px: u32, bold: bool) -> Option<Glyph>` | 取字形；缺失则光栅化并缓存。 |
| `measure(&self, text: &str, px: u32, bold: bool) -> f32` | 测量文本宽度（不改动缓存）。 |
| `sync(&mut self, queue: &wgpu::Queue)` | 把脏的 CPU 阴影副本上传到 wgpu 纹理。 |
| `pixels: Vec<u8>` / `texture` / `view` / `sampler` / `dirty: bool` | 图集公开状态。 |

缓存键为打包整数 `(char, px, bold)`，配快速整数哈希；热路径每字形每帧一次探测。

## 10. 环境变量总表

| 变量 | 作用 | 适用模块 |
| --- | --- | --- |
| `RSUI_CORE_DEMO_MS=<ms>` | 启动 N 毫秒后自动退出并打印帧统计。 | `app` / `core_demo` |
| `RSUI_CORE_NOVSYNC=1` | 使用非 vsync present 模式（帧率测试）。 | `app` → `gpu` |
| `RSUI_CORE_PERF=<frames>` | 跑恰好 N 帧，写 `rsui-engine-perf.json`（ui/cpu/gpu 的 mean/p50/p95/max、阶段细分、矩形/文本计数、样本序列）后退出。 | `app` |
| `RSUI_CORE_LOG_DIR=<dir>` | perf JSON 输出目录；默认当前目录。 | `app` |
| `RSUI_CORE_SIZE=<w>x<h>` | 覆盖默认 1180×784 客户端尺寸。 | `core_demo` |
| `RSUI_CORE_DEMO_XML=<path>` | 额外加载一个页面文件并优先显示。 | `core_demo` |
| `RSUI_CORE_PAGE=<name>` | 启动进入指定页（home/theme/motion/heavy/plugins/studio）。 | `core_demo` |
| `RSUI_CORE_LIGHT=1` | 以浅色模式启动。 | `core_demo` |
| `RSUI_ENGINE_BACKEND=dx12\|vulkan\|gl` | 固定 wgpu 后端（基准测试用）。 | `gpu` |
| `RSUI_ENGINE_DEBUG` | 设置后打印 DPI 上下文调用结果等调试信息。 | `window` |

## 11. 性能数据口径

本文引用的 better-rsui 自身实测，来源如下（未在本副本跑出的指标不写入）：

| 指标 | 数值 | 来源 |
| --- | --- | --- |
| XML 解析（1502 节点，release，含样式表折叠与语义校验） | 34.75 ms/文档 | `docs/BENCHMARKS.md` |
| Linux release 单文件（CLI + 运行时 + wgpu + 图像解码） | 15.0 MB | `docs/BENCHMARKS.md` |
| engine 帧率（1180×784，关垂直同步） | 约 640 fps；约 1.0–1.2 ms CPU/帧 | `README.md` / `CHANGELOG.md` |
| engine 六页 1700×900，UI 阶段 | 0.14–0.26 ms（对比旧 showcase 0.35–0.80 ms） | `CHANGELOG.md` |
| engine 整进程 CPU/帧（DX12） | 3.5–4.5 ms（对比旧 showcase 8.5–9.4 ms） | `CHANGELOG.md` |
| engine 内核编译产物体积 | **待 WS13/WS14 实测填入** | — |
| 引擎相对 egui/iced/Slint/Qt 等同屏基准 | **待 WS13/WS14 实测填入** | — |

## 12. 未迁移能力与已知限制（截至 0.2.0-nt）

下列 `native` 运行时能力**尚未迁移**到 engine 内核；在 engine 上使用属于未完成项：

- 位图 / SVG / 视频 / 桌面壁纸虚化背景；
- 浮动插件席位与多插件自动排开；
- 页面形状缓存（重页面帧 CPU 优化）；
- 系统事件镜像（尺寸/焦点/最大化/关闭/缩放）；
- 动态页面热替换与目录扫描；
- 完整 41 类节点（当前为第 4.2 节列出的子集）；
- 可访问性（AccessKit 语义树、Tab 顺序）尚未接入。

其他限制：

- engine 模块仅 Windows 编译；跨平台内核移植未完成。
- 文本为单行/贪心字符换行（支持 CJK 与混排），无富文本/划选复制。
- 无绝对定位、无真 Modal 拦截底层输入（与 `native` 后端现状一致）。
- 动作串未识别的动词当前仅忽略，不产生报错提示。

## 13. 验证命令

```powershell
cd <ws16-docs-release>
$env:CARGO_TARGET_DIR='<shared-target>'
& 'C:\Users\zhang\.cargo\bin\cargo.exe' build --release --no-default-features --features engine --bin rsui-core
& 'C:\Users\zhang\.cargo\bin\cargo.exe' test  --release --lib     --no-default-features --features engine
```

> 按工作流纪律：不启动可见窗口程序；perf 采集用 `RSUI_CORE_PERF` 离屏跑指定帧数，不做交互式点击。
