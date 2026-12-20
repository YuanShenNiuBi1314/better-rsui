//! WS13 showcase migrated onto the self-written engine (no egui / eframe / winit).
//!
//! Six pages (home / theme / motion / heavy / plugins / studio) are declared in
//! XML and laid out by the engine's own declarative layout pass. The five
//! floating plugins (orb, dock, media, HUD, toast) are drawn every frame from a
//! Rust overlay hook, reading / writing the same [`UiState`] variable map the
//! XML controls use.
//!
//! Environment variables (shared with `rsui-core`):
//! - `RSUI_CORE_DEMO_MS=<ms>`   auto-close after N ms and print frame statistics
//! - `RSUI_CORE_PERF=<frames>`  run exactly N frames, write `rsui-engine-perf.json`
//! - `RSUI_CORE_LOG_DIR=<dir>`  directory for the perf JSON (default `.`)
//! - `RSUI_CORE_PAGE=<name>`    initial page (`home|theme|motion|heavy|plugins|studio`)
//! - `RSUI_CORE_SIZE=WxH`      client size (default `1360x720`)
//! - `RSUI_CORE_LIGHT=1`        start in light mode
//! - `RSUI_CORE_NOVSYNC=1`      non-vsync present mode (frame-rate tests)

#![cfg(feature = "engine")]

use better_rsui::engine::app::EngineApp;
use better_rsui::engine::layout::UiState;
use better_rsui::engine::painter::Painter;
use std::collections::HashMap;
use std::time::Instant;

// ---------------------------------------------------------------------------
// palette (mirrors the engine's built-in dark/light tokens)
// ---------------------------------------------------------------------------

type Color = [f32; 4];

struct Pal {
    text: Color,
    muted: Color,
    accent: Color,
    accent_hover: Color,
    card: Color,
    card_border: Color,
    surface: Color,
    on_accent: Color,
    danger: Color,
    success: Color,
    warning: Color,
}

fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color {
    [
        r as f32 / 255.0,
        g as f32 / 255.0,
        b as f32 / 255.0,
        a as f32 / 255.0,
    ]
}

fn pal(state: &UiState) -> Pal {
    if state.dark {
        Pal {
            text: rgba(232, 238, 252, 255),
            muted: rgba(156, 170, 198, 255),
            accent: rgba(91, 157, 255, 255),
            accent_hover: rgba(124, 178, 255, 255),
            card: rgba(255, 255, 255, 18),
            card_border: rgba(255, 255, 255, 34),
            surface: rgba(255, 255, 255, 28),
            on_accent: rgba(8, 16, 32, 255),
            danger: rgba(255, 107, 122, 255),
            success: rgba(61, 219, 160, 255),
            warning: rgba(255, 196, 84, 255),
        }
    } else {
        Pal {
            text: rgba(20, 28, 48, 255),
            muted: rgba(84, 98, 128, 255),
            accent: rgba(37, 110, 230, 255),
            accent_hover: rgba(60, 130, 245, 255),
            card: rgba(255, 255, 255, 150),
            card_border: rgba(120, 140, 180, 72),
            surface: rgba(20, 40, 90, 16),
            on_accent: rgba(255, 255, 255, 255),
            danger: rgba(220, 60, 80, 255),
            success: rgba(16, 158, 114, 255),
            warning: rgba(210, 140, 20, 255),
        }
    }
}

fn hit(state: &mut UiState, x: f32, y: f32, w: f32, h: f32) -> bool {
    let inside = state.mouse.0 >= x
        && state.mouse.0 <= x + w
        && state.mouse.1 >= y
        && state.mouse.1 <= y + h;
    if inside && state.pressed {
        state.pressed = false;
        true
    } else {
        false
    }
}

fn text_center(
    painter: &mut Painter,
    cx: f32,
    cy: f32,
    text: &str,
    px: u32,
    bold: bool,
    color: Color,
) {
    let w = painter.text_width(text, px, bold);
    painter.text(
        cx - w * 0.5,
        cy - (px as f32 * 1.5) * 0.5,
        text,
        px,
        bold,
        color,
    );
}

// ---------------------------------------------------------------------------
// page XML
// ---------------------------------------------------------------------------

