//! WS08 高级动画引擎（engine-only，不依赖 egui / eframe）。
//!
//! 本模块把转场、缓动、弹簧与预装元素动效组织成纯计算逻辑，供引擎主循环与
//! XML 声明读取：
//!
//! - [`Easing`]：linear / smooth / ease-out-cubic / ease-out-back / spring（静态近似）；
//!   状态化弹簧直接复用 [`crate::animation::Spring`]。
//! - [`Transition`]：`slide | fade | fly | twist | zoom` 五种页面转场；
//!   其中 `Twist` 即“标签页从右下角扭曲飞出”：缩放 + 旋转 + 斜切 + 位移组合，
//!   默认 0.28–0.35s ease-out。
//! - [`MotionEffect`]：预装五种元素/页面动效（入场、按钮按压、卡片悬停抬升、
//!   Toast 滑入、滑块动效）。
//! - [`Transform`]：描述符级 2D 变换（位移 / 缩放 / 旋转 / 斜切 / 透明度）。
//! - [`AnimationSpec`]：从 XML 节点解析 `transition="…"`、`animate="…"`、
//!   `duration="…"`（兼容 `animation_ms`、`easing="…"`）。
//!
//! # 已知边界
//! 当前自研 painter 的实例缓冲尚未支持 GPU 级矩阵变换，因此本模块先产出完整
//! [`Transform`] 描述符；引擎主循环已落地透明度与位移两类分量，缩放 / 旋转 /
//! 斜切分量随 painter 变换管线补齐后直接生效（见 CHANGES.md「已知问题」）。

use crate::Node;

// ---------------------------------------------------------------------------
// 缓动函数（边界值已在单测中覆盖）
// ---------------------------------------------------------------------------

/// 线性插值。
#[must_use]
pub fn lerp(start: f32, end: f32, progress: f32) -> f32 {
    start + (end - start) * progress
}

/// Cubic 缓动：起步快、收尾软着陆。
#[must_use]
pub fn ease_out_cubic(progress: f32) -> f32 {
    let t = progress.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// Hermite 缓动：两端速度均为零。
#[must_use]
pub fn smooth_step(progress: f32) -> f32 {
    let t = progress.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// 轻微过冲后落定，给“弹出”类动画提供回弹 snap。
#[must_use]
pub fn ease_out_back(progress: f32) -> f32 {
    let t = progress.clamp(0.0, 1.0);
    const C1: f32 = 1.701_58;
    const C3: f32 = C1 + 1.0;
    let u = t - 1.0;
    1.0 + C3 * u * u * u + C1 * u * u
}

/// 弹跳缓出（用于掉落类动效）。
#[must_use]
pub fn ease_out_bounce(progress: f32) -> f32 {
    let t = progress.clamp(0.0, 1.0);
    const N1: f32 = 7.5625;
    const D1: f32 = 2.75;
    if t < 1.0 / D1 {
        N1 * t * t
    } else if t < 2.0 / D1 {
        let u = t - 1.5 / D1;
        N1 * u * u + 0.75
    } else if t < 2.5 / D1 {
        let u = t - 2.25 / D1;
        N1 * u * u + 0.9375
    } else {
        let u = t - 2.625 / D1;
        N1 * u * u + 0.984_375
    }
}

// ---------------------------------------------------------------------------
// 缓动枚举
// ---------------------------------------------------------------------------

/// 命名缓动，可由 XML `easing="…"` 解析（大小写不敏感）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Easing {
    /// 匀速。
    Linear,
    /// 两端零速度（smooth step）。
    #[default]
    Smooth,
    /// 三次方缓出。
    OutCubic,
    /// 带回弹过冲的缓出。
    OutBack,
    /// 弹簧缓动（静态近似：复用 `OutBack`；状态化弹簧见 [`crate::animation::Spring`]）。
    Spring,
}

impl Easing {
    /// 解析缓动名；未知值回退 [`Easing::Smooth`]。
    #[must_use]
    pub fn parse(input: &str) -> Self {
        match input.trim().to_ascii_lowercase().as_str() {
            "linear" | "line" | "none" => Self::Linear,
            "smooth" | "smoothstep" | "smooth-step" | "hermite" => Self::Smooth,
            "out-cubic" | "ease-out-cubic" | "cubic" | "ease-out" | "out" => Self::OutCubic,
            "out-back" | "ease-out-back" | "back" => Self::OutBack,
            "spring" | "springy" | "overshoot" => Self::Spring,
            _ => Self::Smooth,
        }
    }

    /// 规范名。
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Linear => "linear",
            Self::Smooth => "smooth",
            Self::OutCubic => "out-cubic",
            Self::OutBack => "out-back",
            Self::Spring => "spring",
        }
    }

    /// 应用缓动，输入输出均钳制在 `0..=1`。
    #[must_use]
    pub fn apply(self, progress: f32) -> f32 {
        match self {
            Self::Linear => progress.clamp(0.0, 1.0),
            Self::Smooth => smooth_step(progress),
            Self::OutCubic => ease_out_cubic(progress),
            Self::OutBack | Self::Spring => ease_out_back(progress),
        }
    }
}

