//! X11 window, event pump and key-state tracking for the self-written engine.
//!
//! The engine talks to Xlib directly through a handful of FFI calls (no
//! winit / x11rb crate). The window's XID is stored in [`Window::hwnd`] and the
//! `Display*` in [`Window::instance`], so the app loop and the wgpu surface
//! setup stay identical to the Win32 backend.
//!
//! Wayland-only sessions without XWayland cannot open an X11 display; the
//! window creation then returns `None` instead of panicking.
#![allow(unsafe_code)]
#![allow(missing_docs)]
#![allow(non_snake_case)]

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};

pub type Hwnd = *mut c_void;

/// Window events consumed by the engine loop (same shape as the Win32 pump).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WEvent {
    Resize(u32, u32),
    MouseMove(f32, f32),
    MouseDown(f32, f32),
    MouseUp(f32, f32),
    RightDown(f32, f32),
    Wheel(f32),
    Key(u32),
    Char(char),
    DpiChanged(u32, u32, u32),
}

/// A mapped X11 window plus its connection.
pub struct Window {
    /// X11 window XID stored as an opaque handle.
    pub hwnd: Hwnd,
    /// Xlib `Display*`.
    pub instance: *mut c_void,
    pub width: u32,
    pub height: u32,
    pub dpi: u32,
    screen: i32,
    wm_delete: u64,
    alive: bool,
}

// X11 constants (X.h / Xutil.h).
const KEY_PRESS_MASK: i64 = 1;
const KEY_RELEASE_MASK: i64 = 2;
const BUTTON_PRESS_MASK: i64 = 1 << 2;
const BUTTON_RELEASE_MASK: i64 = 1 << 3;
const POINTER_MOTION_MASK: i64 = 1 << 6;
const EXPOSURE_MASK: i64 = 1 << 15;
const STRUCTURE_NOTIFY_MASK: i64 = 1 << 17;

const KEY_PRESS: i32 = 2;
const KEY_RELEASE: i32 = 3;
const BUTTON_PRESS: i32 = 4;
const BUTTON_RELEASE: i32 = 5;
const MOTION_NOTIFY: i32 = 6;
const CONFIGURE_NOTIFY: i32 = 22;
const CLIENT_MESSAGE: i32 = 33;

const SHIFT_MASK: u32 = 1;
const CONTROL_MASK: u32 = 4;

// X11 keysyms.
const XK_BACKSPACE: u64 = 0xFF08;
const XK_TAB: u64 = 0xFF09;
const XK_RETURN: u64 = 0xFF0D;
const XK_ESCAPE: u64 = 0xFF1B;
const XK_HOME: u64 = 0xFF50;
const XK_LEFT: u64 = 0xFF51;
const XK_UP: u64 = 0xFF52;
const XK_RIGHT: u64 = 0xFF53;
const XK_DOWN: u64 = 0xFF54;
const XK_PAGE_UP: u64 = 0xFF55;
const XK_PAGE_DOWN: u64 = 0xFF56;
const XK_END: u64 = 0xFF57;
const XK_DELETE: u64 = 0xFFFF;
const XK_SHIFT_L: u64 = 0xFFE1;
const XK_SHIFT_R: u64 = 0xFFE2;
const XK_CONTROL_L: u64 = 0xFFE3;
const XK_CONTROL_R: u64 = 0xFFE4;
const XK_ALT_L: u64 = 0xFFE9;
const XK_ALT_R: u64 = 0xFFEA;

// Win32 virtual-key codes reused by `input.rs` and `app.rs`.
const VK_BACK: u32 = 0x08;
const VK_TAB: u32 = 0x09;
const VK_RETURN: u32 = 0x0D;
const VK_SHIFT: u32 = 0x10;
const VK_CONTROL: u32 = 0x11;
const VK_MENU: u32 = 0x12;
const VK_HOME: u32 = 0x24;
const VK_END: u32 = 0x23;
const VK_LEFT: u32 = 0x25;
const VK_UP: u32 = 0x26;
const VK_RIGHT: u32 = 0x27;
const VK_DOWN: u32 = 0x28;
const VK_DELETE: u32 = 0x2E;

static CTRL_DOWN: AtomicBool = AtomicBool::new(false);
static SHIFT_DOWN: AtomicBool = AtomicBool::new(false);

