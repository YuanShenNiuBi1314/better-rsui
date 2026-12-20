//! Win32 DWM / window composition attributes for transparent acrylic, mica,
//! tabbed and blur backdrops behind the self-written engine window.
//!
//! Every FFI call is guarded: a null handle, an older Windows release or a
//! missing DLL entry point returns `false` rather than panicking. The engine
//! treats `false` as "keep the window's own opaque background" and continues
//! running.
//!
//! Backdrop semantics mirror [`crate::window_fx::Backdrop`]:
//!   * `Blur`    – legacy DWM blur-behind / composition accent blur.
//!   * `Acrylic` – acrylic blur-behind with a tint colour (Windows 10 1803+).
//!   * `Mica`    – DWM mica effect, wallpaper-tinted (Windows 11).
//!   * `Tabbed`  – DWM tabbed host backdrop (Windows 11).
//!   * `None`    – compositor clears any backdrop applied earlier.
#![allow(unsafe_code)]

use crate::window_fx::Backdrop;
use std::ffi::c_void;

// --- Composition attribute policy (user32, undocumented but stable) -------

const ACCENT_DISABLED: u32 = 0;
const ACCENT_ENABLE_BLURBEHIND: u32 = 3;
const ACCENT_ENABLE_ACRYLICBLURBEHIND: u32 = 4;

const WCA_ACCENT_POLICY: u32 = 19;

// --- DWM window attributes (dwmapi) --------------------------------------

/// `DWMWA_BLUR_BEHIND` (classic glass blur).
const DWMWA_BLUR_BEHIND: u32 = 3;
/// `DWMWA_MICA_EFFECT` (Windows 11).
const DWMWA_MICA_EFFECT: u32 = 1029;
/// `DWMWA_HOSTBACKDROP_TYPE` (Windows 11 22H2+).
const DWMWA_HOSTBACKDROP_TYPE: u32 = 38;

/// `DWMSHBACKDROP_TYPE`: auto / mica / acrylic / tabbed.
const HOSTBACKDROP_AUTO: u32 = 0;
const HOSTBACKDROP_MICA: u32 = 1;
const HOSTBACKDROP_ACRYLIC: u32 = 2;
const HOSTBACKDROP_TABBED: u32 = 3;

#[repr(C)]
struct AccentPolicy {
    accent_state: u32,
    accent_flags: u32,
    gradient_color: u32,
    animation_id: u32,
}

#[repr(C)]
struct CompositionData {
    attribute: u32,
    pv_data: *mut c_void,
    cb_data: usize,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleA(name: *const u8) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
}

type SetWindowCompositionAttributeFn =
    unsafe extern "system" fn(hwnd: *mut c_void, data: *mut CompositionData) -> i32;

/// Resolves the undocumented `SetWindowCompositionAttribute` from user32 at
/// runtime: the SDK import library does not export it as a linkable symbol.
fn set_window_composition_attribute() -> Option<SetWindowCompositionAttributeFn> {
    // SAFETY: kernel32 exports are always present; the pointer is null-checked
    // before being transmuted into the documented function signature.
    unsafe {
        let module = GetModuleHandleA(b"user32.dll\0".as_ptr());
        if module.is_null() {
            return None;
        }
        let proc = GetProcAddress(module, b"SetWindowCompositionAttribute\0".as_ptr());
        if proc.is_null() {
            return None;
        }
        Some(std::mem::transmute::<*mut c_void, SetWindowCompositionAttributeFn>(proc))
    }
}

#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmSetWindowAttribute(
        hwnd: *mut c_void,
        attribute: u32,
        value: *const c_void,
        size: u32,
    ) -> i32;
}

/// Packs an RGBA tint into the `0xAABBGGRR` DWORD used by the accent policy.
fn pack_tint(tint: [u8; 4]) -> u32 {
    let [r, g, b, a] = tint;
    (u32::from(a) << 24) | (u32::from(b) << 16) | (u32::from(g) << 8) | u32::from(r)
}

/// Applies `backdrop` to `hwnd`.
///
/// `tint` is `[r, g, b, a]`; it only affects acrylic / blur behind. Returns
/// `true` when at least one compositor call succeeded. A `None` backdrop
/// clears previously applied effects.
pub fn apply_backdrop(hwnd: isize, backdrop: Backdrop, tint: [u8; 4]) -> bool {
    if hwnd == 0 {
        return false;
    }
    let hwnd = hwnd as *mut c_void;
    match backdrop {
        Backdrop::None => clear_backdrop(hwnd as isize),
        Backdrop::Blur => apply_blur(hwnd, tint),
        Backdrop::Acrylic => apply_acrylic(hwnd, tint),
        Backdrop::Mica => apply_mica(hwnd),
        Backdrop::Tabbed => apply_host_backdrop(hwnd, HOSTBACKDROP_TABBED),
    }
}

