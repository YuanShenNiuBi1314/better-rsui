# egui 与 better-rsui：能力对比、覆盖清单与优化点

日期：2026-12-11　版本：`better-rsui 0.1.0-nt`　对照：`egui / eframe 0.38.0`

这份文档只写代码里真实存在的东西。每个“有”都能在 `src/` 找到实现、在 `examples/` 找到示例；每个“没有”都单列，不混进已完成项。

## 一、结论先说

1. **egui 有的核心控件，现在基本都有对应的 XML 节点**：37 个节点类型（35 个可渲染 + 2 个样式表元素），覆盖按钮、输入、滑块、拖拽数值、下拉、标签页、菜单栏、对话框、单/多选、折叠、链接、进度、加载、颜色、图片、滚动、栅格。
2. **egui 天生没有的三件事，这一轮补上了**：Electron 式**插件动态注册席位**（`<Slot>` / `<Custom>`）、WPF 式**系统对话框与文件选择**（`rfd`）、**通知栏通知**（`notify-rust`），外加 **窗口生命周期事件**（尺寸/焦点/最小化/最大化/关闭/缩放）。
3. **仍然不是 egui 的替代品，更不是 WPF 的替代品**。差的是数据模板（`<For>`/`DataTemplate`）、Dock/停靠布局、样式伪类与继承、表格与虚拟化列表、可访问性。这些在第六节按优先级排了。

一句话定位：**用 XML/XAML 写原生 wgpu 桌面界面，改 UI 不重启，产物是单文件绿色版；需要 Rust 时才写 Rust。**

## 二、这一轮真正补上的四件事

### 1. 插件席位：像 Electron 那样动态注册

```xml
<Slot name="kpi-1" fallback="true">
  <Text>没有插件时显示这段 XML</Text>
</Slot>
<Custom widget="gauge" bind="load" height="170" />
```

```rust
struct KpiPlugin;
impl Plugin for KpiPlugin {
    fn name(&self) -> &'static str { "kpi" }
    fn slots(&self) -> Vec<(&'static str, RenderFn)> {
        vec![("kpi-1", revenue), ("kpi-2", latency), ("kpi-3", uptime), ("rail", rail)]
    }
    fn widgets(&self) -> Vec<(&'static str, RenderFn)> {
        vec![("gauge", gauge)]
    }
}
AppBuilder::from_file("examples/plugins.xml")?.plugin(KpiPlugin).launch()
```

- 注册表是 `Arc<RwLock<Registry>>`，渲染每帧读取，**注册/卸载下一帧立即生效**。
- 同名插件重复安装不会重复占位；卸载后席位回退到 XML 子节点（`fallback="true"`）或灰色占位框（`placeholder="true"`）。
- 支持从 XML 触发：`plugin:add=kpi`、`plugin:remove=kpi`、`plugin:toggle=kpi`——不用重编译就能挂载/卸载。
- 贡献是 `fn(&mut WidgetContext) -> Option<Event>` 的函数指针，插件状态放在响应式 `State` 里，因此插件数据同样能被 `{{ key }}` 绑定。

`examples/plugins.rs` 里有完整例子；截图见 `docs/images/plugins.png`，点击 `Unmount kpi` 后三张卡立即变成 XML 回退文案（已用 `xdotool` 真实点击验证）。

### 2. Windows 原生系统事件：消息框、确认、选文件/文件夹/保存、剪贴板

纯 XML，不写 Rust：

```xml
<Button on_click="dialog:info=Saved|All changes were written">Info</Button>
<Button on_click="dialog:warn=Slow disk|Rendering may stutter">Warn</Button>
<Button on_click="confirm:answer=Delete?|Cannot be undone">Confirm</Button>
<Button on_click="pick:file=path=*.png">Pick image</Button>
<Button on_click="pick:folder=folder">Pick folder</Button>
<Button on_click="pick:save=saved=report.txt">Save as</Button>
<Button on_click="copy=path">Copy path</Button>
```

