//! Non-Windows compositor backdrop shim.
//!
//! X11 and Wayland compositors have no portable "apply acrylic to my window"
//! request, so the backdrop requests degrade to a no-op and the engine keeps
//! painting its own opaque (or per-pixel transparent) background. Calls return
//! `false` exactly like a missing DWM entry point does on Windows.
#![allow(unsafe_code)]
#![allow(missing_docs)]

use crate::window_fx::Backdrop;

/// No compositor blur on this platform; returns `false` so the engine keeps
/// the window's own opaque background.
pub fn apply_backdrop(_hwnd: isize, _backdrop: Backdrop, _tint: [u8; 4]) -> bool {
    false
}

/// Nothing to clear.
pub fn clear_backdrop(_hwnd: isize) -> bool {
    false
}

/// Whether the platform has a compositor backdrop effect at all.
pub const fn supported() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backdrop_requests_are_noops() {
        assert!(!apply_backdrop(0, Backdrop::Acrylic, [1, 2, 3, 4]));
        assert!(!clear_backdrop(0));
        assert!(!supported());
    }
}