// ---------------------------------------------------------------------------
// 2D 变换描述符
// ---------------------------------------------------------------------------

/// 描述一个元素在动画某一时刻的 2D 变换；`t = 1` 时必须回到恒等变换。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Transform {
    /// 水平位移（物理像素，负方向朝左）。
    pub dx: f32,
    /// 垂直位移（物理像素，负方向朝上）。
    pub dy: f32,
    /// 等比缩放（1.0 为原尺寸）。
    pub scale: f32,
    /// 旋转角（弧度，逆时针为正）。
    pub rotation: f32,
    /// 斜切系数（skew，0 为无斜切）。
    pub skew: f32,
    /// 透明度乘数（0..=1）。
    pub alpha: f32,
}

impl Transform {
    /// 恒等变换。
    #[must_use]
    pub fn identity() -> Self {
        Self {
            dx: 0.0,
            dy: 0.0,
            scale: 1.0,
            rotation: 0.0,
            skew: 0.0,
            alpha: 1.0,
        }
    }
}

// ---------------------------------------------------------------------------
// 页面转场
// ---------------------------------------------------------------------------

/// 页面 / 标签转场预设。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Transition {
    /// 无动画，直接出现。
    #[default]
    None,
    /// 原地交叉淡入。
    Fade,
    /// 整体滑入。
    Slide,
    /// 从右侧边缘飞入。
    Fly,
    /// 从右下角扭转、挤压、飞出后展开归位（macOS 启动风格）。
    Twist,
    /// 由 132% 缩放回原尺寸。
    Zoom,
}

impl Transition {
    /// 解析转场名；主名 `slide | fade | fly | twist | zoom`，另带少量别名。
    /// 未知值回退 [`Transition::None`]。
    #[must_use]
    pub fn parse(input: &str) -> Self {
        match input.trim().to_ascii_lowercase().as_str() {
            "" | "none" | "off" | "instant" => Self::None,
            "fade" | "crossfade" | "dissolve" => Self::Fade,
            "slide" | "slide-up" | "slideup" | "up" | "slide-down" | "slidedown"
            | "down" => Self::Slide,
            "fly" | "fly-out" | "flyout" | "fly-right" | "right" => Self::Fly,
            "twist" | "genie" | "mac" | "launch" | "swirl" | "tumble" => Self::Twist,
            "zoom" | "zoom-out" | "scale" | "pop" => Self::Zoom,
            _ => Self::None,
        }
    }