- 语法先解析成 `Request`（可单测，不弹窗），再交给 `rfd` 执行；结果写回 `State`，界面用 `{{path}}` 直接显示。
- `system` 是默认开启的 feature；关掉后动作降级为 `stderr` 日志，crate 仍可编译（`cargo check --no-default-features`）。
- `confirm` 的布尔结果、`pick*` 的路径、`copy` 的键都可以被绑定。

### 3. 通知栏通知

```xml
<Button on_click="notify=Build finished|Took 12s">Notify</Button>
```

走 `notify-rust`（Windows toast / macOS 通知中心 / Linux 桌面通知）。同样有降级路径。

### 4. 窗口生命周期事件（WPF `Window` 事件语义）

`src/window_events.rs` 每帧对比 viewport，产出 `Resized / Focused / Minimized / Maximized / CloseRequested / ScaleFactor`，并镜像成状态：

```xml
<Text>width {{window.width}} · height {{window.height}}</Text>
<Text>focused {{window.focused}} · last {{window.event}}</Text>
```

根节点还可以写 `on_close="confirm:quit=Quit?|Unsaved changes"`，关闭请求会走同一套事件管线（当前只能“通知 + 触发动作”，**不能否决关闭**，见缺口）。

### 顺带修掉的两个布局 bug

- **Spacer 不再无效**：以前 `Spacer` 宽 0，右对齐永远不生效；现在 `Row` 会在无宽度 `Spacer` 处切分，尾部用 `right_to_left` 布局贴右，且不会把父容器撑宽（早先“直接吃掉剩余宽度”的写法会逐帧把窗口内容撑大，已废弃）。
- **Grid 单元格可以铺满**：星号列以前算对了，但卡片只包住文字，看起来像空列；现在 `<Card fill="true">`（以及 `Column`/`Card` 的 `fill`）会把可用宽度撑满自己的格子，超出仍然裁剪（不遮挡）。

## 三、能力矩阵

### 渲染与窗口

| 能力 | egui 0.38 | better-rsui 0.1.0-nt |
| --- | --- | --- |
| GPU 后端 | wgpu / Glow 可选 | 强制 eframe 的 wgpu（Vulkan/Metal/DX12/GL） |
| 自定义 WGSL 管线 | 支持 | 支持（`on_setup` 拿 `wgpu_render_state`），无声明式画布节点 |
| 多窗口 | viewport 多开 | 单窗口 + 应用内浮动 `Dialog` |
| 原生菜单栏 | 无（egui 菜单是应用内的） | 应用内 `MenuBar`/`Menu`/`MenuItem`；**无系统菜单栏/托盘** |
| 原生对话框 | 需第三方 crate | **有**（rfd，见上） |
| 桌面通知 | 需第三方 crate | **有**（notify-rust） |
| 高 DPI | 成熟 | 依赖 egui；窗口事件里能拿到 `ScaleFactor` |
| 帧调度 | 事件驱动 + 连续重绘 | 事件驱动；`debug="true"` 时连续重绘；热重载 250 ms 轮询 |
| 单文件部署 | 自己配 | `bundle` 子命令 + `include_str!`，XML 编进二进制 |

### 布局

| 能力 | egui | better-rsui |
| --- | --- | --- |
| 纵/横栈 | `vertical`/`horizontal` | `Column` / `Row`（别名 `VStack`/`HStack`） |
| 换行流式 | `horizontal_wrapped` | `Row wrap="true"`，按声明宽度分行 |
| 栅格 | `Grid`（列宽按内容） | `Grid columns="250,*,2*,auto"`，星号按权重分剩余 |
| 溢出策略 | 逐处决定 | 单元格强制裁剪，**结构性不遮挡** |
| 右对齐 / 弹性空隙 | `with_layout(right_to_left)` | `Row` 内无宽 `Spacer` 自动切分并贴右 |
| Dock / 分割条 | `SidePanel` 手工组合，顺序写错就互相遮挡 | `<Dock>` 五区 + `dock="left/right/top/bottom"`，可拖拽，按文档顺序预留，结构性不遮挡 |
| 跨行跨列 | 无（`Grid` 只按内容排） | `colspan` / `rowspan`，占用格用集合记录，永不重叠 |
| 绝对定位 | `Area` | **无** |
| 尺寸语义 | 手写 min/max | `width`（含内边距盒宽）、`min_width`/`max_width`、`fill="true"` |

