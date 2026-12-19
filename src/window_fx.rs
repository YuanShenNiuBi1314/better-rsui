//! Native window backdrop effects: desktop blur, acrylic, mica and tabbed
//! backdrops.
//!
//! Pair a backdrop with a semi-transparent `window` color (for example
//! `<Ui backdrop="acrylic" window="#10152280" transparent="true">`) and the
//! whole UI becomes a frosted sheet over the actual desktop: everything the
//! window covers — wallpaper, other windows — stays visible, blurred behind
//! your panels.
//!
//! Gated by the `glass` feature (Windows 10/11 and macOS).

/// Which desktop backdrop to ask the compositor for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Backdrop {
    /// No effect; the window paints its own background.
    #[default]
    None,
    /// Windows 7 style Gaussian blur behind the window.
    Blur,
    /// Windows 10/11 acrylic: blur + subtle noise tint. Best general choice.
    Acrylic,
    /// Windows 11 mica: wallpaper-tinted, cheaper to redraw than acrylic.
    Mica,
    /// Windows 11 tabbed mica, for tab-heavy shells.
    Tabbed,
}

impl Backdrop {
    /// Parses `none`, `blur`, `acrylic`, `mica` or `tabbed`.
    #[must_use]
    pub fn parse(input: &str) -> Self {
        match input.trim().to_ascii_lowercase().as_str() {
            "blur" | "frost" => Self::Blur,
            "acrylic" | "glass" => Self::Acrylic,
            "mica" => Self::Mica,
            "tabbed" | "tabbed-mica" => Self::Tabbed,
            _ => Self::None,
        }
    }

    /// Whether the effect needs a transparent swap chain to show through.
    #[must_use]
    pub fn needs_transparency(self) -> bool {
        !matches!(self, Self::None)
    }

    /// Human readable name.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Blur => "blur",
            Self::Acrylic => "acrylic",
            Self::Mica => "mica",
            Self::Tabbed => "tabbed",
        }
    }
}

/// Applies a backdrop effect to the native window.
///
/// Returns `true` when the compositor accepted the request. Without the
/// `glass` feature, or on unsupported platforms, this returns `false` and the
/// window keeps painting its own opaque background.
#[cfg(feature = "glass")]
pub fn apply<W: raw_window_handle::HasWindowHandle>(
    window: &W,
    backdrop: Backdrop,
    tint: (u8, u8, u8, u8),
) -> bool {
    match backdrop {
        Backdrop::None => {
            let _ = clear(window);
            true
        }
        Backdrop::Blur => apply_blur(window, tint),
        Backdrop::Acrylic => apply_acrylic(window, tint),
        Backdrop::Mica => apply_mica(window),
        Backdrop::Tabbed => apply_tabbed(window),
    }
}

/// Clears any backdrop effect previously applied.
#[cfg(feature = "glass")]
pub fn clear<W: raw_window_handle::HasWindowHandle>(window: &W) -> bool {
    let mut ok = false;
    ok |= window_vibrancy::clear_acrylic(window).is_ok();
    ok |= window_vibrancy::clear_blur(window).is_ok();
    ok |= window_vibrancy::clear_mica(window).is_ok();
    ok |= window_vibrancy::clear_tabbed(window).is_ok();
    ok
}

#[cfg(feature = "glass")]
fn apply_blur<W: raw_window_handle::HasWindowHandle>(
    window: &W,
    tint: (u8, u8, u8, u8),
) -> bool {
    #[cfg(target_os = "windows")]
    {
        match window_vibrancy::apply_blur(window, Some(tint)) {
            Ok(()) => return true,
            Err(error) => eprintln!("bettterrsui: blur backdrop failed: {error}"),
        }
    }
    #[cfg(target_os = "macos")]
    {
        let _ = tint;
        match window_vibrancy::apply_vibrancy(
            window,
            window_vibrancy::NSVisualEffectMaterial::UnderWindowBackground,
            None,
            None,
        ) {
            Ok(()) => return true,
            Err(error) => eprintln!("bettterrsui: vibrancy failed: {error}"),
        }
    }
    let _ = (window, tint);
    false
}

#[cfg(feature = "glass")]
fn apply_acrylic<W: raw_window_handle::HasWindowHandle>(
    window: &W,
    tint: (u8, u8, u8, u8),
) -> bool {
    #[cfg(target_os = "windows")]
    {
        match window_vibrancy::apply_acrylic(window, Some(tint)) {
            Ok(()) => return true,
            Err(error) => eprintln!("bettterrsui: acrylic backdrop failed: {error}"),
        }
        // Acrylic needs Windows 10 1803+; fall back to plain blur.
        match window_vibrancy::apply_blur(window, Some(tint)) {
            Ok(()) => return true,
            Err(error) => eprintln!("bettterrsui: blur fallback failed: {error}"),
        }
    }
    #[cfg(target_os = "macos")]
    {
        let _ = tint;
        match window_vibrancy::apply_vibrancy(
            window,
            window_vibrancy::NSVisualEffectMaterial::HudWindow,
            None,
            None,
        ) {
            Ok(()) => return true,
            Err(error) => eprintln!("bettterrsui: vibrancy failed: {error}"),
        }
    }
    let _ = (window, tint);
    false
}

#[cfg(feature = "glass")]
fn apply_mica<W: raw_window_handle::HasWindowHandle>(window: &W) -> bool {
    #[cfg(target_os = "windows")]
    {
        let dark = Some(true);
        match window_vibrancy::apply_mica(window, dark) {
            Ok(()) => return true,
            Err(error) => eprintln!("bettterrsui: mica backdrop failed: {error}"),
        }
    }
    let _ = window;
    false
}

#[cfg(feature = "glass")]
fn apply_tabbed<W: raw_window_handle::HasWindowHandle>(window: &W) -> bool {
    #[cfg(target_os = "windows")]
    {
        let dark = Some(true);
        match window_vibrancy::apply_tabbed(window, dark) {
            Ok(()) => return true,
            Err(error) => eprintln!("bettterrsui: tabbed backdrop failed: {error}"),
        }
    }
    let _ = window;
    false
}

/// Without the `glass` feature backdrops are unavailable.
#[cfg(not(feature = "glass"))]
pub fn apply<W>(_window: &W, _backdrop: Backdrop, _tint: (u8, u8, u8, u8)) -> bool {
    false
}

/// Without the `glass` feature there is nothing to clear.
#[cfg(not(feature = "glass"))]
pub fn clear<W>(_window: &W) -> bool {
    false
}