use crate::{Error, Node, Result};

/// An sRGBA color parsed from XML or supplied by Rust.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color(pub [u8; 4]);

impl Color {
    /// Creates an opaque RGB color.
    #[must_use]
    pub const fn rgb(red: u8, green: u8, blue: u8) -> Self {
        Self([red, green, blue, 255])
    }

    /// Creates an sRGBA color.
    #[must_use]
    pub const fn rgba(red: u8, green: u8, blue: u8, alpha: u8) -> Self {
        Self([red, green, blue, alpha])
    }

    /// Parses `#RGB`, `#RGBA`, `#RRGGBB` or `#RRGGBBAA`.
    ///
    /// # Errors
    /// Returns a validation error when the prefix, length or hexadecimal digits are invalid.
    pub fn parse(input: &str) -> Result<Self> {
        let hex = input
            .trim()
            .strip_prefix('#')
            .ok_or_else(|| Error::Validation {
                source_name: "theme".into(),
                line: 1,
                message: format!("color `{input}` must start with #"),
            })?;
        let normalized = match hex.len() {
            3 | 4 => {
                let mut expanded = String::with_capacity(hex.len() * 2);
                for character in hex.chars() {
                    expanded.push(character);
                    expanded.push(character);
                }
                expanded
            }
            6 | 8 => hex.to_owned(),
            _ => return Err(invalid_color(input)),
        };
        if !normalized.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(invalid_color(input));
        }
        let channel = |index: usize| -> Result<u8> {
            u8::from_str_radix(&normalized[index..index + 2], 16).map_err(|_| invalid_color(input))
        };
        Ok(Self([
            channel(0)?,
            channel(2)?,
            channel(4)?,
            if normalized.len() == 8 {
                channel(6)?
            } else {
                255
            },
        ]))
    }

    /// Returns the same color with a new alpha channel.
    #[must_use]
    pub const fn with_alpha(self, alpha: u8) -> Self {
        Self([self.0[0], self.0[1], self.0[2], alpha])
    }

    /// Perceptual luminance in `0..=255`.
    #[must_use]
    pub fn luminance(self) -> f32 {
        0.2126 * f32::from(self.0[0]) + 0.7152 * f32::from(self.0[1]) + 0.0722 * f32::from(self.0[2])
    }
}

fn invalid_color(input: &str) -> Error {
    Error::Validation {
        source_name: "theme".into(),
        line: 1,
        message: format!("invalid color `{input}`"),
    }
}

/// Which palette family is active. `Auto` follows the operating system.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ThemeMode {
    /// Follow the OS light/dark preference.
    #[default]
    Auto,
    /// Always use the light palette.
    Light,
    /// Always use the dark palette.
    Dark,
}

impl ThemeMode {
    /// Parses `auto`, `light` or `dark`.
    #[must_use]
    pub fn parse(input: &str) -> Self {
        match input.trim().to_ascii_lowercase().as_str() {
            "light" | "day" | "white" => Self::Light,
            "dark" | "night" | "black" => Self::Dark,
            _ => Self::Auto,
        }
    }

    /// Whether the other mode is selected when toggling.
    #[must_use]
    pub fn flipped(self) -> Self {
        match self {
            Self::Light => Self::Dark,
            _ => Self::Light,
        }
    }

    /// Canonical lowercase name: `auto`, `light` or `dark`.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }
}

/// Automatic text-outline policy. `Auto` is the default, so text stays legible
/// on top of videos, photos and blurred desktops; it is only switched off when
/// a document or the Rust code explicitly asks for it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Contrast {
    /// No outline; explicit opt-out.
    Off,
    /// Thin one-pixel outline around every glyph (default).
    #[default]
    Auto,
    /// Two-pixel halo for dense or very bright backgrounds.
    Strong,
}

impl Contrast {
    /// Parses `off`/`none`/`false`, `strong`/`hard`, otherwise `auto`.
    #[must_use]
    pub fn parse(input: &str) -> Self {
        match input.trim().to_ascii_lowercase().as_str() {
            "off" | "none" | "false" | "0" | "no" | "disabled" => Self::Off,
            "strong" | "hard" | "high" | "2" => Self::Strong,
            _ => Self::Auto,
        }
    }