### 控件（41 个节点）

布局：`Window`（根）、`Row`、`Column`、`Card`、`Grid`、`Dock`、`For`、`Scroll`、`Separator`、`Spacer`、`If`、`Tabs`/`Tab`、`Dialog`（浮动窗口）、`Collapsing`、`Slot`、`Custom`
输入：`Button`、`TextInput`、`TextArea`、`Slider`、`DragValue`、`Checkbox`、`Radio`、`Selectable`、`ComboBox`/`Option`、`ColorPicker`、`Hyperlink`
展示：`Text`、`Chip`、`Progress`、`Spinner`、`Image`、`MenuBar`/`Menu`/`MenuItem`
样式：`Styles`/`Style`（加载期折叠，不参与渲染）
页面：`Pages`/`Page`（动态页面宿主与页面根）

### 样式

| 能力 | egui | better-rsui |
| --- | --- | --- |
| 全局视觉 | `Style`/`Visuals` | 主题令牌（窗口/表面/卡片/文字/弱化/强调/悬停/边框/成功/警告/危险 + 间距/圆角/字号/动画） |
| 选择器 | 无 | `<Style selector="Button.primary, #hero">`，支持 Tag/`.class`/`Tag.class`/`#id`/逗号列表 |
| 优先级 | — | 主题 → 规则（后者覆盖前者）→ 节点属性（最高） |
| 伪类 | 手写 | `:hover` / `:focus` / `:disabled`（加载期编译为 `hover.*` / `focus.*` / `disabled.*` 前缀属性） |
| 属性继承 | 无 | `color` / `font_size` / `font_family` 沿树向下继承，子节点显式属性优先 |
| 深浅色 | 两套手写 | 内置 `dark`/`light` + XAML `#AARRGGBB` 自动换序 |

### 状态与事件

| 能力 | egui | better-rsui |
| --- | --- | --- |
| 双向绑定 | 手动读写 | `bind` + `{{ key }}` 插值 |
| 首帧播种 | 代码里给 | `initial="a=1,b=false"`；绑定未声明时按键类型自动播种 |
| 声明式动作 | 代码 match | `increment/decrement/toggle/set/reset`、`dialog:*`、`confirm:*`、`pick:*`、`notify=…`、`copy=…`、`plugin:add|remove|toggle=…` |
| Rust 回调 | 必需 | 可选，未识别动作才落到 `on_event` |
| 值类型 | Rust 类型 | `Text/Number/Bool` 三态 |
| 集合绑定 | 手写 `for` 循环 | `<For bind="list">` 行模板：`{{item}}` / `{{item.field}}` / `{{item.index}}`，动作也能插值 |
| 长列表 | `show_rows` 手写 | `virtualized="true" row_height="N"` 只布局可见行 |
| 右键菜单 | `context_menu` 手写 | `context` + `context_label`，动作字符串与 `on_click` 同构 |

### 扩展与系统

| 能力 | egui | better-rsui |
| --- | --- | --- |
| 自定义控件 | 实现 `Widget` | `<Custom widget="name">` + `Plugin::widgets()`，或实现 `Widget` 后包一层 |
| 插件热插拔 | 无内置 | **有**（注册表 + `plugin:*` 动作） |
| 原生系统集成 | 无 | **有**（对话框/文件/通知/剪贴板） |
| 窗口事件 | 读 viewport | **有**，并镜像为 `window.*` 状态 |

