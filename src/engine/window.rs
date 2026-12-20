//! Minimal raw Win32 window + message pump — no winit, no eframe.
#![allow(unsafe_code)]

use std::cell::RefCell;
use std::ffi::c_void;

pub type Hwnd = *mut c_void;

#[repr(C)]
struct WndClassExW {
    cb_size: u32,
    style: u32,
    wnd_proc: Option<unsafe extern "system" fn(Hwnd, u32, usize, isize) -> isize>,
    cls_extra: i32,
    wnd_extra: i32,
    instance: *mut c_void,
    icon: *mut c_void,
    cursor: *mut c_void,
    background: *mut c_void,
    menu_name: *const u16,
    class_name: *const u16,
    icon_sm: *mut c_void,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
struct Msg {
    hwnd: Hwnd,
    message: u32,
    w_param: usize,
    l_param: isize,
    time: u32,
    pt: Point,
    private: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[link(name = "user32")]
unsafe extern "system" {
    fn GetModuleHandleW(name: *const u16) -> *mut c_void;
    fn RegisterClassExW(class: *const WndClassExW) -> u16;
    fn CreateWindowExW(
        ex_style: u32,
        class_name: *const u16,
        title: *const u16,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: Hwnd,
        menu: *mut c_void,
        instance: *mut c_void,
        param: *mut c_void,
    ) -> Hwnd;
    fn ShowWindow(hwnd: Hwnd, cmd: i32) -> i32;
    fn UpdateWindow(hwnd: Hwnd) -> i32;
    fn DestroyWindow(hwnd: Hwnd) -> i32;
    fn DefWindowProcW(hwnd: Hwnd, msg: u32, w: usize, l: isize) -> isize;
    fn PeekMessageW(msg: *mut Msg, hwnd: Hwnd, min: u32, max: u32, remove: u32) -> i32;
    fn TranslateMessage(msg: *const Msg) -> i32;
    fn DispatchMessageW(msg: *const Msg) -> isize;
    fn PostQuitMessage(code: i32);
    fn LoadCursorW(instance: *mut c_void, name: *const u16) -> *mut c_void;
    fn AdjustWindowRectEx(rect: *mut Rect, style: u32, menu: i32, ex_style: u32) -> i32;
    fn GetClientRect(hwnd: Hwnd, rect: *mut Rect) -> i32;
    fn SetProcessDpiAwarenessContext(value: isize) -> i32;
    fn ReleaseCapture() -> i32;
    fn SetCapture(hwnd: Hwnd) -> Hwnd;
    pub fn GetKeyState(key: i32) -> i16;
    fn GetDpiForWindow(hwnd: Hwnd) -> u32;
    fn SetWindowPos(
        hwnd: Hwnd,
        after: Hwnd,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        flags: u32,
    ) -> i32;
}

#[link(name = "imm32")]
unsafe extern "system" {
    fn ImmGetContext(hwnd: Hwnd) -> *mut c_void;
    fn ImmReleaseContext(hwnd: Hwnd, imc: *mut c_void) -> i32;
    fn ImmGetCompositionStringW(imc: *mut c_void, index: usize, buf: *mut c_void, len: i32) -> i32;
}

/// DPI scale factor for `dpi` (96 dpi = 100%).
#[inline]
#[must_use]
pub fn dpi_scale(dpi: u32) -> f32 {
    dpi as f32 / 96.0
}

/// Logical (96-dpi) size of a physical client area, per-monitor DPI aware.
#[inline]
#[must_use]
pub fn logical_size(width: u32, height: u32, dpi: u32) -> (u32, u32) {
    let scale = dpi_scale(dpi).max(0.1);
    (
        ((width as f32 / scale).round() as u32).max(1),
        ((height as f32 / scale).round() as u32).max(1),
    )}

const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
const WS_VISIBLE: u32 = 0x1000_0000;
const SW_SHOW: i32 = 5;
const PM_REMOVE: u32 = 1;
const CW_USEDEFAULT: i32 = -2147483648i32;
const IDC_ARROW: usize = 32512;

const WM_DESTROY: u32 = 0x0002;
const WM_SIZE: u32 = 0x0005;
const WM_CLOSE: u32 = 0x0010;
const WM_MOUSEMOVE: u32 = 0x0200;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_RBUTTONDOWN: u32 = 0x0204;
const WM_MOUSEWHEEL: u32 = 0x020A;
const WM_KEYDOWN: u32 = 0x0100;
const WM_CHAR: u32 = 0x0102;
const WM_DPICHANGED: u32 = 0x02E0;
const SWP_NOZORDER: u32 = 0x0004;
const SWP_NOACTIVATE: u32 = 0x0010;
const WM_IME_CHAR: u32 = 0x0286;
const WM_IME_COMPOSITION: u32 = 0x010F;
const GCS_RESULTSTR: usize = 0x0800;
/// Input / lifecycle events delivered by [`Window::pump`].
#[derive(Clone, Copy, Debug)]
pub enum WEvent {
    Resize(u32, u32),
    MouseMove(f32, f32),
    MouseDown(f32, f32),
    MouseUp(f32, f32),
    RightDown(f32, f32),
    Wheel(f32),
    Key(u32),
    Char(char),
    /// WM_DPICHANGED: `(new_dpi, new_client_width, new_client_height)`.
    DpiChanged(u32, u32, u32),
}

thread_local! {
    static QUEUE: RefCell<Vec<WEvent>> = const { RefCell::new(Vec::new()) };
    static QUIT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

#[inline]
fn low_word(l: isize) -> i32 {
    (l as u32 & 0xffff) as u16 as i16 as i32
}

#[inline]
fn high_word(l: isize) -> i32 {
    ((l as u32 >> 16) & 0xffff) as u16 as i16 as i32
}

unsafe extern "system" fn wnd_proc(hwnd: Hwnd, msg: u32, w: usize, l: isize) -> isize {
    match msg {
        WM_SIZE => {
            let width = (l as u32 & 0xffff) as u32;
            let height = ((l as u32 >> 16) & 0xffff) as u32;
            if width > 0 && height > 0 {
                QUEUE.with(|q| q.borrow_mut().push(WEvent::Resize(width, height)));
            }
        }
        WM_MOUSEMOVE => {
            let event = WEvent::MouseMove(low_word(l) as f32, high_word(l) as f32);
            QUEUE.with(|q| q.borrow_mut().push(event));
        }
        WM_LBUTTONDOWN => {
            // Only grab the mouse when a physical button press is held (posts from
            // automation should not hijack the real cursor).
            if unsafe { GetKeyState(0x01) } < 0 {
                unsafe { SetCapture(hwnd) };
            }
            let event = WEvent::MouseDown(low_word(l) as f32, high_word(l) as f32);
            QUEUE.with(|q| q.borrow_mut().push(event));
        }
        WM_LBUTTONUP => {
            unsafe { ReleaseCapture() };
            let event = WEvent::MouseUp(low_word(l) as f32, high_word(l) as f32);
            QUEUE.with(|q| q.borrow_mut().push(event));
        }
        WM_RBUTTONDOWN => {
            let event = WEvent::RightDown(low_word(l) as f32, high_word(l) as f32);
            QUEUE.with(|q| q.borrow_mut().push(event));
        }
        WM_MOUSEWHEEL => {
            let delta = ((w >> 16) & 0xffff) as u16 as i16 as f32 / 120.0;
            QUEUE.with(|q| q.borrow_mut().push(WEvent::Wheel(delta)));
        }
        WM_KEYDOWN => {
            QUEUE.with(|q| q.borrow_mut().push(WEvent::Key(w as u32)));
        }
        WM_CHAR => {
            if let Some(character) = char::from_u32(w as u32) {
                if !character.is_control() {
                    QUEUE.with(|q| q.borrow_mut().push(WEvent::Char(character)));
                }
            }
        }
        // Per-monitor DPI change: adopt the OS-suggested window rectangle so
        // the window keeps its logical size on the new monitor, then report
        // the new DPI and the resulting physical client size to the app so it
        // can reconfigure the surface and the logical layout size.
        WM_DPICHANGED => {
            let dpi = (w & 0xffff) as u32;
            if l != 0 {
                // SAFETY: lParam points to a RECT owned by the system for the
                // duration of this message.
                let suggested = unsafe { *((l as *const Rect)) };
                unsafe {
                    SetWindowPos(
                        hwnd,
                        std::ptr::null_mut(),
                        suggested.left,
                        suggested.top,
                        suggested.right - suggested.left,
                        suggested.bottom - suggested.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            }
            let mut client = Rect {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            unsafe {
                GetClientRect(hwnd, &mut client);
            }
            let width = (client.right - client.left).max(1) as u32;
            let height = (client.bottom - client.top).max(1) as u32;
            QUEUE.with(|q| {
                let mut queue = q.borrow_mut();
                queue.push(WEvent::DpiChanged(dpi, width, height));
                queue.push(WEvent::Resize(width, height));
            });
            return 0;
        }
        WM_IME_CHAR => {
            // Committed IME character (e.g. CJK): deliver straight to the queue.
            if let Some(character) = char::from_u32(w as u32) {
                QUEUE.with(|q| q.borrow_mut().push(WEvent::Char(character)));
            }
        }
        WM_IME_COMPOSITION => {
            // Read the committed result string; candidate composition itself
            // is not rendered here (no candidate window required).
            if (l as usize) & GCS_RESULTSTR != 0 {
                unsafe {
                    let imc = ImmGetContext(hwnd);
                    if !imc.is_null() {
                        let needed =
                            ImmGetCompositionStringW(imc, GCS_RESULTSTR, std::ptr::null_mut(), 0);
                        if needed > 0 {
                            let capacity = needed as usize / 2 + 1;
                            let mut buffer = vec![0u16; capacity];
                            let copied = ImmGetCompositionStringW(
                                imc,
                                GCS_RESULTSTR,
                                buffer.as_mut_ptr() as *mut c_void,
                                needed,
                            );
                            if copied > 0 {
                                let len = (copied as usize / 2).min(capacity);
                                let text = String::from_utf16_lossy(&buffer[..len]);
                                for character in text.chars() {
                                    QUEUE.with(|q| q.borrow_mut().push(WEvent::Char(character)));
                                }
                            }
                        }
                        ImmReleaseContext(hwnd, imc);
                    }
                }
            }
        }
        WM_CLOSE => {
            unsafe { DestroyWindow(hwnd) };
            return 0;
        }
        WM_DESTROY => {
            QUIT.with(|q| q.set(true));
            unsafe { PostQuitMessage(0) };
            return 0;
        }
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

/// A classic overlapped Win32 window with a custom client area.
pub struct Window {
    pub hwnd: Hwnd,
    pub instance: *mut c_void,
    /// Physical client width in px.
    pub width: u32,
    /// Physical client height in px.
    pub height: u32,
    /// Current window DPI (96 = 100%).
    pub dpi: u32,
}

impl Window {
    /// Creates and shows a window with the given client-area size (logical pixels = physical pixels).
    pub fn new(title: &str, width: u32, height: u32) -> Option<Self> {
        // SAFETY: plain Win32 calls with NUL-terminated UTF-16 strings.
        unsafe {
            let dpi_result = SetProcessDpiAwarenessContext(-4); // PER_MONITOR_AWARE_V2
            if std::env::var("RSUI_ENGINE_DEBUG").is_ok() {
                eprintln!("SetProcessDpiAwarenessContext(-4) -> {dpi_result}");
            }
            let instance = GetModuleHandleW(std::ptr::null());
            if instance.is_null() {
                return None;
            }
            let class_name = wide("BetterRsuiCoreWindow");
            let class = WndClassExW {
                cb_size: std::mem::size_of::<WndClassExW>() as u32,
                style: 0x0003, // CS_HREDRAW | CS_VREDRAW
                wnd_proc: Some(wnd_proc),
                cls_extra: 0,
                wnd_extra: 0,
                instance,
                icon: std::ptr::null_mut(),
                cursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW as *const u16),
                background: std::ptr::null_mut(),
                menu_name: std::ptr::null(),
                class_name: class_name.as_ptr(),
                icon_sm: std::ptr::null_mut(),
            };
            RegisterClassExW(&class);
            let mut rect = Rect {
                left: 0,
                top: 0,
                right: width as i32,
                bottom: height as i32,
            };
            AdjustWindowRectEx(&mut rect, WS_OVERLAPPEDWINDOW, 0, 0);
            let title_w = wide(title);
            let hwnd = CreateWindowExW(
                0,
                class_name.as_ptr(),
                title_w.as_ptr(),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                rect.right - rect.left,
                rect.bottom - rect.top,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                instance,
                std::ptr::null_mut(),
            );
            if hwnd.is_null() {
                return None;
            }
            ShowWindow(hwnd, SW_SHOW);
            UpdateWindow(hwnd);
            let mut client = Rect {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            GetClientRect(hwnd, &mut client);
            let dpi = match GetDpiForWindow(hwnd) {
                0 => 96,
                value => value,
            };
            Some(Self {
                hwnd,
                instance,
                width: (client.right - client.left).max(1) as u32,
                height: (client.bottom - client.top).max(1) as u32,
                dpi,
            })
        }
    }

    /// Logical (96-dpi) client size derived from the physical size and DPI.
    #[must_use]
    pub fn logical_size(&self) -> (u32, u32) {
        logical_size(self.width, self.height, self.dpi)
    }

    /// Drains pending messages; returns `false` once the window has been closed.
    pub fn pump(&mut self) -> (Vec<WEvent>, bool) {
        let mut events = Vec::new();
        // SAFETY: standard Win32 message pump on the creating thread.
        unsafe {
            let mut msg = std::mem::zeroed::<Msg>();
            while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        QUEUE.with(|q| {
            events.append(&mut q.borrow_mut());
        });
        for event in &events {
            match *event {
                WEvent::Resize(width, height) => {
                    self.width = width;
                    self.height = height;
                }
                WEvent::DpiChanged(dpi, width, height) => {
                    self.dpi = dpi;
                    self.width = width;
                    self.height = height;
                }
                _ => {}
            }
        }
        let alive = !QUIT.with(|q| q.replace(false));
        (events, alive)
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpi_scale_matches_windows_steps() {
        assert!((dpi_scale(96) - 1.0).abs() < 1e-6);
        assert!((dpi_scale(120) - 1.25).abs() < 1e-6);
        assert!((dpi_scale(144) - 1.5).abs() < 1e-6);
        assert!((dpi_scale(192) - 2.0).abs() < 1e-6);
    }

    #[test]
    fn logical_size_divides_physical_size_by_dpi() {
        assert_eq!(logical_size(1920, 1080, 96), (1920, 1080));
        assert_eq!(logical_size(1920, 1080, 144), (1280, 720));
        assert_eq!(logical_size(2560, 1600, 192), (1280, 800));
    }
}