/// Removes every backdrop effect applied to `hwnd`.
pub fn clear_backdrop(hwnd: isize) -> bool {
    if hwnd == 0 {
        return false;
    }
    let hwnd = hwnd as *mut c_void;
    let mut ok = false;
    // Composition accent: disabled.
    let policy = AccentPolicy {
        accent_state: ACCENT_DISABLED,
        accent_flags: 0,
        gradient_color: 0,
        animation_id: 0,
    };
    let mut data = CompositionData {
        attribute: WCA_ACCENT_POLICY,
        pv_data: &policy as *const _ as *mut c_void,
        cb_data: std::mem::size_of::<AccentPolicy>(),
    };
    // SAFETY: `policy` outlives the call; the data size matches the struct.
    if let Some(set_wca) = set_window_composition_attribute() {
        ok |= unsafe { set_wca(hwnd, &mut data) != 0 };
    }

    let disabled = 0i32;
    ok |= unsafe {
        DwmSetWindowAttribute(hwnd, DWMWA_MICA_EFFECT, &disabled as *const _ as *const c_void, 4) != 0
    };
    ok |= unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_HOSTBACKDROP_TYPE,
            &HOSTBACKDROP_AUTO as *const _ as *const c_void,
            4,
        ) != 0
    };
    ok |= unsafe {
        DwmSetWindowAttribute(hwnd, DWMWA_BLUR_BEHIND, &disabled as *const _ as *const c_void, 4) != 0
    };
    ok
}

fn apply_blur(hwnd: *mut c_void, tint: [u8; 4]) -> bool {
    let policy = AccentPolicy {
        accent_state: ACCENT_ENABLE_BLURBEHIND,
        accent_flags: 2, // draw all regions behind the window
        gradient_color: pack_tint(tint),
        animation_id: 0,
    };
    let mut data = CompositionData {
        attribute: WCA_ACCENT_POLICY,
        pv_data: &policy as *const _ as *mut c_void,
        cb_data: std::mem::size_of::<AccentPolicy>(),
    };
    // SAFETY: `policy` outlives the call; `data` describes it correctly.
    let accent_ok = set_window_composition_attribute()
        .is_some_and(|set_wca| unsafe { set_wca(hwnd, &mut data) != 0 });
    let enabled = 1i32;
    let dwm_ok = unsafe {
        DwmSetWindowAttribute(hwnd, DWMWA_BLUR_BEHIND, &enabled as *const _ as *const c_void, 4) != 0
    };
    accent_ok || dwm_ok
}

fn apply_acrylic(hwnd: *mut c_void, tint: [u8; 4]) -> bool {
    let policy = AccentPolicy {
        accent_state: ACCENT_ENABLE_ACRYLICBLURBEHIND,
        accent_flags: 2,
        gradient_color: pack_tint(tint),
        animation_id: 0,
    };
    let mut data = CompositionData {
        attribute: WCA_ACCENT_POLICY,
        pv_data: &policy as *const _ as *mut c_void,
        cb_data: std::mem::size_of::<AccentPolicy>(),
    };
    // SAFETY: `policy` outlives the call; `data` describes it correctly.
    let accent_ok = set_window_composition_attribute()
        .is_some_and(|set_wca| unsafe { set_wca(hwnd, &mut data) != 0 });
    // Fall back to legacy blur behind when the OS rejects acrylic.
    if !accent_ok {
        return apply_blur(hwnd, tint);
    }
    true
}

fn apply_mica(hwnd: *mut c_void) -> bool {
    let enabled = 1i32;
    let mica_ok = unsafe {
        DwmSetWindowAttribute(hwnd, DWMWA_MICA_EFFECT, &enabled as *const _ as *const c_void, 4) != 0
    };
    if !mica_ok {
        return apply_host_backdrop(hwnd, HOSTBACKDROP_MICA);
    }
    true
}

fn apply_host_backdrop(hwnd: *mut c_void, kind: u32) -> bool {
    // SAFETY: 4-byte DWORD attribute value; pointer valid for the call.
    unsafe {
        DwmSetWindowAttribute(hwnd, DWMWA_HOSTBACKDROP_TYPE, &kind as *const _ as *const c_void, 4) != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_tint_orders_channels_as_abgr() {
        // [r=0x11, g=0x22, b=0x33, a=0x44] -> 0x44332211.
        assert_eq!(pack_tint([0x11, 0x22, 0x33, 0x44]), 0x4433_2211);
    }

    #[test]
    fn null_handle_returns_false() {
        assert!(!apply_backdrop(0, Backdrop::Acrylic, [10, 20, 30, 128]));
        assert!(!clear_backdrop(0));
    }

    #[test]
    fn backdrop_round_trips_through_parse() {
        for backdrop in [
            Backdrop::Blur,
            Backdrop::Acrylic,
            Backdrop::Mica,
            Backdrop::Tabbed,
            Backdrop::None,
        ] {
            assert_eq!(Backdrop::parse(backdrop.name()), backdrop);
        }
    }
}