## 三点五、动态页面（这一轮新增）

目标：**新页面只要写好接口（一份 XML），就能无缝接入运行中的程序**，不重编、不重启。

- `<Pages bind="page">` 是宿主；`pages_dir` 指向一个目录，启动时扫描。
- 目录里每个 `<Page id title>` 文件就是一张页，切换条自动生成；页面内的绑定、样式、动作、原生对话框全部和外壳共用同一个 `State`。
- 页面**惰性加载**：切到才解析；解析失败只在该页位置报错，页签标 `⚠`，外壳照常运行。
- 运行期每 250 ms 检查文件 mtime，改了就换；`pages:reload` 重扫目录（增删文件立即生效），`pages:show=id` 可从任意菜单/按钮切换。
- Rust 侧同样能进：`XmlPage::inline(...)`、`PageRegistry::{add,remove,reload,scan}`，插件或文件监听都能推页。

实测（Xvfb + `xdotool` 真点击）：程序运行中往 `examples/pages/` 丢入 `inbox.xml`，点 Rescan，页签立即出现「收件箱 · Inbox」，切过去内容正常渲染。

对比 egui：egui 里“多页面”= 手写 `match current { ... }`，新增页必须改 `enum` 并重编；WPF 里 `Frame + Page + NavigationService` 能做到，但要整套 .NET 运行时。这里是**文件即页面**。

## 三点六、CJK 字体（这一轮新增）

egui 默认字体无中日韩字形，中文界面必须自己塞字体。现在的做法：

1. 首帧探测系统字体：Windows `msyh.ttc` / `simhei.ttf`，macOS `PingFang.ttc`，Linux `NotoSansCJK` / `WenQuanYi`。
2. 注册为 `Proportional`、`Monospace` 的**回退**，再注册独立 `cjk` 家族，`<Text font_family="cjk">` 可显式选用。
3. 不打包字体（crate 体积不变）；`<Ui font="…">` 或 `BETTER_RSUI_FONT` 可指定字体文件。

截图里「即插即用」「每个页面文件都是一份独立 XML」即系统字体渲染结果。

## 三点七、声明式外壳：For / Dock / 跨行列 / 伪类 / 右键（这一轮新增）

这一轮把「用 XML 描述一个真实桌面程序」缺的表达力补齐了，全部有测试与真实点击截图。

### 1. 数据模板 `<For>`

```xml
<For bind="tickets" virtualized="true" row_height="34" height="520" empty="No tickets">
  <Row gap="12">
    <Text width="220">{{item.title}}</Text>
    <Chip>{{item.state}}</Chip>
    <Button on_click="set:picked={{item.id}}">open</Button>
  </Row>
</For>
```

- 状态层新增 `Value::List` / `Value::Map`，Rust 侧 `State::set_list`、`Value::map` 直接喂数据。
- 每行注入 `{{item}}`、`{{item.value}}`、`{{item.index}}`、`{{item.<field>}}`；行结束后保存/恢复，行间不串值。
- `virtualized` 走 `ScrollArea::show_rows`：1 000 行只布局可见的十几行，实测滚动流畅。
- 对比 egui：`for item in &list { ui.horizontal(...) }` 写在代码里，样式与数据强耦合；WPF 有 `ItemsControl` + `DataTemplate`，但要 XAML 编译器与 .NET。

### 2. 五区外壳 `<Dock>`

`dock="left|right|top|bottom"` + `size` + `resizable`，中央自动吃掉剩余空间。egui 里等价物是手写 `SidePanel::left(...).show(ctx, ..)` 再套 `CentralPanel`，顺序和嵌套一旦写错就互相遮挡；这里由渲染器按文档顺序预留区域，**结构上不可能重叠**。截图 `docs/images/dock-layout.png`：左 220 导航、顶栏、右 260 检查器、底部状态条、中央内容，全部不遮挡，边缘可拖。