const HOME_XML: &str = r##"<Page id="home" title="首页">
  <Column spacing="12">
    <Card background="#ffffff12" border="true" padding="20">
      <Grid columns="*,380" gap="18">
        <Column spacing="8">
          <Text class="tag">BETTER-RSUI 0.2.0 · WGPU · 声明式 XML</Text>
          <Text class="h1">桌面 UI，像写网页一样简单</Text>
          <Text class="h2" wrap="true">圆角、柔光、玻璃层叠，深浅色内建切换，文字自动高对比描边。下面每个按钮都能点。</Text>
          <Row spacing="8" height="36">
            <Button variant="primary" on_click="nav:theme">主题与背景</Button>
            <Button class="ghost" on_click="nav:motion">动画与特效</Button>
            <Button class="ghost" on_click="nav:heavy">重页面缓存</Button>
            <Button class="ghost" on_click="nav:plugins">五个插件</Button>
          </Row>
        </Column>
        <Column spacing="8">
          <Text class="tag">实时负载</Text>
          <Slider bind="load" min="0" max="100" />
          <Progress value="{{load}}" />
        </Column>
      </Grid>
    </Card>

    <Grid columns="*,*,*" gap="12">
      <Card background="#ffffff0e" border="true">
        <Column spacing="6">
          <Text class="tag">01 · 动态背景</Text>
          <Text strong="true" font_size="15">三种程序化背景循环切换</Text>
          <Text class="h2" wrap="true">aurora 流光 / plain 纯色 / dusk 暮色，随深浅色自动适配。</Text>
          <Row spacing="8" height="32">
            <Button class="ghost" on_click="bg:next">切换背景</Button>
          </Row>
        </Column>
      </Card>
      <Card background="#ffffff0e" border="true">
        <Column spacing="6">
          <Text class="tag">02 · 不遮挡</Text>
          <Text strong="true" font_size="15">五个浮层插件自动排开</Text>
          <Text class="h2" wrap="true">悬浮球、Dock、正在播放、性能 HUD、通知中心各自锚定角落。</Text>
          <Row spacing="8" height="32">
            <Button class="ghost" on_click="toast:欢迎|这是一条从页面触发的浮层通知">弹一条通知</Button>
          </Row>
        </Column>
      </Card>
      <Card background="#ffffff0e" border="true">
        <Column spacing="6">
          <Text class="tag">03 · 重页面</Text>
          <Text strong="true" font_size="15">300 行列表直接上引擎</Text>
          <Text class="h2" wrap="true">heavy 页一次渲染 300 行、约 1200 个文字实例，观察 HUD 帧时间。</Text>
          <Row spacing="8" height="32">
            <Button class="ghost" on_click="nav:heavy">生成 300 行重页面</Button>
          </Row>
        </Column>
      </Card>
    </Grid>

    <Grid columns="*,*,*" gap="12">
      <Card background="#ffffff0a" border="true">
        <Column spacing="4">
          <Text class="tag">自动高对比描边</Text>
          <Text class="h2" wrap="true">默认给文字加反转细描边，背景再亮再暗都可读。</Text>
        </Column>
      </Card>
      <Card background="#ffffff0a" border="true">
        <Column spacing="4">
          <Text class="tag">内建深浅色</Text>
          <Text class="h2" wrap="true">theme:toggle / light / dark，所有令牌同步切换。</Text>
        </Column>
      </Card>
      <Card background="#ffffff0a" border="true">
        <Column spacing="4">
          <Text class="tag">非阻塞系统事件</Text>
          <Text class="h2" wrap="true">通知等系统动作在引擎内以 toast 等效呈现，UI 不卡。</Text>
        </Column>
      </Card>
    </Grid>

    <Spacer height="120" />
  </Column>
</Page>"##;

const THEME_XML: &str = r##"<Page id="theme" title="主题与背景">
  <Column spacing="12">
    <Grid columns="*,*" gap="12">
      <Card background="#ffffff12" border="true">
        <Column spacing="8">
          <Text class="tag">内建深浅色</Text>
          <Text strong="true" font_size="15">一套令牌，两套配色</Text>
          <Text class="h2" wrap="true">点下面按钮立刻整窗切换。</Text>
          <Row spacing="8" height="34">
            <Button variant="primary" on_click="theme:toggle">切换深浅色</Button>
            <Button class="ghost" on_click="theme:light">浅色</Button>
            <Button class="ghost" on_click="theme:dark">深色</Button>
          </Row>
        </Column>
      </Card>
      <Card background="#ffffff12" border="true">
        <Column spacing="8">
          <Text class="tag">背景变体</Text>
          <Text strong="true" font_size="15">程序化背景循环</Text>
          <Text class="h2" wrap="true">bg:next 在 aurora / plain / dusk 之间切换。</Text>
          <Row spacing="8" height="34">
            <Button class="ghost" on_click="bg:next">下一个背景</Button>
            <Button class="ghost" on_click="bg:aurora">流光</Button>
            <Button class="ghost" on_click="bg:dusk">暮色</Button>
          </Row>
        </Column>
      </Card>
    </Grid>

    <Card background="#ffffff0e" border="true">
      <Column spacing="10">
        <Row spacing="10" height="26">
          <Text class="tag">系统动作</Text>
          <Text class="h2">引擎内等效为 toast 通知</Text>
        </Row>
        <Row spacing="8" height="34">
          <Button class="ghost" on_click="toast:系统通知|已请求桌面通知（后台线程）">系统通知（后台线程）</Button>
          <Button class="ghost" on_click="toast:保存成功|所有修改已写入本地">保存成功</Button>
        </Row>
      </Column>
    </Card>

    <Spacer height="120" />
  </Column>
