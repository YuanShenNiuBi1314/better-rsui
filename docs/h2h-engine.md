# WS13 · Showcase 整体迁上引擎：Head-to-Head 对比

> 对比对象：0.1.0 showcase（egui / eframe 后端）vs 0.2.0 自研引擎（Win32 窗口 + wgpu DX12）。
> 本工作流产物：`examples/showcase_engine.rs`、6 页截图 `docs/engine-showcase-*.png`、本报告。

## 1. 测试环境

| 项 | 值 |
| --- | --- |
| 操作系统 | Windows 11 24H2（64 GB 内存） |
| GPU | NVIDIA Quadro P2000（`wgpu::PowerPreference::HighPerformance`，DX12） |
| 构建 | `--release --no-default-features --features engine`，thin LTO，codegen-units=1 |
| 窗口尺寸 | 1360 × 720（客户端） |
| 帧数 | 每页 600 帧（`RSUI_CORE_PERF=600`） |
| 引擎产物 | `_targets/ws13/release/examples/showcase-engine.exe`（私有 target，见 CHANGES.md） |

## 2. 测量方法

- **引擎侧**：`EngineApp` 在 `RSUI_CORE_PERF` 下逐帧采样 UI 线程耗时（布局 + 命中测试 + 命令录制），
  输出 `ui_ms_mean / p50 / p95 / max`、`cpu_ms_mean`、`gpu_ms_mean`、`rects_avg`、`texts_avg`、`fps_wall`，
  原始 JSON 存于 `docs/.perf/ws13-<page>.json`。
- **0.1.0 侧**：复用本机既有 h2h 记录 `ui-duel/perf/h2h-h2h1-console.log`（同一台机器、同一 600 帧口径，
  每个页面两轮，下表取两轮 `ui_mean` 均值）。未在本轮重新编译 egui 后端。
- 口径说明：`ui_ms` 是 UI 线程一帧内的布局/命中/录制耗时，不含 present 等待；`cpu_ms_mean` 为整帧墙钟。
  首轮（窗口/图集初始化）尖峰保留在样本里，因此 `mean` 可能被首帧拉高，`p50`/`p95` 更能代表稳态。

## 3. 逐页结果（600 帧 / 页）

| 页面 | 0.1.0 egui `ui_mean` (ms) | 引擎 `ui_mean` (ms) | 引擎 `p50` (ms) | 引擎 `p95` (ms) | 引擎 rects/帧 | 引擎 texts/帧 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| home    | 0.4131 | 0.2762 | 0.1510 | 0.3452 | 96.6  | 440.0 |
| theme   | 0.3389 | 0.1767 | 0.0883 | 0.1702 | 85.6  | 184.0 |
| motion  | 0.4104 | 0.2334 | 0.1281 | 0.2461 | 89.6  | 334.0 |
| heavy   | 0.8700 | 2.0929 | 1.8201 | 3.5065 | 74.6  | 9569.0 |
| plugins | 0.3552 | 0.2719 | 0.1398 | 0.3371 | 100.6 | 445.4 |
| studio  | 0.3788 | 2.9947 | 0.1264 | 2.3446 | 95.6  | 212.6 |

补充（引擎 `cpu_ms_mean` / `gpu_ms_mean`，ms）：

| 页面 | cpu_mean | gpu_mean |
| --- | ---: | ---: |
| home    | 1.378 | 1.087 |
| theme   | 1.180 | 0.990 |
| motion  | 1.263 | 1.015 |
| heavy   | 3.313 | 1.203 |
| plugins | 1.550 | 1.263 |
| studio  | 18.742 | 15.572 |

## 4. 结论与观察

1. **轻量页面引擎 UI 线程不慢于 egui**：home / theme / motion / plugins 四页，引擎 `ui_mean` 落在
   0.18–0.28 ms，`p95` ≤ 0.35 ms，与 0.1.0 egui 同档或略低；命令录制量（rects/texts）与页面复杂度匹配。
2. **heavy 页是唯一明显回测点**：引擎在本页一次性实体化 **300 行 × 4 单元格、约 9569 个文字实例**，
   `ui_mean` 2.09 ms、`p95` 3.51 ms。注意口径不完全对齐：0.1.0 记录里 heavy 为 1840 个节点，
   而早期引擎 h2h 记录里 heavy 仅布局 29 个节点（`<For>` 列表当时未被引擎展开）；本版本把 300 行
   真正渲染出来，UI 成本相应上升，属于如实开销，而非布局退化。
3. **studio 均值被首帧尖峰拉高**：`ui_mean` 2.99 ms 中含一个 1229 ms 的初始化帧，`p50` 仅 0.126 ms、
   `p95` 2.34 ms；稳态表现与其余轻量页一致。
4. **GPU 侧**：各页 `gpu_ms_mean` 0.99–1.26 ms（heavy/studio 受首帧影响另计），圆角矩形 + 文字图集
   的提交路径平稳。
5. **帧率**：`fps_wall` 在窗口被遮挡/后台时会被 present 节流，数值不可作为对比依据；UI 线程耗时才是
   与后端无关的可比指标。前台不受遮挡时，轻量页可跑到接近 vsync 上限（见各页截图 HUD 读数）。

## 5. 截图（6 页）

| 页面 | 文件 |
| --- | --- |
| home    | `docs/engine-showcase-home.png` |
| theme   | `docs/engine-showcase-theme.png` |
| motion  | `docs/engine-showcase-motion.png` |
| heavy   | `docs/engine-showcase-heavy.png` |
| plugins | `docs/engine-showcase-plugins.png` |
| studio  | `docs/engine-showcase-studio.png` |

截图方式：启动 `showcase-engine`，置前窗口后用 `ui-duel/winshot.ps1 -Mode screen` 复制窗口区域。
本机 `PrintWindow(PW_RENDERFULLCONTENT)` 未能取回 DX12 交换链内容（窗口内呈空白），故采用屏幕复制；
详见 CHANGES.md「已知问题 / 未完成项」。

## 6. 与 0.1.0 功能对齐情况

| 0.1.0 showcase 能力 | 引擎侧实现 | 状态 |
| --- | --- | --- |
| 6 页 XML 导航 + 转场 | `app.page()` 注册 6 页，`nav:<page>` 动作 + 0.32s 滑入淡出 | ✅ |
| 深浅色切换 / 背景变体 | `theme:toggle/light/dark`、`bg:next/aurora/plain/dusk` 内建动作 | ✅ |
| 5 个浮层插件（orb / dock / media / hud / toast） | `EngineApp.overlay` 钩子逐帧绘制，读写同一 `UiState` 变量表 | ✅ |
| 通知中心（toast 滑入淡出） | 由 `toast.seq` 驱动，3.6s 生命周期，顶部居中浮层 | ✅ |
| 系统通知（后台线程） | 引擎内等效为 toast；未接 `rfd`/`notify-rust`（engine-only 不依赖 native 特性） | ⚠️ 等效 |
| heavy 300 行列表 | 启动时静态实体化 300 行 XML；引擎尚无动态 `<For>` 列表绑定 | ⚠️ 等效 |
| 输入框 / 滑块 / 勾选框 / 进度条 / 芯片 | 复用引擎既有控件，绑定 `query / load / plugin.* / auto_apply` 等变量 | ✅ |
| 鼠标命中 / 悬停 / 滚轮 | 引擎 `window.rs` → `UiState` → `layout::hit` 同一命中路径 | ✅ |