### 3. Grid 跨行跨列

`colspan` / `rowspan`（`rowspan` 需显式 `rows` 轨道）。已占用的格子记在 `BTreeSet<(row, col)>` 里，后续自动流式布局会跳过它们，所以跨行卡片右侧不会压上别的卡片。跨轨道尺寸用 `spanned_extent()` 把 gap 一起算进去。

### 4. 伪类与继承

- `Card:hover`、`Button:focus`、`Button:disabled`（`:active` 视作 focus）。加载期写成 `hover.background` 之类的**前缀属性**，渲染时逐帧查询；已实测鼠标移入卡片时描边变亮。
- `color` / `font_size` / `font_family` 自上而下继承，一个 `color="muted"` 让整棵子树变弱化色。

### 5. 右键上下文菜单

`context="increment:threads" context_label="+1 thread"` 挂在任意节点上。菜单是真 popup：12 px 圆角、有边框、有阴影、**浮在卡片之上**（不是被裁掉的 `Area`）。菜单项触发的动作进 egui memory 队列，下一帧由 runtime 统一 dispatch，与 `on_click` 完全同构。实测：右键卡片 → 菜单出现 → 点「+1」→ 计数 1→2。

### 6. 其它表达力

- `<Text width="220">` 固定列宽，表格列才能对齐（此前只能靠 `Spacer` 硬凑）。
- `on_click` / `context` 的动作字符串支持 `{{...}}` 插值，行内按钮能把本行 id 写回状态。
- `Text` / `Chip` / `Button` 的 `color` / `background` 接受命名色（`danger` / `warning` / `success` / `accent` / `muted`）与插值。
- 弹层视觉修正：`window_fill` 改用 `surface` 而不是 `elevated`，并补 `window_corner_radius=14`、`window_stroke=border`、`popup_shadow` —— 之前弹窗和卡片同色，看起来像「透明」。

截图：`docs/images/templates-table.png`（1 000 行虚拟化 + colspan/rowspan + 继承 + 角色色 Chip）、`docs/images/dock-layout.png`、`docs/images/context-menu.png`。

## 四、egui 核心控件逐项对照

| egui API | better-rsui | 状态 |
| --- | --- | --- |
| `Label` / `RichText` | `<Text font_size strong color wrap tooltip>` | 等价（子集） |
| `Heading` | `<Text font_size="26" strong="true">` | 部分（无 `Heading` 节点，靠字号） |
| `Hyperlink` / `hyperlink_to` | `<Hyperlink href="…">` | 等价（发事件，不自动开浏览器） |
| `Button` | `<Button variant="primary|secondary|ghost|danger">` | 等价（含悬停过渡、按压位移、禁用） |
| `Checkbox` | `<Checkbox bind="k" text="…">` | 等价 |
| `RadioButton` | `<Radio bind="k" value="v">` | 等价（值绑定而非 `*mut`） |
| `SelectableLabel` | `<Selectable bind="k" value="v">` | 等价 |
| `Slider` | `<Slider bind min max>` | 部分（单值，无范围滑块） |
| `DragValue` | `<DragValue bind min max speed>` | 等价 |
| `TextEdit` 单行 | `<TextInput bind password placeholder>` | 等价 |
| `TextEdit` 多行 | `<TextArea bind rows>` | 等价 |
| 代码编辑器（等宽 + 高亮） | — | **无** |
| `ComboBox` | `<ComboBox bind options>` 或 `<Option>` | 等价 |
| `Spinner` | `<Spinner size>` | 等价 |
| `ProgressBar` | `<Progress value max>` | 等价（细条自动隐藏百分比） |
| `Image` | `<Image src fit width height rounding>` | 等价（PNG/JPEG、纹理缓存、缺失占位） |
| `Separator` | `<Separator>` | 部分（仅水平） |
| `CollapsingHeader` | `<Collapsing text open>`（别名 `Tree`） | 等价 |
| `ScrollArea` | `<Scroll height>` | 部分（仅垂直、无虚拟化） |
| `Grid` | `<Grid columns rows gap>` | 等价 + 星号/裁剪增强 |
| `SidePanel` / `TopBottomPanel` | — | **无**（可用 `Row`/`Column` 固定宽高模拟） |
| `CentralPanel` | 根 `<Window>` | 等价 |
| `Window`（浮动） | `<Dialog title bind width>` | 等价（标题栏拖拽、关闭写回绑定） |
| `Modal` | `<Dialog>` | 部分（是浮动窗口，不拦截底层输入） |
| `Area` / 绝对定位 | — | **无** |
| `menu::MenuBar` / `menu_button` | `<MenuBar><Menu><MenuItem>` | 等价（应用内） |
| `Popup` / 手动弹层 | — | **无**（用 `Dialog` 替代） |
| `Tooltip` | 任意节点 `tooltip="…"` | 等价 |
| `Color32` 选择 | `<ColorPicker bind>` | 等价（`#RRGGBBAA` 文本存状态） |
| `Drag and drop` | — | **无** |
| `ContextMenu` | — | **无** |
| `Table`（egui_extras） | — | **无** |
| `DatePicker`（egui_extras） | — | **无** |
| `Plot`（egui_plot） | — | **无**（可用 `Custom` 接入） |
| 虚拟化列表（`show_rows`） | — | **无** |
| 文本选中/复制 | — | 部分（`copy=key` 动作可复制整值，无划选） |
| AccessKit | 继承 | 仅继承，无 XML 语义 |