</Page>"##;

const MOTION_XML: &str = r##"<Page id="motion" title="动画与特效">
  <Column spacing="12">
    <Card background="#ffffff12" border="true" padding="18">
      <Column spacing="6">
        <Text class="tag">页面转场</Text>
        <Text strong="true" font_size="16">导航切换带滑动 + 淡入淡出过渡</Text>
        <Text class="h2" wrap="true">引擎 navigate() 自带 0.32s 滑入淡出，下面按钮直接切页。</Text>
        <Row spacing="8" height="34">
          <Button variant="primary" on_click="nav:home">回首页</Button>
          <Button class="ghost" on_click="nav:theme">主题与背景</Button>
          <Button class="ghost" on_click="nav:heavy">重页面</Button>
          <Button class="ghost" on_click="nav:plugins">插件</Button>
        </Row>
      </Column>
    </Card>

    <Grid columns="*,*,*" gap="12">
      <Card background="#ffffff0e" border="true">
        <Column spacing="4">
          <Text class="tag">slide · 260 ms</Text>
          <Text class="h2" wrap="true">页面内容整体位移，滑入归位，不遮挡相邻内容。</Text>
        </Column>
      </Card>
      <Card background="#ffffff0e" border="true">
        <Column spacing="4">
          <Text class="tag">fade · 200 ms</Text>
          <Text class="h2" wrap="true">原地淡入淡出，新旧页面交叉过渡。</Text>
        </Column>
      </Card>
      <Card background="#ffffff0e" border="true">
        <Column spacing="4">
          <Text class="tag">hover 抬升</Text>
          <Text class="h2" wrap="true">按钮悬停时高亮色加深，浮层图标轻微上浮。</Text>
        </Column>
      </Card>
      <Card background="#ffffff0e" border="true">
        <Column spacing="4">
          <Text class="tag">进度条</Text>
          <Text class="h2" wrap="true">滑块绑定同一变量，进度条随其实时变化。</Text>
        </Column>
      </Card>
      <Card background="#ffffff0e" border="true">
        <Column spacing="4">
          <Text class="tag">均衡器</Text>
          <Text class="h2" wrap="true">正在播放插件的柱状条随播放状态起伏。</Text>
        </Column>
      </Card>
      <Card background="#ffffff0e" border="true">
        <Column spacing="4">
          <Text class="tag">通知滑入</Text>
          <Text class="h2" wrap="true">顶部通知卡片滑入、停留、3.6 秒后淡出。</Text>
        </Column>
      </Card>
    </Grid>

    <Card background="#ffffff0e" border="true">
      <Column spacing="8">
        <Text class="tag">浮层动画 · 五个插件</Text>
        <Text class="h2" wrap="true">右下角悬浮球、左下角正在播放、顶部通知滑入淡出，右上角 HUD 实时刷新。</Text>
        <Row spacing="8" height="32">
          <Button class="ghost" on_click="toast:动效|通知滑入、停留、淡出，全程不阻塞 UI">弹一条通知</Button>
        </Row>
      </Column>
    </Card>

    <Spacer height="120" />
  </Column>
</Page>"##;