    /// Whether glyph outlines are drawn at all.
    #[must_use]
    pub fn enabled(self) -> bool {
        !matches!(self, Self::Off)
    }

    /// Outline radius in logical pixels.
    #[must_use]
    pub fn radius(self) -> f32 {
        match self {
            Self::Off => 0.0,
            Self::Auto => 1.0,
            Self::Strong => 1.6,
        }
    }
}

/// Visual tokens shared by all built-in widgets.
#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    /// Window background.
    pub window: Color,
    /// Sidebar and secondary surface.
    pub surface: Color,
    /// Card and raised surface.
    pub elevated: Color,
    /// Primary text.
    pub text: Color,
    /// Secondary text.
    pub muted: Color,
    /// Main accent.
    pub accent: Color,
    /// Hover accent.
    pub accent_hover: Color,
    /// Text drawn on the accent color.
    pub on_accent: Color,
    /// Borders and separators.
    pub border: Color,
    /// Positive status.
    pub success: Color,
    /// Warning status.
    pub warning: Color,
    /// Error status.
    pub danger: Color,
    /// Default widget spacing in logical pixels.
    pub spacing: f32,
    /// Default corner radius in logical pixels.
    pub radius: f32,
    /// Default body font size in logical pixels.
    pub font_size: f32,
    /// Hover and press transition duration in milliseconds.
    pub animation_ms: u64,
    /// Automatic high-contrast glyph outline. Defaults to [`Contrast::Auto`].
    pub contrast: Contrast,
}

impl Theme {
    /// Modern low-contrast dark theme.
    #[must_use]
    pub fn dark() -> Self {
        Self {
            window: Color::rgb(12, 15, 23),
            surface: Color::rgb(18, 23, 34),
            elevated: Color::rgb(25, 31, 45),
            text: Color::rgb(237, 241, 248),
            muted: Color::rgb(145, 157, 177),
            accent: Color::rgb(113, 102, 255),
            accent_hover: Color::rgb(137, 128, 255),
            on_accent: Color::rgb(255, 255, 255),
            border: Color::rgb(44, 53, 72),
            success: Color::rgb(53, 207, 153),
            warning: Color::rgb(245, 181, 80),
            danger: Color::rgb(255, 105, 120),
            spacing: 12.0,
            radius: 12.0,
            font_size: 15.0,
            animation_ms: 140,
            contrast: Contrast::Auto,
        }
    }

    /// Clean light theme with the same geometry as [`Theme::dark`].
    #[must_use]
    pub fn light() -> Self {
        Self {
            window: Color::rgb(245, 247, 251),
            surface: Color::rgb(236, 240, 247),
            elevated: Color::rgb(255, 255, 255),
            text: Color::rgb(24, 29, 40),
            muted: Color::rgb(99, 110, 130),
            accent: Color::rgb(91, 76, 235),
            accent_hover: Color::rgb(108, 94, 248),
            on_accent: Color::rgb(255, 255, 255),
            border: Color::rgb(217, 223, 234),
            success: Color::rgb(22, 155, 105),
            warning: Color::rgb(186, 116, 12),
            danger: Color::rgb(207, 59, 78),
            ..Self::dark()
        }
    }

    /// Selects a theme by XML name.
    #[must_use]
    pub fn named(name: &str) -> Self {
        match name.to_ascii_lowercase().as_str() {
            "light" => Self::light(),
            _ => Self::dark(),
        }
    }

    /// Returns the palette for a concrete mode.
    #[must_use]
    pub fn for_mode(mode: ThemeMode, dark_system: bool) -> Self {
        match mode {
            ThemeMode::Light => Self::light(),
            ThemeMode::Dark => Self::dark(),
            ThemeMode::Auto => {
                if dark_system {
                    Self::dark()
                } else {
                    Self::light()
                }
            }
        }
    }