**统计口径**：egui 核心 `Ui` 侧控件 24 类，其中 17 类等价、5 类部分支持、2 类无（绝对定位 `Area`、拖拽）；`egui_extras` / `egui_plot` 属于外围 crate，单独列出且当前不支持。

## 五、egui 有、我们没有：诚实清单

| 已补（本轮） | 实现 |
| --- | --- |
| `<For>` + 数据模板 | `<For bind items empty>`，行内 `{{item.field}}` / `{{item.index}}`，动作可插值 |
| Dock / 分割条 | `<Dock>` 五区，`resizable`，按文档顺序预留，结构性不遮挡 |
| colspan / rowspan | `Grid` 跨轨道，占用格集合防重叠 |
| 样式伪类、属性继承 | `:hover` / `:focus` / `:disabled` + `color`/`font_size`/`font_family` 继承 |
| 虚拟化长列表 | `virtualized` + `show_rows`，1 000 行只布局可见行 |
| 右键上下文菜单 | `context` / `context_label`，popup 浮层，动作与 `on_click` 同构 |
| 动态页面 | `<Pages>` + 页面目录，运行期增删改 250 ms 生效 |

| 仍未做 | 影响 | 计划 |
| --- | --- | --- |
| 真 Modal（拦截底层输入） | `Dialog` 不阻止点到底层 | P1 |
| 系统菜单栏 / 托盘 / 多窗口 | 桌面应用「像样」的最后一步 | P1 |
| 代码编辑器、富文本 | 编辑器类应用做不了 | P2 |
| 可访问性语义、Tab 顺序 | 无障碍不达标 | P1 |
| 关闭否决（`Closing` 拦截） | 只能提示，不能阻止退出 | P1 |
| `auto` 列真实测量 | 仍用声明宽度启发式 | P2 |

## 六、优化点（可直接排期）

### P0：已全部完成（本轮）

1. ~~数据模板~~ → `<For bind>` + `{{item.field}}` + `virtualized`，1 000 行实测。
2. ~~布局补齐~~ → `<Dock>` 五区、`colspan/rowspan`，截图回归通过。
3. ~~样式第二层~~ → `:hover/:focus/:disabled` + 文字属性继承。
4. ~~表格与虚拟化~~ → `show_rows` 只布局可见行；`<Text width>` 让列对齐。