const PLUGINS_XML: &str = r##"<Page id="plugins" title="插件">
  <Column spacing="12">
    <Card background="#ffffff12" border="true" padding="18">
      <Column spacing="6">
        <Text class="tag">动态挂载 · 席位 · 角落锚定</Text>
        <Text strong="true" font_size="16">五个插件用勾选框独立开关</Text>
        <Text class="h2" wrap="true">勾选框直接绑定 plugin.* 状态变量；取消勾选即从浮层移除。</Text>
        <Row spacing="8" height="34">
          <Checkbox bind="plugin.orb">悬浮球 orb</Checkbox>
          <Checkbox bind="plugin.dock">Dock dock</Checkbox>
          <Checkbox bind="plugin.media">正在播放 media</Checkbox>
          <Checkbox bind="plugin.hud">性能 HUD hud</Checkbox>
          <Checkbox bind="plugin.toast">通知中心 toast</Checkbox>
        </Row>
      </Column>
    </Card>

    <Grid columns="*,*" gap="12">
      <Card background="#ffffff0e" border="true">
        <Column spacing="6">
          <Text class="tag">插件 1 · 悬浮球（右下角）</Text>
          <Text class="h2" wrap="true">点主球展开卫星按钮：菜单、通知、主题。卫星按钮直接写回状态变量。</Text>
          <Row spacing="8" height="32">
            <Button class="ghost" on_click="set:orb.open=true">用按钮展开悬浮球</Button>
            <Button class="ghost" on_click="toast:悬浮球通知|这是一条由悬浮球触发的通知">悬浮球通知</Button>
          </Row>
        </Column>
      </Card>
      <Card background="#ffffff0e" border="true">
        <Column spacing="6">
          <Text class="tag">插件 2 · Dock（底部中央）</Text>
          <Text class="h2" wrap="true">五个图标，点击直接切换页面；锚定底部中央，不遮挡正文。</Text>
          <Row spacing="8" height="32">
            <Text class="tag">试试点击底部中央的图标</Text>
          </Row>
        </Column>
      </Card>
      <Card background="#ffffff0e" border="true">
        <Column spacing="6">
          <Text class="tag">插件 3 · 正在播放（左下角）</Text>
          <Text class="h2" wrap="true">小卡片：旋转专辑圆盘、跳动均衡器条、播放 / 暂停按钮。</Text>
          <Row spacing="8" height="32">
            <Button class="ghost" on_click="increment:media.track">下一首</Button>
          </Row>
        </Column>
      </Card>
      <Card background="#ffffff0e" border="true">
        <Column spacing="6">
          <Text class="tag">插件 4 · 性能 HUD（右上角）</Text>
          <Text class="h2" wrap="true">实时 FPS、每帧毫秒、最近 22 帧柱状走势，每帧刷新。</Text>
          <Row spacing="8" height="32">
            <Button class="ghost" on_click="toast:系统通知|已请求桌面通知（后台线程）">系统通知（后台线程）</Button>
          </Row>
        </Column>
      </Card>
      <Card background="#ffffff0e" border="true" colspan="2">
        <Column spacing="6">
          <Text class="tag">插件 5 · 通知中心（顶部中央）</Text>
          <Text class="h2" wrap="true">由 toast.seq 驱动：每增加一次追加一条卡片，滑入，3.6 秒后淡出。action 写法：toast:标题|正文。</Text>
          <Row spacing="8" height="32">
            <Button class="ghost" on_click="toast:插件|来自插件页的通知">弹一条</Button>
            <Button class="ghost" on_click="toast:保存成功|所有修改已写入本地">保存成功</Button>
            <Button class="ghost" on_click="toast:构建完成|release · wgpu · 0 warnings">构建完成</Button>
          </Row>
        </Column>
      </Card>
    </Grid>

    <Spacer height="120" />
  </Column>
</Page>"##;

const STUDIO_XML: &str = r##"<Page id="studio" title="工作室">
  <Column spacing="14">
    <Card background="#ffffff12" border="true" padding="20">
      <Grid columns="*,320" gap="18">
        <Column spacing="8">
          <Text class="tag">BETTER-RSUI 0.2.0 · 编辑器导出</Text>
          <Text class="h1">工作室 Studio</Text>
          <Text class="h2" wrap="true">这个页面由声明式 XML 描述，引擎直接布局绘制。</Text>
          <Row spacing="8" height="36">
            <Button variant="primary" on_click="toast:Studio|已保存工作区">保存工作区</Button>
            <Button class="ghost" on_click="nav:home">回到首页</Button>
          </Row>
        </Column>
        <Column spacing="8">
          <Text class="tag">当前负载</Text>
          <Slider bind="load" min="0" max="100" />
          <Progress value="{{load}}" />
        </Column>
      </Grid>
    </Card>

    <Grid columns="380,*" gap="12">
      <Card background="#ffffff0e" border="true">
        <Column spacing="10">
          <Text strong="true" font_size="15">过滤器</Text>
          <TextInput bind="query" placeholder="输入关键字…" />
          <Checkbox bind="auto_apply">更改后自动应用</Checkbox>
          <Slider bind="load" min="0" max="100" />
          <Separator />
          <Row spacing="8" height="34">
            <Button class="ghost" on_click="toast:已应用|筛选条件已生效">应用</Button>
            <Button class="ghost" on_click="increment:clicks">计数 +1</Button>
          </Row>
        </Column>
      </Card>
      <Card background="#ffffff0e" border="true">
        <Column spacing="8">
          <Text class="tag">组件清单</Text>
          <Row spacing="8">
            <Chip background="surface">Text</Chip>
            <Chip background="surface">Card</Chip>
            <Chip background="surface">Grid</Chip>
            <Chip background="surface">Slider</Chip>
            <Chip background="surface">TextInput</Chip>
          </Row>
          <Text class="h2" wrap="true">文本、卡片、栅格、滑块、输入框都由同一套布局分发。</Text>
        </Column>
      </Card>
    </Grid>
  </Column>
</Page>"##;

