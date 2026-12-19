//! CJK font discovery.
//!
//! `egui` ships Latin-only fonts, so Chinese, Japanese and Korean text renders as
//! boxes. This module finds a system font that covers CJK and registers it as a
//! fallback, without embedding a multi-megabyte font in the crate.

use eframe::egui::{Context, FontData, FontDefinitions, FontFamily};
use std::path::{Path, PathBuf};

/// Candidate fonts, best first. The first that exists wins.
const CANDIDATES: &[&str] = &[
    // Windows
    r"C:\Windows\Fonts\msyh.ttc",
    r"C:\Windows\Fonts\msyhbd.ttc",
    r"C:\Windows\Fonts\simhei.ttf",
    r"C:\Windows\Fonts\simsun.ttc",
    // macOS
    "/System/Library/Fonts/PingFang.ttc",
    "/System/Library/Fonts/Hiragino Sans GB.ttc",
    // Linux
    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/opentype/noto/NotoSansCJKsc-Regular.otf",
    "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
    "/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc",
    "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
    "/usr/share/fonts/truetype/arphic/uming.ttc",
];

/// Name of the font family added for CJK text.
pub const FAMILY: &str = "cjk";

/// Returns the first readable system CJK font, if any.
#[must_use]
pub fn system_font() -> Option<(PathBuf, Vec<u8>)> {
    if let Ok(path) = std::env::var("BETTER_RSUI_FONT") {
        let path = PathBuf::from(path);
        if let Ok(bytes) = std::fs::read(&path) {
            return Some((path, bytes));
        }
    }
    CANDIDATES.iter().find_map(|candidate| {
        let path = Path::new(candidate);
        std::fs::read(path)
            .ok()
            .map(|bytes| (path.to_path_buf(), bytes))
    })
}

/// Registers `bytes` as a fallback for proportional and monospace text and as a
/// dedicated [`FAMILY`].
///
/// Returns the family name that can be selected with `Text family="cjk"`.
#[must_use]
pub fn install_bytes(context: &Context, name: &str, bytes: Vec<u8>) -> String {
    let mut fonts = FontDefinitions::default();
    let mut data = FontData::from_owned(bytes);
    // Collection files (`.ttc`) keep several faces; the first is Chinese.
    data.index = 0;
    fonts.font_data.insert(name.to_owned(), data.into());
    fonts
        .families
        .entry(FontFamily::Proportional)
        .or_default()
        .push(name.to_owned());
    fonts
        .families
        .entry(FontFamily::Monospace)
        .or_default()
        .push(name.to_owned());
    fonts
        .families
        .insert(FontFamily::Name(FAMILY.into()), vec![name.to_owned()]);
    context.set_fonts(fonts);
    FAMILY.to_owned()
}

/// Installs the best available system CJK font. Returns its path when one was
/// found, `None` when the system has none (text falls back to `egui`'s Latin
/// fonts).
#[must_use]
pub fn install(context: &Context) -> Option<PathBuf> {
    let (path, bytes) = system_font()?;
    let name = path.file_stem().map_or_else(
        || "system-cjk".to_owned(),
        |stem| stem.to_string_lossy().into_owned(),
    );
    let _family = install_bytes(context, &name, bytes);
    Some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candidates_are_absolute_and_unique() {
        let mut seen = std::collections::HashSet::new();
        for candidate in CANDIDATES {
            assert!(
                candidate.starts_with('/') || candidate.starts_with("C:"),
                "{candidate}"
            );
            assert!(seen.insert(*candidate), "duplicate candidate {candidate}");
        }
    }

    #[test]
    fn a_system_font_can_be_read_when_present() {
        if let Some((path, bytes)) = system_font() {
            assert_ne!(bytes.len(), 0);
            assert!(path.exists());
        }
    }
}
