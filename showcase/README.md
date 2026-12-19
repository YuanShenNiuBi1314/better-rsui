# better-rsui · showcase

**把 `better-rsui` 的复杂度拉满的验收程序 —— 5 个页面、5 个插件、动态背景与桌面虚化、11 种转场、形状缓存。**
**The complexity-heavy acceptance app for `better-rsui` — 5 pages, 5 plugins, dynamic backgrounds & live desktop blur, 11 transitions, shape cache.**

![showcase](../docs/images/desktop-bg-lake.png)

## 运行 / Run

```bash
cargo run --release
```

需要仓库根目录的 `better-rsui`（`path = ".."`）。`assets/`（`aurora.gif`、`bg.svg`、`dusk.png`）随源码提供，运行目录默认自动查找。

环境变量 / Environment:

| 变量 | 作用 |
|---|---|
| `SHOWCASE_PAGE=home\|theme\|motion\|heavy\|plugins` | 启动进入的页面 |
| `SHOWCASE_BG=desktop`（或 `desktop:<path>`） | 以桌面壁纸虚化作为启动背景 |
| `SHOWCASE_DIR=<dir>` | 指定 `assets/` 所在目录 |

## 里面有什么 / What's inside

- **5 个页面**（`Pages variant="segment" animation="genie" cache="true"`）：首页 / 主题与背景 / 动画与特效 / 重页面·缓存 / 插件，切换页签就是“从右下角扭曲飞出”的 genie 转场。
- **5 个插件**，全部注册到同一席位 `showcase-floats`，自动排开不重叠：`orb` 悬浮球（展开三颗卫星）、`dock` 底部 5 图标停靠栏、`media` 媒体播放卡、`hud` 右上性能面板、`toast` 顶部通知中心。可在「插件」页逐个卸载 / 挂载。
- **主题页**：切换深浅色 / 跟随系统、自动高对比描边 强/自动/关、10 种动态背景（渐变×3、SVG、位图、视频循环、自定义渲染器、**桌面背景虚化**、无背景）、backdrop Acrylic / Mica / Tabbed / Blur、玻璃面板开关。
- **动画页**：11 种转场预演（genie / swirl / unfold / fall / zoom / pop / slide …）。
- **重页面**：300 行 `<For>` 数据模板（1800+ 节点），开 `cache="true"` 后每帧 CPU 从 ~4.2 ms 降到 ~0.25 ms。
- 状态栏显示实时 FPS / 每帧毫秒 / 峰值 / 点击次数。

## 桌面虚化 / Desktop blur

在「主题与背景」页点 **桌面背景虚化**：窗口底层显示当前系统壁纸的虚化版，按显示器坐标与真实桌面对齐；更换系统壁纸后约 1.5 秒内自动跟随。把壁纸换成带大字的图，虚化的“字”会出现在窗口里与桌面相同的位置。

![live follow](../docs/images/desktop-bg-live.png)

## 许可 / License

MIT OR Apache-2.0 © Beijing Academy ZiYi Zhang