/// Builds the heavy page XML with 300 static rows (the engine has no dynamic
/// `<For>` list binding yet, so the rows are materialised at startup).
fn heavy_xml() -> String {
    let mut out = String::from(
        r##"<Page id="heavy" title="重页面 · 缓存">
  <Column spacing="12">
    <Card background="#ffffff12" border="true" padding="16">
      <Column spacing="8">
        <Text class="tag">形状缓存 · 300 行</Text>
        <Text strong="true" font_size="15">一次渲染 300 行列表</Text>
        <Text class="h2" wrap="true">每页 300 行、4 个单元格，观察右上角 HUD 帧时间。</Text>
        <Row spacing="8" height="34">
          <TextInput bind="query" placeholder="过滤标题…" width="240" />
          <Button variant="primary" on_click="toast:重页面|已生成 300 行">生成 300 行</Button>
          <Button class="ghost" on_click="nav:home">切走再切回来</Button>
          <Spacer />
          <Chip background="accent">300 行</Chip>
        </Row>
      </Column>
    </Card>
    <Card background="#ffffff0a" border="true" padding="8">
      <Scroll height="430">
        <Column spacing="2">
"##,
    );
    for i in 0..300u32 {
        let title = format!("工作项 #{:04} · 负载采样 {}", 1000 + i, i * 7 % 97);
        let state = match i % 4 {
            0 => "阻塞",
            1 => "等待",
            2 => "完成",
            _ => "进行中",
        };
        let value = format!("{:.1} ms", 2.0 + (i as f32 * 1.7).sin().abs() * 9.0);
        out.push_str(&format!(
            "          <Row height=\"32\">\n\
             <Text width=\"110\" class=\"tag\">item-{i:04}</Text>\n\
             <Text width=\"360\" font_size=\"12\">{title}</Text>\n\
             <Text width=\"80\" class=\"tag\">{state}</Text>\n\
             <Text width=\"90\" class=\"tag\">{value}</Text>\n\
             </Row>\n",
        ));
    }
    out.push_str(
        r##"        </Column>
      </Scroll>
    </Card>
    <Spacer height="120" />
  </Column>
</Page>"##,
    );
    out
}

// ---------------------------------------------------------------------------
// floating plugins (overlay hook)
// ---------------------------------------------------------------------------

struct ToastItem {
    title: String,
    body: String,
    born: f32,
}

struct ShowcaseOverlay {
    enabled: HashMap<String, bool>,
    orb_open: bool,
    media_playing: bool,
    media_track: i64,
    toasts: Vec<ToastItem>,
    history: Vec<f32>,
    last: Option<Instant>,
    last_seq: f64,
}

impl ShowcaseOverlay {
    fn new() -> Self {
        let mut enabled = HashMap::new();
        for name in ["orb", "dock", "media", "hud", "toast"] {
            enabled.insert(name.to_owned(), true);
        }
        Self {
            enabled,
            orb_open: false,
            media_playing: true,
            media_track: 0,
            toasts: Vec::new(),
            history: Vec::new(),
            last: None,
            last_seq: 0.0,
        }
    }

    fn enabled(&self, name: &str) -> bool {
        self.enabled.get(name).copied().unwrap_or(true)
    }

    fn draw(&mut self, painter: &mut Painter, state: &mut UiState, w: f32, h: f32) {
        // Sync plugin flags + media/orb state from the shared variable map.
        for name in ["orb", "dock", "media", "hud", "toast"] {
            let on = state
                .vars
                .get(&format!("plugin.{name}"))
                .map(|v| v != "false")
                .unwrap_or(true);
            self.enabled.insert(name.to_owned(), on);
        }
        self.media_playing = state
            .vars
            .get("media.playing")
            .map(|v| v != "false")
            .unwrap_or(true);
        self.media_track = state
            .vars
            .get("media.track")
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(0);
        self.orb_open = state
            .vars
            .get("orb.open")
            .map(|v| v == "true")
            .unwrap_or(false);

        // Frame-time history for the HUD.
        let now = Instant::now();
        if let Some(last) = self.last {
            let dt = now.duration_since(last).as_secs_f32() * 1000.0;
            self.history.push(dt);
            if self.history.len() > 56 {
                self.history.remove(0);
            }
        }
        self.last = Some(now);

        // Drain a new toast pushed through the `toast:` action.
        let seq = state
            .vars
            .get("toast.seq")
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(0.0);
        if seq > self.last_seq + 0.5 {
            self.last_seq = seq;
            let title = state
                .vars
                .get("toast.title")
                .cloned()
                .unwrap_or_else(|| "better-rsui".to_owned());
            let body = state.vars.get("toast.last").cloned().unwrap_or_default();
            if !body.is_empty() {
                self.toasts.push(ToastItem {
                    title,
                    body,
                    born: state.time,
                });
                if self.toasts.len() > 4 {
                    self.toasts.remove(0);
                }
            }
        }

        if self.enabled("dock") {
            self.draw_dock(painter, state, w, h);
        }
        if self.enabled("orb") {
            self.draw_orb(painter, state, w, h);
        }
        if self.enabled("media") {
            self.draw_media(painter, state, w, h);
        }
        if self.enabled("hud") {
            self.draw_hud(painter, state, w, h);
        }
        if self.enabled("toast") {
            self.draw_toasts(painter, state, w, h);
        }
    }