下一步优先级（仍未做）：真 Modal 拦截、系统托盘与多窗口、关闭否决、可访问性。

### P1：决定“好看”和“敢用”

- 真 Modal（拦截底层输入）与 Popup/右键菜单。
- 关闭拦截：`on_close` 返回 `false` 时发 `ViewportCommand::CancelClose`。
- 系统菜单栏 / 托盘 / 多窗口（viewport）。
- 字体与排版：`<Ui font="Inter, Noto Sans SC">` CJK 回退链、文本划选复制、IME 回归测试。
- 动效声明化：`transition="background 140ms ease-out"`。
- 可访问性：accesskit 角色/名称映射，Tab 顺序按文档序。

### P2：工程化

- 截图回归：`check --screenshots` 在 Xvfb 下对比基线。
- 解析性能：arena + 借用树，1500 节点从 34.75 ms 降到 < 5 ms。
- 体积：按 feature 裁剪后端，Windows 单文件实测。
- 诊断：错误带行列与修复建议；未知属性告警。

## 七、XAML / WPF 现状

已支持的 XAML 子集（`Window/Page/UserControl`、`StackPanel`、`WrapPanel`、`Border`、`TextBlock`、`Button`、`TextBox`、`CheckBox`、`Slider`、`ProgressBar`、`ScrollViewer`、`Image`、`ComboBox`、`TabControl`、`Grid.Row/Column`、`{Binding}`…）与不支持清单（`ControlTemplate`、`DataTemplate`、`Trigger`、`Storyboard`、`DataGrid`…）见 [XAML.md](XAML.md)。

`<Slot>` / `<Custom>` 是 XAML 没有的能力：WPF 要写 `ContentPresenter` + 自定义控件，这里一行 XML 加一个 `Plugin` 实现。

和 WPF 的差距仍然在“模板 / 数据 / 可访问性 / 系统集成深度”，优势在“原生单文件、无运行时、热重载、GPU 渲染、声明式动作、插件热插拔”。

## 八、数字与复现

| 指标 | 当前 |
| --- | --- |
| 节点类型 | 41（39 可渲染 + 2 样式表；含 `Dock`、`For`、`Pages`、`Page`） |
| 测试 | `cargo test --all-features`：75（44 单元 + 27 集成 + 4 文档；集成含 native 11 / pages 6 / templates 10） |
| 静态检查 | `cargo clippy --all-targets --all-features -- -D warnings` 干净 |
| 无 GPU 校验 | `cargo check --no-default-features` 通过 |
| 1500 节点解析（release） | 34.75 ms/文档（目标 < 5 ms） |
| Linux release 单文件 | 15.0 MB（新增 rfd/notify-rust 后待重测） |

复现：

```bash
cargo run --bin better-rsui -- check examples/gallery.xml
cargo run --bin better-rsui -- run examples/gallery.xml      # 全控件画廊
cargo run --example plugins                                   # 插件席位
cargo run --bin better-rsui -- run examples/system.xml        # 原生对话框/通知
cargo run --bin better-rsui -- run examples/pages.xml         # 动态页面（页签可点，丢文件即生效）
cargo run --bin better-rsui -- run examples/dock.xml          # Dock 五区（边缘可拖）
cargo run --example table                                      # 1 000 行数据模板 + 跨行列
cargo test --all-features
```

截图：`docs/images/gallery.png`、`gallery-dialog.png`、`plugins.png`、`system.png`、`pages-overview.png`、`pages-settings.png`、`pages-inbox.png`、`dock-layout.png`、`templates-table.png`、`context-menu.png`（Xvfb + `import`，交互用 `xdotool` 真实点击）。

> 说明：云主机没有桌面会话，`rfd` 的原生对话框在 Xvfb 下不会真正弹出（调用立即返回），因此“对话框可见”只能在有桌面的 Windows/macOS/Linux 上验证；解析、动作分发、结果回写都有单测与无窗口渲染测试。