    /// 规范名。
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Fade => "fade",
            Self::Slide => "slide",
            Self::Fly => "fly",
            Self::Twist => "twist",
            Self::Zoom => "zoom",
        }
    }

    /// 默认时长（毫秒）。Twist/Fly 落在 0.28–0.35s 区间。
    #[must_use]
    pub fn default_ms(self) -> u64 {
        match self {
            Self::None => 0,
            Self::Fade => 200,
            Self::Slide => 260,
            Self::Fly => 320,
            Self::Twist => 320,
            Self::Zoom => 240,
        }
    }

    /// 所有内置转场（展示顺序）。
    #[must_use]
    pub fn all() -> &'static [Transition] {
        &[
            Self::Fade,
            Self::Slide,
            Self::Fly,
            Self::Twist,
            Self::Zoom,
        ]
    }

    /// 计算转场在进度 `t ∈ 0..1` 时的变换描述符。
    ///
    /// `w` / `h` 为元素所在矩形尺寸（物理像素）；`t = 1` 恒为恒等变换。
    #[must_use]
    pub fn transform(self, t: f32, w: f32, h: f32) -> Transform {
        let t = t.clamp(0.0, 1.0);
        let e = ease_out_cubic(t);
        let w = w.max(1.0);
        let h = h.max(1.0);
        match self {
            Self::None => Transform::identity(),
            Self::Fade => Transform {
                alpha: t,
                ..Transform::identity()
            },
            Self::Slide => Transform {
                dy: (1.0 - e) * h * 0.40,
                alpha: t,
                ..Transform::identity()
            },
            Self::Fly => Transform {
                dx: (1.0 - e) * w * 0.35,
                scale: lerp(0.85, 1.0, e),
                alpha: (t * 2.0).clamp(0.0, 1.0),
                ..Transform::identity()
            },
            Self::Twist => twist_transform(t, w, h),
            Self::Zoom => Transform {
                scale: lerp(1.32, 1.0, e),
                alpha: (t * 2.4).clamp(0.0, 1.0),
                ..Transform::identity()
            },
        }
    }

    /// 转场伴随的透明度乘数。
    #[must_use]
    pub fn fade_alpha(self, t: f32) -> f32 {
        self.transform(t, 1.0, 1.0).alpha
    }
}

/// “标签页从右下角扭曲飞出”：缩放 + 旋转 + 斜切 + 位移组合。
///
/// 锚点取元素矩形右下角；起点元素被压到 55%、转过约 1.15 rad、带 0.18 斜切，
/// 随 ease-out 展开归位。
#[must_use]
fn twist_transform(t: f32, w: f32, h: f32) -> Transform {
    let t = t.clamp(0.0, 1.0);
    let e = ease_out_cubic(t);
    let eb = ease_out_back(t);
    let scale = lerp(0.55, 1.0, eb);
    let rotation = (1.0 - e) * 1.15;
    let skew = (1.0 - e) * 0.18;
    // 左上角相对锚点 (w, h) 的向量，经缩放 + 旋转后贴回锚点。
    let rel_x = -w;
    let rel_y = -h;
    let (sin, cos) = rotation.sin_cos();
    let rx = scale * (rel_x * cos - rel_y * sin);
    let ry = scale * (rel_x * sin + rel_y * cos);
    Transform {
        dx: rx + w,
        dy: ry + h,
        scale,
        rotation,
        skew,
        alpha: (t * 3.0).clamp(0.0, 1.0),
    }
}

// ---------------------------------------------------------------------------
// 预装元素 / 页面动效
// ---------------------------------------------------------------------------

/// 预装动效：入场、按钮按压、卡片悬停抬升、Toast 滑入、滑块动效。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MotionEffect {
    /// 页面 / 元素入场：上浮 + 淡入。
    #[default]
    Entrance,
    /// 按钮按压：轻微缩小并下沉。
    ButtonPress,
    /// 卡片悬停抬升：上浮 + 微微放大。
    CardHoverLift,
    /// Toast 滑入：从下方滑入并淡入。
    ToastSlideIn,
    /// 滑块动效：悬停 / 拖动时滑块放大。
    SliderKnob,
}