    fn draw_dock(&mut self, painter: &mut Painter, state: &mut UiState, w: f32, h: f32) {
        let pal = pal(state);
        let items: [(&str, &str, &str); 5] = [
            ("home", "首", "home"),
            ("theme", "题", "theme"),
            ("motion", "动", "motion"),
            ("heavy", "重", "heavy"),
            ("plugins", "插", "plugins"),
        ];
        let base = 46.0;
        let gap = 10.0;
        let pad = 12.0;
        let bar_w = items.len() as f32 * base + (items.len() - 1) as f32 * gap + pad * 2.0;
        let bar_h = 64.0;
        let x = (w - bar_w) * 0.5;
        let bar_y = h - bar_h - 16.0;
        painter.rect(x, bar_y, bar_w, bar_h, 20.0, pal.card);
        painter.stroke(x, bar_y, bar_w, bar_h, 20.0, 1.0, pal.card_border);
        for (index, (id, glyph, page)) in items.iter().enumerate() {
            let cx = x + pad + base * 0.5 + index as f32 * (base + gap);
            let hit_rect = (cx - base * 0.5, bar_y + 9.0, base, base);
            let inside = hit(
                state,
                hit_rect.0,
                hit_rect.1,
                hit_rect.2,
                hit_rect.3,
            );
            let fill = if inside { pal.accent_hover } else { pal.surface };
            painter.rect(
                hit_rect.0,
                hit_rect.1,
                hit_rect.2,
                hit_rect.3,
                14.0,
                fill,
            );
            let text_color = if inside { pal.on_accent } else { pal.text };
            text_center(painter, cx, bar_y + bar_h * 0.5, glyph, 18, true, text_color);
            if inside {
                state.nav = Some((*page).to_owned());
            }
            let _ = id;
        }
    }

    fn draw_orb(&mut self, painter: &mut Painter, state: &mut UiState, w: f32, h: f32) {
        let pal = pal(state);
        let r = 26.0;
        let cx = w - r - 18.0;
        let cy = h - r - 18.0;
        let main = (cx - r, cy - r, r * 2.0, r * 2.0);
        let open = self.orb_open;
        let main_hit = hit(state, main.0, main.1, main.2, main.3);
        if main_hit {
            let next = !open;
            self.orb_open = next;
            state.vars.insert("orb.open".into(), next.to_string());
        }
        painter.glow(cx, cy, r + 10.0, rgba(91, 157, 255, 30));
        let fill = if main_hit { pal.accent_hover } else { pal.accent };
        painter.rect(main.0, main.1, main.2, main.3, r, fill);
        // three dots / chevron
        for (idx, offset) in [-7.0_f32, 0.0, 7.0].iter().enumerate() {
            let _ = idx;
            painter.rect(cx + offset - 2.4, cy - 2.4, 4.8, 4.8, 2.4, pal.on_accent);
        }

        if open {
            let satellites: [(&str, &str, &str); 3] = [
                ("menu", "菜单", "orb:menu"),
                ("toast", "通知", "orb:toast"),
                ("theme", "主题", "orb:theme"),
            ];
            for (index, (id, label, action)) in satellites.iter().enumerate() {
                let travel = 210.0 - index as f32 * 64.0;
                let scx = cx - travel;
                let s = 46.0;
                let rect = (scx - s * 0.5, cy - s * 0.5, s, s);
                let sat_hit = hit(state, rect.0, rect.1, rect.2, rect.3);
                painter.rect(rect.0, rect.1, rect.2, rect.3, 14.0, pal.surface);
                painter.stroke(rect.0, rect.1, rect.2, rect.3, 14.0, 1.0, pal.card_border);
                text_center(painter, scx, cy, label, 13, false, pal.text);
                if sat_hit {
                    match *action {
                        "orb:menu" => {
                            state.vars.insert("orb.open".into(), "false".into());
                            push_toast(state, "悬浮球菜单", "点击了「菜单」卫星按钮");
                        }
                        "orb:toast" => {
                            state.vars.insert("orb.open".into(), "false".into());
                            push_toast(state, "悬浮球通知", "这是一条由悬浮球触发的通知");
                        }
                        _ => {
                            state.vars.insert("orb.open".into(), "false".into());
                            state.dark = !state.dark;
                        }
                    }
                }
                let _ = id;
            }
        }
    }

