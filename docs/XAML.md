# XAML 子集加载器

`better-rsui` 能把 WPF 风格 XAML 转成原生节点树，再交给同一个 `wgpu` 渲染器。`Document::load` 按扩展名自动分派：`.xaml` 走本加载器，其余走原生 XML 方言。

```bash
better-rsui check examples/settings.xaml
better-rsui run examples/settings.xaml
```

```rust,no_run
let document = better_rsui::Document::parse_xaml(include_str!("page.xaml"))?;
let runtime = better_rsui::XmlRuntime::new(document, Default::default(), better_rsui::Theme::dark());
```

## 设计原则：报告，而不是静默降级

三条硬规则：

1. 不认识**元素** → 加载失败，报出行号与元素名。
2. 不认识**属性** → 加载成功，但记录一条带行号的警告；`better-rsui check` 会打印，`launch()` 会打到 stderr。
3. 不支持的**命名空间**（例如自定义 `clr-namespace:` 控件）→ 加载失败，并提示改用 Rust 注册控件。

这样既不会把 XAML 悄悄渲染成错误的界面，也不会因为一个 `Opacity` 就拒绝整页。

## 元素映射

| XAML | 原生节点 | 说明 |
| --- | --- | --- |
| `Window` / `Page` / `UserControl` / `Application` | `Ui` | 根节点；`Title`→`title`，`Width`/`Height`→`size` |
| `StackPanel` | `Column` | `Orientation="Horizontal"` 时映射为 `Row` |
| `WrapPanel` | `Column` | 暂不换行 |
| `DockPanel` / `Canvas` | `Column` | 仅退化为纵向栈 |
| `Grid` + `ColumnDefinitions`/`RowDefinitions` | `Grid` | `Auto`→`auto`，`*`→`*`，`2*`→`2*`，`240`→固定像素；也接受属性简写 `ColumnDefinitions="240,*"` |
| `Border` | `Card` | `CornerRadius`→`rounding`，`Padding`→`padding`，`Background`→`background` |
| `TextBlock` / `Label` | `Text` | `Text` 支持 `{Binding}` |
| `Button` / `RepeatButton` / `HyperlinkButton` | `Button` | `Content`→文本，`Click`→`on_click`，`IsDefault`→`variant="primary"`，其余为 `secondary` |
| `TextBox` / `PasswordBox` | `TextInput` | `Text="{Binding X}"`→`bind`，`PasswordChar`→`password` |
| `CheckBox` / `ToggleButton` / `RadioButton` | `Checkbox` | `IsChecked="{Binding X}"`→`bind` |
| `Slider` | `Slider` | `Minimum`/`Maximum`，`Value="{Binding X}"` |
| `ProgressBar` | `Progress` | `Value` / `Maximum` |
| `ScrollViewer` | `Scroll` | |
| `Separator` / `Line` | `Separator` | |
| `Image` | `Image` | `Source`→`src` |
| `ComboBox` | `ComboBox` | `SelectedValue="{Binding X}"`；`ComboBoxItem`→`Option` |
| `TabControl` / `TabItem` | `Tabs` / `Tab` | `Header`→`title` |
| `ListBoxItem` | `Option` | 仅作为下拉项使用 |

原生标签（`<Row>`、`<Card>`、`<Text>` 等）在同一文件里也认，方便混合迁移。

## 属性映射

| XAML | 原生 |
| --- | --- |
| `Width` / `Height` / `MinWidth` / `MaxWidth` | `width` / `height` / `min_width` / `max_width` |
| `FontSize` / `FontWeight="Bold"` | `font_size` / `strong="true"` |
| `Background` / `Foreground` | `background` / `color` |
| `Padding` / `Margin`（`Border` 上的） | `padding`（四边取最大值近似） |
| `CornerRadius` | `rounding` |
| `Content` / `Text` / `Header` | 文本内容 |
| `ToolTip` | `tooltip` |
| `IsEnabled` | `disabled`（字面量）或 `enabled`（绑定） |
| `Visibility="{Binding X}"` | 包裹成 `<If when="x">` |
| `Grid.Row` / `Grid.Column` | `row` / `col` |
| `PlaceholderText` | `placeholder` |
| `Name` / `x:Name` | `id` |

## 绑定语法

只支持 `{Binding Path}` 与 `{Binding Path=Name}` 两种最简单的形式：

- `{Binding UserName}` → `bind="user_name"`（PascalCase 自动转 snake_case）
- `{Binding IsChecked}` 在 `CheckBox` 上 → `bind`
- `{Binding Text}` 在 `TextBlock` 上 → `text="{{text}}"`

不支持：`Converter`、`Mode`、`RelativeSource`、`ElementName`、多绑定、`x:Static`、`DynamicResource`。

## 颜色

XAML 用 `#AARRGGBB`，原生用 `#RRGGBBAA`，加载器会重排通道。同时接受 `#RGB`、`#RRGGBB`、常见命名色（`White`、`Black`、`Gray`、`CornflowerBlue` 等），以及本框架的语义色名（`accent`、`muted`、`success`、`warning`、`danger`、`text`）。

## 明确不支持

下列内容会以错误或警告的形式出现，不会静默变样：

- `ControlTemplate`、`DataTemplate`、`Style.Trigger`、`VisualStateManager`
- `Storyboard` 动画、`x:Code`、代码后置
- `DataGrid`、`TreeView`、`RichTextBox`、`Menu`、`ContextMenu`、`Popup`
- 自定义标记扩展、`clr-namespace:` 控件、资源字典合并

## 与 WPF 的差别

| 维度 | WPF | 本加载器 |
| --- | --- | --- |
| 布局 | Grid/Dock/Wrap/Canvas | Grid/Row/Column，Dock 与 Canvas 退化为栈 |
| 样式 | Style/Trigger/Template | 无（原生 XML 方言里有选择器样式表） |
| 绑定 | 依赖属性 + 转换器 + 校验 | 单键绑定，无转换器 |
| 渲染 | DirectX + 软件回退 | `egui` + `wgpu` |
| 部署 | .NET 运行时 | 单个原生可执行文件 |

目标不是“兼容 WPF”，而是让已有的 XAML 页面能以可预测的方式跑起来，并明确告诉你哪里跑不了。