impl MotionEffect {
    /// 解析动效名；未知值回 [`MotionEffect::Entrance`]。
    #[must_use]
    pub fn parse(input: &str) -> Self {
        match input.trim().to_ascii_lowercase().as_str() {
            "entrance" | "enter" | "in" | "appear" | "intro" => Self::Entrance,
            "press" | "button-press" | "buttonpress" | "active" | "click" => Self::ButtonPress,
            "lift" | "card-hover" | "cardhover" | "card-hover-lift" | "hover-lift"
            | "hover" | "raise" => Self::CardHoverLift,
            "toast" | "toast-in" | "toastin" | "toast-slide-in" | "slide-in" | "slidein"
            | "notify" => Self::ToastSlideIn,
            "slider" | "knob" | "slider-knob" | "sliderknob" | "thumb" => Self::SliderKnob,
            _ => Self::Entrance,
        }
    }

    /// 规范名。
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Entrance => "entrance",
            Self::ButtonPress => "button-press",
            Self::CardHoverLift => "card-hover-lift",
            Self::ToastSlideIn => "toast-slide-in",
            Self::SliderKnob => "slider-knob",
        }
    }

    /// 默认时长（毫秒）。
    #[must_use]
    pub fn default_ms(self) -> u64 {
        match self {
            Self::Entrance => 240,
            Self::ButtonPress => 140,
            Self::CardHoverLift => 180,
            Self::ToastSlideIn => 260,
            Self::SliderKnob => 200,
        }
    }

    /// 所有预装动效（展示顺序）。
    #[must_use]
    pub fn all() -> &'static [MotionEffect] {
        &[
            Self::Entrance,
            Self::ButtonPress,
            Self::CardHoverLift,
            Self::ToastSlideIn,
            Self::SliderKnob,
        ]
    }

    /// 该动效默认使用的缓动。
    #[must_use]
    pub fn easing(self) -> Easing {
        match self {
            Self::Entrance => Easing::OutCubic,
            Self::ButtonPress => Easing::OutCubic,
            Self::CardHoverLift => Easing::OutCubic,
            Self::ToastSlideIn => Easing::OutBack,
            Self::SliderKnob => Easing::Spring,
        }
    }

    /// 计算动效在进度 `p ∈ 0..1` 时的变换描述符。
    ///
    /// 按压 / 悬停 / 滑块类动效的 `p = 1` 表示“激活态”；入场 / 滑入类
    /// `p = 1` 归位恒等。
    #[must_use]
    pub fn transform(self, p: f32) -> Transform {
        let p = p.clamp(0.0, 1.0);
        match self {
            Self::Entrance => {
                let e = ease_out_cubic(p);
                Transform {
                    dy: (1.0 - e) * 16.0,
                    alpha: p,
                    ..Transform::identity()
                }
            }
            Self::ButtonPress => Transform {
                scale: 1.0 - 0.04 * p,
                dy: 1.0 * p,
                alpha: 1.0,
                ..Transform::identity()
            },
            Self::CardHoverLift => Transform {
                dy: -4.0 * p,
                scale: 1.0 + 0.02 * p,
                alpha: 1.0,
                ..Transform::identity()
            },
            Self::ToastSlideIn => {
                let eb = ease_out_back(p);
                Transform {
                    dy: (1.0 - eb) * 24.0,
                    alpha: p,
                    ..Transform::identity()
                }
            }
            Self::SliderKnob => Transform {
                scale: 1.0 + 0.12 * p,
                alpha: 1.0,
                ..Transform::identity()
            },
        }
    }
}

// ---------------------------------------------------------------------------
// XML 声明解析
// ---------------------------------------------------------------------------

/// 从 XML 节点解析出的动画规格：转场 + 缓动 + 动效 + 时长。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnimationSpec {
    /// 页面转场预设。
    pub transition: Transition,
    /// 缓动。
    pub easing: Easing,
    /// 元素级预装动效（页面根节点通常为 `None`）。
    pub effect: Option<MotionEffect>,
    /// 时长（毫秒）。
    pub duration_ms: u64,
}