    /// Applies palette overrides declared as attributes on the root `<Ui>` node:
    /// `window`, `surface`, `elevated`, `text`, `muted`, `accent`, `accent_hover`,
    /// `on_accent`, `border`, `success`, `warning`, `danger`, `radius`,
    /// `spacing`, `font_size`, `animation_ms` and `contrast`.
    ///
    /// Invalid colors are ignored so a typo never breaks a running app.
    pub fn apply_node_overrides(&mut self, node: &Node) {
        let pairs: [(&str, &mut Color); 12] = [
            ("window", &mut self.window),
            ("surface", &mut self.surface),
            ("elevated", &mut self.elevated),
            ("text", &mut self.text),
            ("muted", &mut self.muted),
            ("accent", &mut self.accent),
            ("accent_hover", &mut self.accent_hover),
            ("on_accent", &mut self.on_accent),
            ("border", &mut self.border),
            ("success", &mut self.success),
            ("warning", &mut self.warning),
            ("danger", &mut self.danger),
        ];
        for (name, slot) in pairs {
            if let Some(value) = node.attr(name)
                && let Ok(color) = Color::parse(value)
            {
                *slot = color;
            }
        }
        if let Some(value) = node.attr("radius").and_then(|v| v.parse::<f32>().ok()) {
            self.radius = value;
        }
        if let Some(value) = node.attr("spacing").and_then(|v| v.parse::<f32>().ok()) {
            self.spacing = value;
        }
        if let Some(value) = node.attr("font_size").and_then(|v| v.parse::<f32>().ok()) {
            self.font_size = value;
        }
        if let Some(value) = node
            .attr("animation_ms")
            .and_then(|v| v.parse::<u64>().ok())
        {
            self.animation_ms = value;
        }
        if let Some(value) = node.attr("contrast") {
            self.contrast = Contrast::parse(value);
        }
    }

    /// Builds a theme from a root node: `theme="dark|light"` picks the base and
    /// the remaining palette attributes override individual tokens.
    #[must_use]
    pub fn from_root(node: &Node) -> (Self, ThemeMode) {
        let mode = node.attr("theme").map_or(ThemeMode::Dark, ThemeMode::parse);
        let mut theme = match mode {
            ThemeMode::Light => Self::light(),
            _ => Self::dark(),
        };
        theme.apply_node_overrides(node);
        (theme, mode)
    }

    /// Returns a copy whose window/surface tokens are translucent, so a window
    /// backdrop (acrylic, mica, blurred desktop) or a background image shows
    /// through the panels. `strength` is the window alpha in `0..=255`
    /// (e.g. `180`). Idempotent.
    #[must_use]
    pub fn translucent(mut self, strength: u8) -> Self {
        let strength = strength.max(60);
        let alpha = |color: Color, offset: i16| -> Color {
            let a = (i16::from(strength) + offset).clamp(40, 255) as u8;
            Color([color.0[0], color.0[1], color.0[2], a])
        };
        self.window = alpha(self.window, -10);
        self.surface = alpha(self.surface, 0);
        self.elevated = alpha(self.elevated, 8);
        self.border = Color([self.border.0[0], self.border.0[1], self.border.0[2], 96]);
        self
    }

    /// Returns a copy with the automatic glyph outline switched off.
    #[must_use]
    pub fn without_contrast(mut self) -> Self {
        self.contrast = Contrast::Off;
        self
    }
}

impl Default for Theme {
    fn default() -> Self {
        Self::dark()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_supported_hex_colors() {
        assert_eq!(Color::parse("#fff").unwrap(), Color::rgb(255, 255, 255));
        assert_eq!(
            Color::parse("#11223380").unwrap(),
            Color::rgba(17, 34, 51, 128)
        );
        assert!(Color::parse("red").is_err());
        assert!(Color::parse("#12").is_err());
        assert!(Color::parse("#aéaa").is_err());
    }

    #[test]
    fn contrast_defaults_to_auto_and_can_be_disabled() {
        let theme = Theme::dark();
        assert_eq!(theme.contrast, Contrast::Auto);
        assert_eq!(Contrast::parse("off"), Contrast::Off);
        assert_eq!(Contrast::parse("STRONG"), Contrast::Strong);
        assert!(theme.without_contrast().contrast == Contrast::Off);
    }

    #[test]
    fn root_attributes_override_tokens() {
        let doc = crate::Document::parse(
            r##"<Ui theme="light" accent="#ff0000" radius="4" contrast="off" />"##,
        )
        .unwrap();
        let (theme, mode) = Theme::from_root(&doc.root);
        assert_eq!(mode, ThemeMode::Light);
        assert_eq!(theme.accent, Color::rgb(255, 0, 0));
        assert!((theme.radius - 4.0).abs() < f32::EPSILON);
        assert_eq!(theme.contrast, Contrast::Off);
    }
}