    fn draw_media(&mut self, painter: &mut Painter, state: &mut UiState, _w: f32, h: f32) {
        let pal = pal(state);
        let card_w = 268.0;
        let card_h = 62.0;
        let x = 18.0;
        let y = h - card_h - 18.0;
        painter.rect(x, y, card_w, card_h, 18.0, pal.card);
        painter.stroke(x, y, card_w, card_h, 18.0, 1.0, pal.card_border);

        // Album tile with three rotating dots.
        let art = (x + 10.0, y + 9.0, 44.0, 44.0);
        painter.rect(art.0, art.1, art.2, art.3, 12.0, pal.accent);
        let time = state.time;
        let spin = time * if self.media_playing { 0.9 } else { 0.0 };
        for k in 0..3 {
            let a = spin + k as f32 * 2.094;
            let px = art.0 + art.2 * 0.5 + a.cos() * 12.0;
            let py = art.1 + art.3 * 0.5 + a.sin() * 12.0;
            painter.rect(px - 5.0, py - 5.0, 10.0, 10.0, 5.0, pal.on_accent);
        }
        painter.rect(
            art.0 + art.2 * 0.5 - 4.0,
            art.1 + art.3 * 0.5 - 4.0,
            8.0,
            8.0,
            4.0,
            pal.surface,
        );

        let titles = ["Aurora Drift", "Glass Horizon", "Paper Planes"];
        let title = titles[(self.media_track.rem_euclid(3)) as usize];
        let text_x = art.0 + art.2 + 10.0;
        painter.text(text_x, y + 11.0, title, 13, true, pal.text);
        painter.text(
            text_x,
            y + 29.0,
            &format!("better-rsui audio · {} of 3", self.media_track.rem_euclid(3) + 1),
            10,
            false,
            pal.muted,
        );

        // Equaliser strip along the bottom edge.
        let bars = 14;
        for b in 0..bars {
            let bx = text_x + b as f32 * 9.0;
            let phase = time * 5.0 + b as f32 * 0.7;
            let amp = if self.media_playing {
                0.25 + 0.75 * (phase.sin() * 0.5 + 0.5).powi(2)
            } else {
                0.14
            };
            let bar_h = 2.0 + amp * 5.0;
            let color = if b < bars / 2 { pal.accent } else { pal.muted };
            painter.rect(bx, y + card_h - 8.0 - bar_h, 5.0, bar_h, 2.0, color);
        }

        // Play / pause button.
        let bcx = x + card_w - 26.0;
        let bcy = y + card_h * 0.5;
        let button = (bcx - 17.0, bcy - 17.0, 34.0, 34.0);
        let btn_hit = hit(state, button.0, button.1, button.2, button.3);
        painter.rect(button.0, button.1, button.2, button.3, 17.0, pal.accent);
        if self.media_playing {
            for dx in [-3.5_f32, 1.0] {
                painter.rect(
                    bcx + dx - 1.8,
                    bcy - 6.0,
                    3.6,
                    12.0,
                    1.0,
                    pal.on_accent,
                );
            }
        } else {
            painter.rect(bcx - 3.5, bcy - 6.0, 7.0, 12.0, 1.0, pal.on_accent);
        }
        if btn_hit {
            let next = !self.media_playing;
            self.media_playing = next;
            state.vars.insert("media.playing".into(), next.to_string());
        }
    }

    fn draw_hud(&mut self, painter: &mut Painter, state: &mut UiState, w: f32, h: f32) {
        let pal = pal(state);
        let card_w = 226.0;
        let card_h = 46.0;
        let x = w - card_w - 16.0;
        let y = 16.0;
        painter.rect(x, y, card_w, card_h, 15.0, pal.card);
        painter.stroke(x, y, card_w, card_h, 15.0, 1.0, pal.card_border);

        let avg = if self.history.is_empty() {
            0.0
        } else {
            self.history.iter().sum::<f32>() / self.history.len() as f32
        };
        let peak = self.history.iter().copied().fold(0.1_f32, f32::max);
        let fps = if avg > 0.01 { 1000.0 / avg } else { 0.0 };
        let dot = if avg < 12.0 {
            pal.success
        } else if avg < 24.0 {
            pal.warning
        } else {
            pal.danger
        };
        painter.rect(x + 11.5, y + card_h * 0.5 - 4.5, 9.0, 9.0, 4.5, dot);
        painter.text(
            x + 27.0,
            y + 10.0,
            &format!("{fps:.0} FPS · {avg:.2} ms"),
            12,
            true,
            pal.text,
        );
        painter.text(
            x + 27.0,
            y + 28.0,
            &format!("峰值 {peak:.1} ms · {} 帧 · {} 次点击", self.history.len(), state.clicks),
            10,
            false,
            pal.muted,
        );

        // Sparkline column chart.
        let chart_left = x + card_w - 74.0;
        let chart_bottom = y + card_h - 10.0;
        let count = self.history.len().min(22);
        for (index, ms) in self.history.iter().rev().take(count).enumerate().rev() {
            let bx = chart_left + index as f32 * 3.1;
            let bh = ((*ms / 33.0).clamp(0.08, 1.0)) * 24.0;
            let color = if *ms < 12.0 {
                pal.accent
            } else if *ms < 24.0 {
                pal.warning
            } else {
                pal.danger
            };
            painter.rect(bx, chart_bottom - bh, 2.0, bh, 1.0, color);
        }
        let _ = h;
    }