impl AnimationSpec {
    /// 读取节点上的 `transition` / `animation`、`animate`、`easing`、
    /// `duration` / `animation_ms` 属性。
    ///
    /// - 转场：`transition="…"`，缺省回退 `animation="…"`。
    /// - 动效：`animate="…"`。
    /// - 缓动：`easing="…"`。
    /// - 时长：`duration="…"`（`320` / `320ms` / `0.32s` 均可），
    ///   缺省回退 `animation_ms`，再缺省用转场 / 动效默认值。
    #[must_use]
    pub fn from_node(node: &Node) -> Self {
        let transition = node
            .attr("transition")
            .or_else(|| node.attr("animation"))
            .map(Transition::parse)
            .unwrap_or(Transition::None);
        let effect = node
            .attr("animate")
            .map(MotionEffect::parse);
        let easing = node
            .attr("easing")
            .map(Easing::parse)
            .unwrap_or_else(|| {
                effect
                    .map(MotionEffect::easing)
                    .unwrap_or(Easing::OutCubic)
            });
        let duration_attr = node.attr("duration").or_else(|| node.attr("animation_ms"));
        let fallback = effect
            .map(MotionEffect::default_ms)
            .unwrap_or_else(|| transition.default_ms());
        let duration_ms = parse_duration_ms(duration_attr, fallback);
        Self {
            transition,
            easing,
            effect,
            duration_ms,
        }
    }
}

/// 解析时长属性：支持 `320`（毫秒）、`320ms`、`0.32s`；
/// 纯数值且 `≤ 10` 时按秒解释，否则按毫秒。非法值回退 `default`。
#[must_use]
pub fn parse_duration_ms(raw: Option<&str>, default: u64) -> u64 {
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return default;
    };
    let (number, unit) = if let Some(rest) = raw.strip_suffix("ms") {
        (rest.trim(), Unit::Ms)
    } else if let Some(rest) = raw.strip_suffix('s') {
        (rest.trim(), Unit::Sec)
    } else {
        (raw, Unit::Auto)
    };
    let Ok(value) = number.parse::<f32>() else {
        return default;
    };
    let ms = match unit {
        Unit::Ms => value,
        Unit::Sec => value * 1000.0,
        Unit::Auto => {
            if value <= 10.0 {
                value * 1000.0
            } else {
                value
            }
        }
    };
    (ms.max(0.0).min(10_000.0) as u64).max(if default == 0 { 0 } else { 1 })
}

enum Unit {
    Ms,
    Sec,
    Auto,
}

// ---------------------------------------------------------------------------
// 转场时钟（引擎主循环持有，不藏全局状态）
// ---------------------------------------------------------------------------

/// 一次转场的计时状态：按标签区分目标，首帧不播放。
#[derive(Clone, Debug)]
pub struct TransitionClock {
    tag: String,
    started: f32,
    duration: f32,
}

impl TransitionClock {
    /// 启动一个转场时钟。`duration_ms` 为 0 时视为恒长动画（progress 恒为 0）。
    #[must_use]
    pub fn start(tag: &str, now: f32, duration_ms: u64) -> Self {
        Self {
            tag: tag.to_owned(),
            started: now,
            duration: duration_ms as f32 / 1000.0,
        }
    }

    /// 目标标签。
    #[must_use]
    pub fn tag(&self) -> &str {
        &self.tag
    }

    /// 返回当前进度 `Some(p ∈ 0..1)`；已落定则返回 `None`。
    #[must_use]
    pub fn progress(&self, now: f32) -> Option<f32> {
        if self.duration <= 0.0 {
            return Some(0.0);
        }
        let elapsed = now - self.started;
        if elapsed >= self.duration {
            None
        } else {
            Some((elapsed / self.duration).clamp(0.0, 1.0))
        }
    }
}