/// One raw XEvent: libX11's `XEvent` is a 24-long union on 64-bit and 24×
/// 4-byte words on 32-bit; `[u64; 24]` is always large enough and aligned.
#[repr(C)]
#[derive(Clone, Copy)]
struct XEvent {
    words: [u64; 24],
}

impl XEvent {
    fn kind(&self) -> i32 {
        self.words[0] as i32
    }

    fn bytes(&self) -> *const u8 {
        self.words.as_ptr().cast()
    }

    /// Signed 32-bit field at byte offset `offset` inside the event struct.
    fn i32_at(&self, offset: usize) -> i32 {
        // SAFETY: offsets stay inside the 192-byte buffer.
        unsafe { *self.bytes().add(offset).cast::<i32>() }
    }

    fn u32_at(&self, offset: usize) -> u32 {
        self.i32_at(offset) as u32
    }

    fn u64_at(&self, offset: usize) -> u64 {
        // SAFETY: offsets stay inside the buffer and u64 fields are 8-byte aligned.
        unsafe { *self.bytes().add(offset).cast::<u64>() }
    }
}

#[link(name = "X11")]
unsafe extern "C" {
    fn XOpenDisplay(name: *const u8) -> *mut c_void;
    fn XCloseDisplay(display: *mut c_void) -> i32;
    fn XDefaultScreen(display: *mut c_void) -> i32;
    fn XRootWindow(display: *mut c_void, screen: i32) -> u64;
    fn XCreateSimpleWindow(
        display: *mut c_void,
        parent: u64,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        border_width: u32,
        border: u64,
        background: u64,
    ) -> u64;
    fn XDestroyWindow(display: *mut c_void, window: u64) -> i32;
    fn XSelectInput(display: *mut c_void, window: u64, mask: i64) -> i32;
    fn XStoreName(display: *mut c_void, window: u64, name: *const u8) -> i32;
    fn XMapWindow(display: *mut c_void, window: u64) -> i32;
    fn XFlush(display: *mut c_void) -> i32;
    fn XInternAtom(display: *mut c_void, name: *const u8, only_if_exists: i32) -> u64;
    fn XSetWMProtocols(display: *mut c_void, window: u64, protocols: *mut u64, count: i32) -> i32;
    fn XPending(display: *mut c_void) -> i32;
    fn XNextEvent(display: *mut c_void, event: *mut XEvent) -> i32;
    fn XLookupString(
        event: *mut XEvent,
        buffer: *mut u8,
        buffer_len: i32,
        keysym: *mut u64,
        compose: *mut c_void,
    ) -> i32;
    fn XGetDefault(display: *mut c_void, program: *const u8, option: *const u8) -> *const u8;
}

/// Maps an X11 keysym to the Win32 virtual-key code used by `input.rs`.
fn keysym_to_vk(keysym: u64) -> u32 {
    match keysym {
        XK_BACKSPACE => VK_BACK,
        XK_TAB => VK_TAB,
        XK_RETURN => VK_RETURN,
        XK_HOME => VK_HOME,
        XK_END => VK_END,
        XK_LEFT => VK_LEFT,
        XK_UP => VK_UP,
        XK_RIGHT => VK_RIGHT,
        XK_DOWN => VK_DOWN,
        XK_DELETE => VK_DELETE,
        XK_SHIFT_L | XK_SHIFT_R => VK_SHIFT,
        XK_CONTROL_L | XK_CONTROL_R => VK_CONTROL,
        XK_ALT_L | XK_ALT_R => VK_MENU,
        // ASCII keysyms: letters are lowercase unshifted, uppercase shifted.
        value if (b'a' as u64..=b'z' as u64).contains(&value) => (value as u32) - 32,
        value if (b'A' as u64..=b'Z' as u64).contains(&value) => value as u32,
        value if (b'0' as u64..=b'9' as u64).contains(&value) => value as u32,
        _ => 0,
    }
}