    fn draw_toasts(&mut self, painter: &mut Painter, state: &mut UiState, w: f32, h: f32) {
        let pal = pal(state);
        let life = 3.6;
        let time = state.time;
        self.toasts.retain(|item| time - item.born < life);
        for (index, item) in self.toasts.iter().enumerate() {
            let age = time - item.born;
            let enter = (age / 0.22).clamp(0.0, 1.0);
            let exit = ((life - age) / 0.5).clamp(0.0, 1.0);
            let alpha = enter.min(exit);
            let card_w = 320.0;
            let card_h = 54.0;
            let x = (w - card_w) * 0.5;
            let y = 62.0 + index as f32 * 62.0;
            let previous = painter.alpha;
            painter.alpha = previous * alpha;
            painter.rect(x, y, card_w, card_h, 15.0, pal.card);
            painter.stroke(x, y, card_w, card_h, 15.0, 1.0, pal.accent);
            painter.rect(x + 8.0, y + 10.0, 4.0, 34.0, 2.0, pal.success);
            painter.text(x + 22.0, y + 13.0, &item.title, 13, true, pal.text);
            painter.text(x + 22.0, y + 33.0, &item.body, 11, false, pal.muted);
            painter.alpha = previous;
        }
        let _ = h;
    }
}

fn push_toast(state: &mut UiState, title: &str, body: &str) {
    let seq = state
        .vars
        .get("toast.seq")
        .and_then(|v| v.parse::<f64>().ok())
        .unwrap_or(0.0)
        + 1.0;
    state.vars.insert("toast.seq".into(), seq.to_string());
    state.vars.insert("toast.title".into(), title.to_owned());
    state.vars.insert("toast.last".into(), body.to_owned());
}

fn main() {
    let (width, height) = std::env::var("RSUI_CORE_SIZE")
        .ok()
        .and_then(|spec| {
            let (w, h) = spec.trim().split_once(['x', 'X'])?;
            Some((w.trim().parse::<u32>().ok()?, h.trim().parse::<u32>().ok()?))
        })
        .unwrap_or((1360, 720));

    let Some(mut app) = EngineApp::new(
        "better-rsui · Showcase Engine",
        width,
        height,
    ) else {
        eprintln!("engine: failed to create window/GPU");
        std::process::exit(1);
    };
    eprintln!("engine: {}", app.adapter_info());

    // Seed the shared variable map (mirrors the 0.1.0 showcase initial state).
    app.state
        .vars
        .insert("load".into(), "55".into());
    app.state.vars.insert("query".into(), String::new());
    app.state.vars.insert("clicks".into(), "0".into());
    app.state.vars.insert("media.playing".into(), "true".into());
    app.state.vars.insert("media.track".into(), "0".into());
    app.state.vars.insert("orb.open".into(), "false".into());
    app.state.vars.insert("toast.seq".into(), "0".into());
    app.state.vars.insert("toast.last".into(), String::new());
    app.state
        .vars
        .insert("toast.title".into(), "better-rsui".into());

    let pages: [(&str, String); 6] = [
        ("home", HOME_XML.to_owned()),
        ("theme", THEME_XML.to_owned()),
        ("motion", MOTION_XML.to_owned()),
        ("heavy", heavy_xml()),
        ("plugins", PLUGINS_XML.to_owned()),
        ("studio", STUDIO_XML.to_owned()),
    ];
    for (name, xml) in pages {
        if let Err(error) = app.page(name, &xml) {
            eprintln!("engine: page `{name}` skipped: {error}");
        }
    }

    if let Ok(name) = std::env::var("RSUI_CORE_PAGE") {
        app.show(&name);
    } else {
        app.show("home");
    }
    if std::env::var("RSUI_CORE_LIGHT").is_ok() {
        app.state.dark = false;
    }

    let mut overlay = ShowcaseOverlay::new();
    app.overlay = Some(Box::new(move |painter, state, w, h, _time| {
        overlay.draw(painter, state, w, h);
    }));

    let stats = app.run();
    println!(
        "engine: frames={} elapsed_ms={} avg_cpu_frame_ms={:.3} avg_present_ms={:.3} ui_ms={:.3} gpu_ms={:.3} [atlas={:.3} write={:.3} pass={:.3} submit={:.3}] rects={:.0} texts={:.0} hovers={} clicks={} navigations={}",
        stats.frames,
        stats.elapsed_ms,
        stats.avg_cpu_frame_ms,
        stats.avg_present_ms,
        stats.avg_ui_ms,
        stats.avg_gpu_ms,
        stats.avg_atlas_ms,
        stats.avg_write_ms,
        stats.avg_pass_ms,
        stats.avg_submit_ms,
        stats.avg_rects,
        stats.avg_texts,
        stats.hovers,
        stats.clicks,
        stats.navigations
    );
}