// ---------------------------------------------------------------------------
// 单元测试：缓动边界值 + 解析 + 变换恒等性
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NodeKind;

    fn make_node(attrs: &[(&str, &str)]) -> Node {
        let map: std::collections::BTreeMap<String, String> = attrs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        Node::compiled(NodeKind::Column, map, Vec::new(), String::new(), 0)
    }

    #[test]
    fn easing_boundary_values_are_clamped() {
        assert_eq!(ease_out_cubic(-1.0), 0.0);
        assert_eq!(ease_out_cubic(2.0), 1.0);
        assert_eq!(ease_out_cubic(0.0), 0.0);
        assert_eq!(ease_out_cubic(1.0), 1.0);
        assert_eq!(smooth_step(0.5), 0.5);
        assert!((ease_out_back(0.0)).abs() < 0.01);
        assert!((ease_out_back(1.0) - 1.0).abs() < 0.001);
        assert!((ease_out_bounce(1.0) - 1.0).abs() < 0.01);
        // OutBack 在中段应有过冲。
        assert!(ease_out_back(0.7) > 1.0);
    }

    #[test]
    fn easing_enum_parses_round_trip() {
        for easing in [
            Easing::Linear,
            Easing::Smooth,
            Easing::OutCubic,
            Easing::OutBack,
            Easing::Spring,
        ] {
            assert_eq!(Easing::parse(easing.name()), easing);
        }
        assert_eq!(Easing::parse("cubic"), Easing::OutCubic);
        assert_eq!(Easing::parse("spring"), Easing::Spring);
        assert_eq!(Easing::parse("nope"), Easing::Smooth);
        assert!((Easing::OutCubic.apply(0.0) - 0.0).abs() < 1e-6);
        assert!((Easing::OutCubic.apply(1.0) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn transitions_parse_and_have_durations() {
        for preset in Transition::all() {
            assert_eq!(Transition::parse(preset.name()), *preset);
            assert!(preset.default_ms() > 0);
        }
        assert_eq!(Transition::parse("twist"), Transition::Twist);
        assert_eq!(Transition::parse("genie"), Transition::Twist);
        assert_eq!(Transition::parse("slide-up"), Transition::Slide);
        assert_eq!(Transition::parse("zoom"), Transition::Zoom);
        assert_eq!(Transition::parse("nope"), Transition::None);
        // Twist/Fly 落在 0.28–0.35s 区间。
        assert!((280..=350).contains(&Transition::Twist.default_ms()));
        assert!((280..=350).contains(&Transition::Fly.default_ms()));
    }

    #[test]
    fn every_transition_settles_to_identity() {
        let rect_w = 400.0;
        let rect_h = 300.0;
        for preset in Transition::all() {
            let t1 = preset.transform(1.0, rect_w, rect_h);
            assert!((t1.dx).abs() < 0.01, "{preset:?} dx={}", t1.dx);
            assert!((t1.dy).abs() < 0.01, "{preset:?} dy={}", t1.dy);
            assert!((t1.scale - 1.0).abs() < 0.01, "{preset:?} scale={}", t1.scale);
            assert!((t1.rotation).abs() < 0.01, "{preset:?} rot={}", t1.rotation);
            assert!((t1.skew).abs() < 0.01, "{preset:?} skew={}", t1.skew);
            assert!((t1.alpha - 1.0).abs() < 0.01, "{preset:?} alpha={}", t1.alpha);
            assert_eq!(preset.fade_alpha(1.0), 1.0);
        }
    }

    #[test]
    fn twist_pulls_content_toward_bottom_right_at_start() {
        let rect = (400.0, 300.0);
        let start = Transition::Twist.transform(0.0, rect.0, rect.1);
        // 起点：缩小、旋转、斜切，且左上角被拉向右下角锚点方向。
        assert!(start.scale < 1.0);
        assert!(start.rotation.abs() > 0.5);
        assert!(start.skew.abs() > 0.05);
        assert!(start.dx > 0.0 && start.dy > 0.0);
        let mid = Transition::Twist.transform(0.5, rect.0, rect.1);
        assert!(mid.scale > start.scale);
        assert!(mid.rotation.abs() < start.rotation.abs());
    }

    #[test]
    fn motion_effects_parse_round_trip() {
        for effect in [
            MotionEffect::Entrance,
            MotionEffect::ButtonPress,
            MotionEffect::CardHoverLift,
            MotionEffect::ToastSlideIn,
            MotionEffect::SliderKnob,
        ] {
            assert_eq!(MotionEffect::parse(effect.name()), effect);
            assert!(effect.default_ms() > 0);
        }
        assert_eq!(MotionEffect::parse("toast"), MotionEffect::ToastSlideIn);
        assert_eq!(MotionEffect::parse("knob"), MotionEffect::SliderKnob);
        assert_eq!(MotionEffect::parse("nope"), MotionEffect::Entrance);
    }

    #[test]
    fn motion_effect_transforms_are_bounded() {
        for effect in MotionEffect::all() {
            let t0 = effect.transform(0.0);
            let t1 = effect.transform(1.0);
            assert!(t0.scale.is_finite() && t1.scale.is_finite());
            assert!((t0.alpha).clamp(0.0, 1.0) == t0.alpha);
            assert!((t1.alpha).clamp(0.0, 1.0) == t1.alpha);
            assert!(t1.scale > 0.8 && t1.scale < 1.2);
        }
        // 入场 / Toast 归位后位移为 0、透明度为 1。
        let entrance = MotionEffect::Entrance.transform(1.0);
        assert_eq!(entrance.dy, 0.0);
        assert_eq!(entrance.alpha, 1.0);
        let toast = MotionEffect::ToastSlideIn.transform(1.0);
        assert_eq!(toast.dy, 0.0);
        assert_eq!(toast.alpha, 1.0);
    }

    #[test]
    fn duration_parses_ms_suffix_seconds_and_auto() {
        assert_eq!(parse_duration_ms(Some("320"), 260), 320);
        assert_eq!(parse_duration_ms(Some("320ms"), 260), 320);
        assert_eq!(parse_duration_ms(Some("0.32s"), 260), 320);
        assert_eq!(parse_duration_ms(Some("0.28"), 260), 280);
        assert_eq!(parse_duration_ms(Some("nope"), 260), 260);
        assert_eq!(parse_duration_ms(None, 0), 0);
        assert_eq!(parse_duration_ms(Some("99999"), 260), 10_000);
    }

    #[test]
    fn spec_reads_xml_attributes() {
        let spec_node = make_node(&[
            ("transition", "twist"),
            ("animate", "toast"),
            ("easing", "out-back"),
            ("duration", "0.32s"),
        ]);
        let spec = AnimationSpec::from_node(&spec_node);
        assert_eq!(spec.transition, Transition::Twist);
        assert_eq!(spec.effect, Some(MotionEffect::ToastSlideIn));
        assert_eq!(spec.easing, Easing::OutBack);
        assert_eq!(spec.duration_ms, 320);

        let plain = make_node(&[("animation", "zoom"), ("animation_ms", "240")]);
        let spec = AnimationSpec::from_node(&plain);
        assert_eq!(spec.transition, Transition::Zoom);
        assert_eq!(spec.duration_ms, 240);
        assert_eq!(spec.effect, None);

        let empty = make_node(&[]);
        let spec = AnimationSpec::from_node(&empty);
        assert_eq!(spec.transition, Transition::None);
        assert_eq!(spec.duration_ms, 0);
    }

    #[test]
    fn clock_reports_progress_then_settles() {
        let clock = TransitionClock::start("home", 0.0, 320);
        assert_eq!(clock.tag(), "home");
        assert_eq!(clock.progress(0.0), Some(0.0));
        assert_eq!(clock.progress(0.16), Some(0.5));
        assert_eq!(clock.progress(0.32), None);
        assert_eq!(clock.progress(0.5), None);
        let instant = TransitionClock::start("x", 1.0, 0);
        assert_eq!(instant.progress(1.0), Some(0.0));
    }
}