impl Window {
    /// Opens the X display and creates + maps a titled window.
    pub fn new(title: &str, width: u32, height: u32) -> Option<Self> {
        // SAFETY: standard Xlib connection setup; every pointer is null-checked.
        unsafe {
            let display = XOpenDisplay(std::ptr::null());
            if display.is_null() {
                return None;
            }
            let screen = XDefaultScreen(display);
            let root = XRootWindow(display, screen);
            let xid = XCreateSimpleWindow(
                display,
                root,
                0,
                0,
                width.max(1),
                height.max(1),
                0,
                0,
                0x0010_1820,
            );
            if xid == 0 {
                XCloseDisplay(display);
                return None;
            }
            let mut c_title = title.as_bytes().to_vec();
            c_title.push(0);
            XStoreName(display, xid, c_title.as_ptr());
            let wm_protocols = XInternAtom(display, b"WM_PROTOCOLS\0".as_ptr(), 0);
            let wm_delete = XInternAtom(display, b"WM_DELETE_WINDOW\0".as_ptr(), 0);
            let mut protocol = wm_delete;
            XSetWMProtocols(display, xid, &mut protocol, 1);
            let _ = wm_protocols;
            XSelectInput(
                display,
                xid,
                KEY_PRESS_MASK
                    | KEY_RELEASE_MASK
                    | BUTTON_PRESS_MASK
                    | BUTTON_RELEASE_MASK
                    | POINTER_MOTION_MASK
                    | EXPOSURE_MASK
                    | STRUCTURE_NOTIFY_MASK,
            );
            XMapWindow(display, xid);
            XFlush(display);
            // Read the Xft.dpi resource (set by desktop environments / Xvfb
            // wrapper scripts); default 96 when absent or invalid.
            let dpi_text = XGetDefault(display, b"Xft\0".as_ptr(), b"dpi\0".as_ptr());
            let dpi = if dpi_text.is_null() {
                96
            } else {
                std::ffi::CStr::from_ptr(dpi_text.cast())
                    .to_str()
                    .ok()
                    .and_then(|text| text.trim().parse::<f64>().ok())
                    .map_or(96, |value| value.round().clamp(48.0, 480.0) as u32)
            };
            Some(Self {
                hwnd: xid as usize as Hwnd,
                instance: display,
                width: width.max(1),
                height: height.max(1),
                dpi,
                screen,
                wm_delete,
                alive: true,
            })
        }
    }

    /// Logical size in 96-DPI units.
    pub fn logical_size(&self) -> (f32, f32) {
        logical_size(self.width, self.height, self.dpi)
    }

    /// Screen number of the display.
    pub fn screen(&self) -> i32 {
        self.screen
    }

