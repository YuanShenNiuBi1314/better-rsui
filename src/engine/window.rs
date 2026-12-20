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
    fn GetKeyState(key: i32) -> i16;
}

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
const WM_MOUSEWHEEL: u32 = 0x020A;
const WM_KEYDOWN: u32 = 0x0100;
const WM_CHAR: u32 = 0x0102;

/// Input / lifecycle events delivered by [`Window::pump`].
#[derive(Clone, Copy, Debug)]
pub enum WEvent {
    Resize(u32, u32),
    MouseMove(f32, f32),
    MouseDown(f32, f32),
    MouseUp(f32, f32),
    Wheel(f32),
    Key(u32),
    Char(char),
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
    pub width: u32,
    pub height: u32,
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
            Some(Self {
                hwnd,
                instance,
                width: (client.right - client.left).max(1) as u32,
                height: (client.bottom - client.top).max(1) as u32,
            })
        }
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
            if let WEvent::Resize(width, height) = *event {
                self.width = width;
                self.height = height;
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