    /// Drains pending X events. Returns `(events, alive)`.
    pub fn pump(&mut self) -> (Vec<WEvent>, bool) {
        let mut events = Vec::new();
        // SAFETY: all calls use our live display pointer and stack event buffer.
        unsafe {
            while XPending(self.instance) > 0 {
                let mut event = XEvent { words: [0; 24] };
                if XNextEvent(self.instance, &mut event) != 0 {
                    break;
                }
                match event.kind() {
                    CLIENT_MESSAGE => {
                        let message_type = event.u64_at(40);
                        let data = event.u64_at(56);
                        if data == self.wm_delete || message_type == 0 {
                            self.alive = false;
                        }
                    }
                    CONFIGURE_NOTIFY => {
                        // XConfigureEvent: width @56, height @60 (border @64, above @68).
                        let width = event.i32_at(56).max(1) as u32;
                        let height = event.i32_at(60).max(1) as u32;
                        if width != self.width || height != self.height {
                            self.width = width;
                            self.height = height;
                            events.push(WEvent::Resize(width, height));
                        }
                    }
                    MOTION_NOTIFY => {
                        let x = event.i32_at(64) as f32;
                        let y = event.i32_at(68) as f32;
                        events.push(WEvent::MouseMove(x, y));
                    }
                    BUTTON_PRESS => {
                        let x = event.i32_at(64) as f32;
                        let y = event.i32_at(68) as f32;
                        match event.u32_at(84) {
                            1 => events.push(WEvent::MouseDown(x, y)),
                            3 => events.push(WEvent::RightDown(x, y)),
                            4 => events.push(WEvent::Wheel(1.0)),
                            5 => events.push(WEvent::Wheel(-1.0)),
                            _ => {}
                        }
                    }
                    BUTTON_RELEASE => {
                        let x = event.i32_at(64) as f32;
                        let y = event.i32_at(68) as f32;
                        if event.u32_at(84) == 1 {
                            events.push(WEvent::MouseUp(x, y));
                        }
                    }
                    KEY_PRESS => {
                        let mut buffer = [0u8; 32];
                        let mut keysym = 0u64;
                        let len = XLookupString(
                            &mut event,
                            buffer.as_mut_ptr(),
                            buffer.len() as i32,
                            &mut keysym,
                            std::ptr::null_mut(),
                        );
                        let state = event.u32_at(80);
                        if keysym == XK_SHIFT_L || keysym == XK_SHIFT_R {
                            SHIFT_DOWN.store(true, Ordering::Relaxed);
                        }
                        if keysym == XK_CONTROL_L || keysym == XK_CONTROL_R {
                            CTRL_DOWN.store(true, Ordering::Relaxed);
                        }
                        let ctrl = (state & CONTROL_MASK) != 0 || CTRL_DOWN.load(Ordering::Relaxed);
                        let shift = (state & SHIFT_MASK) != 0 || SHIFT_DOWN.load(Ordering::Relaxed);
                        let vk = keysym_to_vk(keysym);
                        if vk != 0 && keysym != XK_ESCAPE {
                            events.push(WEvent::Key(vk));
                        }
                        // Printable text becomes a Char event (Ctrl chords are
                        // shortcuts, not text).
                        let _ = shift;
                        if !ctrl && len > 0 {
                            if let Ok(text) = std::str::from_utf8(&buffer[..len as usize]) {
                                for ch in text.chars() {
                                    if !ch.is_control() {
                                        events.push(WEvent::Char(ch));
                                    }
                                }
                            }
                        }
                    }
                    KEY_RELEASE => {
                        let mut keysym = 0u64;
                        XLookupString(
                            &mut event,
                            std::ptr::null_mut(),
                            0,
                            &mut keysym,
                            std::ptr::null_mut(),
                        );
                        if keysym == XK_SHIFT_L || keysym == XK_SHIFT_R {
                            SHIFT_DOWN.store(false, Ordering::Relaxed);
                        }
                        if keysym == XK_CONTROL_L || keysym == XK_CONTROL_R {
                            CTRL_DOWN.store(false, Ordering::Relaxed);
                        }
                    }
                    _ => {}
                }
            }
        }
        (events, self.alive)
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: `instance` and `hwnd` are owned by this window.
        unsafe {
            if !self.instance.is_null() {
                if !self.hwnd.is_null() {
                    XDestroyWindow(self.instance, self.hwnd as usize as u64);
                }
                XCloseDisplay(self.instance);
            }
        }
    }
}

/// Converts a physical DPI to a scale factor (96 DPI = 1.0).
pub fn dpi_scale(dpi: u32) -> f32 {
    if dpi == 0 {
        1.0
    } else {
        dpi as f32 / 96.0
    }
}

/// Converts a physical pixel size to logical 96-DPI units.
pub fn logical_size(width: u32, height: u32, dpi: u32) -> (f32, f32) {
    let scale = dpi_scale(dpi);
    (width as f32 / scale, height as f32 / scale)
}

/// Query whether a modifier key is currently held, mirroring Win32
/// `GetKeyState` (negative result = down).
///
/// # Safety
/// Safe to call from any thread; reads process-wide atomics updated by the
/// event pump.
pub unsafe fn GetKeyState(key: i32) -> i16 {
    let down = match key as u32 {
        VK_SHIFT => SHIFT_DOWN.load(Ordering::Relaxed),
        VK_CONTROL => CTRL_DOWN.load(Ordering::Relaxed),
        _ => false,
    };
    if down { -1 } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpi_helpers_match_windows_semantics() {
        assert!((dpi_scale(96) - 1.0).abs() < f32::EPSILON);
        assert!((dpi_scale(144) - 1.5).abs() < f32::EPSILON);
        assert_eq!(logical_size(1920, 1080, 96), (1920.0, 1080.0));
        assert_eq!(logical_size(1920, 1080, 192), (960.0, 540.0));
    }

    #[test]
    fn keysyms_map_to_win32_vk() {
        assert_eq!(keysym_to_vk(XK_RETURN), VK_RETURN);
        assert_eq!(keysym_to_vk(b'a' as u64), VK_A);
        assert_eq!(keysym_to_vk(XK_DELETE), VK_DELETE);
        assert_eq!(keysym_to_vk(0x1234), 0);
    }

    const VK_A: u32 = 0x41;
}
