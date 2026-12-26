//! Engine-side system events and the non-blocking result channel.
//!
//! XML actions of the form `sys:notify`, `sys:open_file`, `sys:save_file`,
//! `sys:message`, `sys:confirm` are parsed into [`SysRequest`] first, so the
//! action syntax stays testable without opening a window. By default the native
//! side effect runs on a background thread; its result is pushed onto the hub
//! channel and applied to [`UiState`] by [`SysHub::drain`] on the main thread,
//! so the UI frame never blocks on a dialog. Prefixing the action with
//! `blocking:` (e.g. `blocking:sys:open_file=path=*.png`) routes the request to
//! [`SysHub::dispatch`]'s synchronous path, which blocks the calling thread
//! until the user answers.
//!
//! Native bindings use raw Win32 FFI only (no `rfd` / `notify-rust` /
//! `tray-icon`), so the engine-only build stays dependency-light:
//!
//! * message / confirmation — `MessageBoxW` (user32)
//! * open / save dialog — `GetOpenFileNameW` / `GetSaveFileNameW` (comdlg32)
//! * desktop notification — `Shell_NotifyIconW` balloon (shell32)
//! * file drop — `WM_DROPFILES`, paths written into `vars`
//!
//! Test seam: set the environment variable `RSUI_SYS_SIMULATE=1` (or build a
//! hub with [`SysHub::new_test`]) so dialogs return canned results instead of
//! calling into the OS.

#![allow(unsafe_code)]

use crate::engine::layout::UiState;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// Severity of a native message / confirmation box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SysLevel {
    /// Informational dialog.
    Info,
    /// Warning dialog.
    Warning,
    /// Error dialog.
    Error,
}

/// One native side effect requested by an XML `sys:*` action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SysAction {
    /// Desktop balloon notification; produces no state value.
    Notify {
        /// Notification title.
        title: String,
        /// Notification body.
        body: String,
    },
    /// Open-file dialog; the chosen path is written to `key`.
    OpenFile {
        /// State key receiving the path.
        key: String,
        /// Optional extension filter such as `*.png`.
        filter: Option<String>,
    },
    /// Save-file dialog; the chosen path is written to `key`.
    SaveFile {
        /// State key receiving the path.
        key: String,
        /// Suggested file name.
        name: Option<String>,
    },
    /// Native message box with a single OK button; produces no state value.
    Message {
        /// Severity.
        level: SysLevel,
        /// Window title.
        title: String,
        /// Body text.
        body: String,
    },
    /// Native yes/no dialog; the answer (`true` / `false`) is written to `key`.
    Confirm {
        /// State key receiving the boolean result.
        key: String,
        /// Window title.
        title: String,
        /// Body text.
        body: String,
    },
}

/// A parsed system action plus its blocking flag.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SysRequest {
    /// The requested native action.
    pub action: SysAction,
    /// `true` = execute synchronously on the calling thread (`blocking:` prefix).
    pub blocking: bool,
}

/// Parses a declarative system action.
///
/// Accepted forms (the `blocking:` prefix is optional):
///
/// ```text
/// sys:notify=Title|Body
/// sys:message=info=Title|Body          # level: info | warn | warning | error
/// sys:open_file=key=*.png
/// sys:save_file=key=report.txt
/// sys:confirm=key=Save changes?|Cannot be undone
/// blocking:sys:open_file=path=*.png
/// ```
#[must_use]
pub fn parse(action: &str) -> Option<SysRequest> {
    let action = action.trim();
    let (blocking, rest) = match action.strip_prefix("blocking:") {
        Some(rest) => (true, rest.trim()),
        None => (false, action),
    };
    let rest = rest.strip_prefix("sys:")?;
    let (verb, payload) = rest.split_once('=')?;
    let request = match verb {
        "notify" => {
            let (title, body) = split_pair(payload);
            SysAction::Notify { title, body }
        }
        "message" => {
            let (level_spec, payload) = payload.split_once('=')?;
            let level = parse_level(level_spec)?;
            let (title, body) = split_pair(payload);
            SysAction::Message { level, title, body }
        }
        "open_file" => {
            let (key, filter) = split_key_arg(payload);
            SysAction::OpenFile { key, filter }
        }
        "save_file" => {
            let (key, name) = split_key_arg(payload);
            SysAction::SaveFile { key, name }
        }
        "confirm" => {
            let (key, payload) = payload.split_once('=')?;
            let (title, body) = split_pair(payload);
            SysAction::Confirm {
                key: key.trim().to_owned(),
                title,
                body,
            }
        }
        _ => return None,
    };
    if matches!(&request, SysAction::OpenFile { key, .. }
        | SysAction::SaveFile { key, .. }
        | SysAction::Confirm { key, .. }
        if key.is_empty())
    {
        return None;
    }
    Some(SysRequest {
        action: request,
        blocking,
    })
}

fn parse_level(spec: &str) -> Option<SysLevel> {
    Some(match spec.trim() {
        "info" => SysLevel::Info,
        "warn" | "warning" => SysLevel::Warning,
        "error" => SysLevel::Error,
        _ => return None,
    })
}

fn split_pair(payload: &str) -> (String, String) {
    match payload.split_once('|') {
        Some((title, body)) => (title.trim().to_owned(), body.trim().to_owned()),
        None => (payload.trim().to_owned(), String::new()),
    }
}

fn split_key_arg(payload: &str) -> (String, Option<String>) {
    match payload.split_once('=') {
        Some((key, arg)) => (
            key.trim().to_owned(),
            Some(arg.trim().to_owned()).filter(|value| !value.is_empty()),
        ),
        None => (payload.trim().to_owned(), None),
    }
}

/// Hub owning the background-thread result channel for system actions.
///
/// One hub is owned by the engine host; pending requests are dispatched on a
/// worker thread by default, and finished results are drained into [`UiState`]
/// once per frame.
#[derive(Debug)]
pub struct SysHub {
    queue: Arc<Mutex<Vec<(String, String)>>>,
    pending: Arc<AtomicUsize>,
    simulate: bool,
}

impl Default for SysHub {
    fn default() -> Self {
        Self::new()
    }
}

impl SysHub {
    /// Creates a hub. Reads `RSUI_SYS_SIMULATE=1` to force the simulated
    /// (no-dialog) execution path.
    #[must_use]
    pub fn new() -> Self {
        let simulate = std::env::var("RSUI_SYS_SIMULATE")
            .map(|value| value == "1" || value.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        Self {
            queue: Arc::new(Mutex::new(Vec::new())),
            pending: Arc::new(AtomicUsize::new(0)),
            simulate,
        }
    }

    /// Test-only hub: dialogs return canned results without touching the OS.
    #[cfg(test)]
    #[must_use]
    pub fn new_test() -> Self {
        Self {
            queue: Arc::new(Mutex::new(Vec::new())),
            pending: Arc::new(AtomicUsize::new(0)),
            simulate: true,
        }
    }

    /// Dispatches a request: background thread unless `blocking` is set.
    ///
    /// Non-blocking requests return immediately; the produced value appears in
    /// [`UiState`] after a later [`drain`](Self::drain).
    pub fn dispatch(&self, state: &mut UiState, request: SysRequest) {
        if request.blocking {
            let produced = run(&request, self.simulate);
            apply(state, produced);
            return;
        }
        let pending = Arc::clone(&self.pending);
        pending.fetch_add(1, Ordering::Relaxed);
        let queue = Arc::clone(&self.queue);
        let simulate = self.simulate;
        std::thread::spawn(move || {
            let produced = run(&request, simulate);
            if let Ok(mut slot) = queue.lock() {
                slot.extend(produced);
            }
            pending.fetch_sub(1, Ordering::Relaxed);
        });
    }

    /// Applies results produced by background dialogs to `state`; returns how
    /// many values were written.
    pub fn drain(&self, state: &mut UiState) -> usize {
        let finished = self
            .queue
            .lock()
            .map(|mut pending| std::mem::take(&mut *pending))
            .unwrap_or_default();
        let count = finished.len();
        apply(state, finished);
        count
    }

    /// Number of background system dialogs currently in flight.
    #[must_use]
    pub fn pending(&self) -> usize {
        self.pending.load(Ordering::Relaxed)
    }

    /// Installs the drop-files subclass on the given window (`HWND` as `isize`).
    /// Win32 only; a no-op on other platforms.
    pub fn install_drop_target(&self, hwnd: isize) {
        install_drop_target(hwnd);
    }

    /// Drains paths received via `WM_DROPFILES` into `vars`:
    /// `drop_file` = first path, `drop_files` = newline-joined paths.
    /// Returns how many paths were written this call.
    pub fn collect_drops(&self, state: &mut UiState) -> usize {
        let paths = take_drop_paths();
        if paths.is_empty() {
            return 0;
        }
        let (first, joined) = format_drop(&paths);
        state.vars.insert("drop_file".to_owned(), first);
        state.vars.insert("drop_files".to_owned(), joined);
        paths.len()
    }
}

fn apply(state: &mut UiState, produced: Vec<(String, String)>) {
    for (key, value) in produced {
        state.vars.insert(key, value);
    }
}

/// Splits a received path list into `(first, newline-joined)` form.
#[must_use]
pub fn format_drop(paths: &[String]) -> (String, String) {
    let first = paths.first().cloned().unwrap_or_default();
    let joined = paths.join("\n");
    (first, joined)
}

/// Executes one request and returns the state values to write back.
fn run(request: &SysRequest, simulate: bool) -> Vec<(String, String)> {
    match &request.action {
        SysAction::Notify { title, body } => {
            if simulate {
                eprintln!("sys:notify simulated: {title} | {body}");
            } else {
                #[cfg(windows)]
                notify_balloon(title, body);
                #[cfg(not(windows))]
                {
                    if !unix_tool("notify-send", &[title.as_str(), body.as_str()]) {
                        eprintln!("sys:notify {title} | {body}");
                    }
                }
            }
            Vec::new()
        }
        SysAction::Message { level, title, body } => {
            if simulate {
                eprintln!("sys:message simulated [{level:?}]: {title} | {body}");
            } else {
                #[cfg(windows)]
                show_message(*level, title, body);
                #[cfg(not(windows))]
                {
                    let icon = match level {
                        SysLevel::Info => "info",
                        SysLevel::Warning => "normal",
                        SysLevel::Error => "critical",
                    };
                    let shown = unix_tool(
                        "zenity",
                        &["--notification", "--text", &format!("{title}: {body}")],
                    ) || unix_tool(
                        "notify-send",
                        &[&format!("--urgency={icon}"), title.as_str(), body.as_str()],
                    );
                    if !shown {
                        eprintln!("sys:message [{level:?}]: {title} | {body}");
                    }
                }
            }
            Vec::new()
        }
        SysAction::Confirm { key, title, body } => {
            let confirmed = if simulate {
                true
            } else {
                #[cfg(windows)]
                {
                    confirm_dialog(title, body)
                }
                #[cfg(not(windows))]
                {
                    unix_confirm(title, body)
                }
            };
            vec![(key.clone(), (if confirmed { "true" } else { "false" }).to_owned())]
        }
        SysAction::OpenFile { key, filter } => {
            let picked = if simulate {
                Some("C:/simulated/selected.png".to_owned())
            } else {
                #[cfg(windows)]
                {
                    open_dialog(filter.as_deref())
                }
                #[cfg(not(windows))]
                {
                    unix_pick_file(false, filter.as_deref(), None)
                }
            };
            picked.map(|path| vec![(key.clone(), path)]).unwrap_or_default()
        }
        SysAction::SaveFile { key, name } => {
            let picked = if simulate {
                Some("C:/simulated/result.txt".to_owned())
            } else {
                #[cfg(windows)]
                {
                    save_dialog(name.as_deref())
                }
                #[cfg(not(windows))]
                {
                    unix_pick_file(true, None, name.as_deref())
                }
            };
            picked.map(|path| vec![(key.clone(), path)]).unwrap_or_default()
        }
    }
}

// ---------------------------------------------------------------------------
// Unix (X11 / Wayland) dialog & notification helpers
// ---------------------------------------------------------------------------

/// Runs a desktop helper through `PATH`; reports whether it exited cleanly
/// (and, for tools that print a value, produced non-empty stdout).
#[cfg(not(windows))]
fn unix_capture(program: &str, args: &[&str]) -> Option<String> {
    let output = std::process::Command::new(program).args(args).output().ok()?;
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    Some(stdout)
}

#[cfg(not(windows))]
fn unix_tool(program: &str, args: &[&str]) -> bool {
    std::process::Command::new(program)
        .args(args)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

#[cfg(not(windows))]
fn unix_confirm(title: &str, body: &str) -> bool {
    for (program, args) in [
        ("zenity", vec!["--question", "--title", title, "--text", body]),
        ("kdialog", vec!["--title", title, "--yesno", body]),
    ] {
        if let Ok(status) = std::process::Command::new(program)
            .args(&args)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
        {
            return status.success();
        }
    }
    eprintln!("sys:confirm (no zenity/kdialog) {title} | {body}");
    false
}

#[cfg(not(windows))]
fn unix_pick_file(save: bool, filter: Option<&str>, suggested: Option<&str>) -> Option<String> {
    let mut zenity: Vec<String> = vec!["--file-selection".to_owned()];
    if save {
        zenity.push("--save".to_owned());
        zenity.push("--confirm-overwrite".to_owned());
    }
    if let Some(name) = suggested {
        zenity.push(format!("--filename={name}"));
    }
    if let Some(filter) = filter {
        zenity.push(format!("--file-filter={filter}"));
    }
    let zenity_args: Vec<&str> = zenity.iter().map(String::as_str).collect();
    if let Some(out) = unix_capture("zenity", &zenity_args) {
        if !out.is_empty() {
            return Some(out);
        }
    }
    let mut kdialog: Vec<String> = vec![
        if save { "--getsavefilename".to_owned() } else { "--getopenfilename".to_owned() },
        suggested.unwrap_or("").to_owned(),
        filter.unwrap_or("*").to_owned(),
    ];
    if let Some(name) = suggested {
        kdialog[1] = name.to_owned();
    }
    let kdialog_args: Vec<&str> = kdialog.iter().map(String::as_str).collect();
    let out = unix_capture("kdialog", &kdialog_args)?;
    (!out.is_empty()).then_some(out)
}

// ---------------------------------------------------------------------------
// Win32 bindings (Windows only)
// ---------------------------------------------------------------------------

#[cfg(windows)]
mod win {
    use std::ffi::c_void;

    /// Raw `HWND`.
    pub type Hwnd = *mut c_void;

    #[repr(C)]
    #[allow(dead_code)]
    pub struct OpenFileNameW {
        pub l_struct_size: u32,
        pub hwnd_owner: Hwnd,
        pub h_instance: *mut c_void,
        pub lpstr_filter: *const u16,
        pub lpstr_custom_filter: *mut u16,
        pub n_max_cust_filter: u32,
        pub n_filter_index: u32,
        pub lpstr_file: *mut u16,
        pub n_max_file: u32,
        pub lpstr_file_title: *mut u16,
        pub n_max_file_title: u32,
        pub lpstr_initial_dir: *const u16,
        pub lpstr_title: *const u16,
        pub flags: u32,
        pub n_file_offset: u16,
        pub n_file_extension: u16,
        pub lpstr_def_ext: *const u16,
        pub l_cust_data: isize,
        pub lpfn_hook: *mut c_void,
        pub lp_template_name: *const u16,
        pub pv_reserved: *mut c_void,
        pub dw_reserved: u32,
        pub flags_ex: u32,
    }

    #[repr(C)]
    #[allow(dead_code)]
    pub struct NotifyIconDataW {
        pub cb_size: u32,
        pub hwnd: Hwnd,
        pub u_id: u32,
        pub u_flags: u32,
        pub u_callback_message: u32,
        pub h_icon: *mut c_void,
        pub sz_tip: [u16; 128],
        pub dw_state: u32,
        pub dw_state_mask: u32,
        pub sz_info: [u16; 256],
        pub u_version: u32,
        pub sz_info_title: [u16; 64],
        pub dw_info_flags: u32,
        pub h_balloon_icon: *mut c_void,
        pub guid: [u8; 16],
        pub h_balloon_icon_editable: *mut c_void,
    }

    #[link(name = "comdlg32")]
    unsafe extern "system" {
        pub fn GetOpenFileNameW(lpofn: *mut OpenFileNameW) -> i32;
        pub fn GetSaveFileNameW(lpofn: *mut OpenFileNameW) -> i32;
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        pub fn MessageBoxW(hwnd: Hwnd, text: *const u16, caption: *const u16, utype: u32) -> i32;
        pub fn SetWindowLongPtrW(hwnd: Hwnd, index: i32, value: isize) -> isize;
        pub fn CallWindowProcW(proc: isize, hwnd: Hwnd, msg: u32, w: usize, l: isize) -> isize;
    }

    #[link(name = "shell32")]
    unsafe extern "system" {
        pub fn Shell_NotifyIconW(action: u32, data: *mut NotifyIconDataW) -> i32;
        pub fn DragAcceptFiles(hwnd: Hwnd, accept: i32);
        pub fn DragQueryFileW(hdrop: isize, i_file: u32, lpsz_file: *mut u16, cch: u32) -> u32;
        pub fn DragFinish(hdrop: isize);
    }

    pub const MB_OK: u32 = 0x0000_0000;
    pub const MB_YESNO: u32 = 0x0000_0004;
    pub const MB_ICONINFORMATION: u32 = 0x0000_0040;
    pub const MB_ICONWARNING: u32 = 0x0000_0030;
    pub const MB_ICONERROR: u32 = 0x0000_0010;
    pub const IDYES: i32 = 6;

    pub const OFN_FILEMUSTEXIST: u32 = 0x0000_1000;
    pub const OFN_PATHMUSTEXIST: u32 = 0x0000_0800;
    pub const OFN_HIDEREADONLY: u32 = 0x0000_0004;
    pub const OFN_OVERWRITEPROMPT: u32 = 0x0000_0002;
    pub const OFN_EXPLORER: u32 = 0x0008_0000;

    pub const WM_DROPFILES: u32 = 0x0233;
    pub const GWLP_WNDPROC: i32 = -4;

    pub const NIM_ADD: u32 = 0;
    pub const NIM_DELETE: u32 = 2;
    pub const NIF_INFO: u32 = 0x0000_0010;
    pub const NIF_ICON: u32 = 0x0000_0002;
}

#[cfg(windows)]
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn show_message(level: SysLevel, title: &str, body: &str) {
    let flags = match level {
        SysLevel::Info => win::MB_OK | win::MB_ICONINFORMATION,
        SysLevel::Warning => win::MB_OK | win::MB_ICONWARNING,
        SysLevel::Error => win::MB_OK | win::MB_ICONERROR,
    };
    let body_w = wide(body);
    let title_w = wide(title);
    unsafe {
        win::MessageBoxW(
            std::ptr::null_mut(),
            body_w.as_ptr(),
            title_w.as_ptr(),
            flags,
        );
    }
}

#[cfg(windows)]
fn confirm_dialog(title: &str, body: &str) -> bool {
    let body_w = wide(body);
    let title_w = wide(title);
    let result = unsafe {
        win::MessageBoxW(
            std::ptr::null_mut(),
            body_w.as_ptr(),
            title_w.as_ptr(),
            win::MB_YESNO | win::MB_ICONWARNING,
        )
    };
    result == win::IDYES
}

#[cfg(windows)]
fn filter_spec(filter: Option<&str>) -> Vec<u16> {
    match filter {
        Some(filter) => {
            let spec = format!("{filter} 文件\0{filter}\0\0");
            spec.encode_utf16().collect()
        }
        None => "所有文件\0*.*\0\0".encode_utf16().collect(),
    }
}

#[cfg(windows)]
fn open_dialog(filter: Option<&str>) -> Option<String> {
    let filter_w = filter_spec(filter);
    let mut file = vec![0u16; 260];
    let mut title_buf = vec![0u16; 260];
    let mut dialog = win::OpenFileNameW {
        l_struct_size: std::mem::size_of::<win::OpenFileNameW>() as u32,
        hwnd_owner: std::ptr::null_mut(),
        h_instance: std::ptr::null_mut(),
        lpstr_filter: filter_w.as_ptr(),
        lpstr_custom_filter: std::ptr::null_mut(),
        n_max_cust_filter: 0,
        n_filter_index: 1,
        lpstr_file: file.as_mut_ptr(),
        n_max_file: file.len() as u32,
        lpstr_file_title: title_buf.as_mut_ptr(),
        n_max_file_title: title_buf.len() as u32,
        lpstr_initial_dir: std::ptr::null(),
        lpstr_title: std::ptr::null(),
        flags: win::OFN_FILEMUSTEXIST | win::OFN_PATHMUSTEXIST | win::OFN_HIDEREADONLY | win::OFN_EXPLORER,
        n_file_offset: 0,
        n_file_extension: 0,
        lpstr_def_ext: std::ptr::null(),
        l_cust_data: 0,
        lpfn_hook: std::ptr::null_mut(),
        lp_template_name: std::ptr::null(),
        pv_reserved: std::ptr::null_mut(),
        dw_reserved: 0,
        flags_ex: 0,
    };
    let ok = unsafe { win::GetOpenFileNameW(&mut dialog) };
    if ok == 0 {
        return None;
    }
    let end = file.iter().position(|c| *c == 0).unwrap_or(file.len());
    Some(String::from_utf16_lossy(&file[..end]))
}

#[cfg(windows)]
fn save_dialog(name: Option<&str>) -> Option<String> {
    let filter_w = filter_spec(None);
    let default_name = name.unwrap_or_default();
    let mut file = wide(default_name);
    file.resize(260, 0);
    let mut title_buf = vec![0u16; 260];
    let mut dialog = win::OpenFileNameW {
        l_struct_size: std::mem::size_of::<win::OpenFileNameW>() as u32,
        hwnd_owner: std::ptr::null_mut(),
        h_instance: std::ptr::null_mut(),
        lpstr_filter: filter_w.as_ptr(),
        lpstr_custom_filter: std::ptr::null_mut(),
        n_max_cust_filter: 0,
        n_filter_index: 1,
        lpstr_file: file.as_mut_ptr(),
        n_max_file: file.len() as u32,
        lpstr_file_title: title_buf.as_mut_ptr(),
        n_max_file_title: title_buf.len() as u32,
        lpstr_initial_dir: std::ptr::null(),
        lpstr_title: std::ptr::null(),
        flags: win::OFN_HIDEREADONLY | win::OFN_OVERWRITEPROMPT | win::OFN_EXPLORER,
        n_file_offset: 0,
        n_file_extension: 0,
        lpstr_def_ext: std::ptr::null(),
        l_cust_data: 0,
        lpfn_hook: std::ptr::null_mut(),
        lp_template_name: std::ptr::null(),
        pv_reserved: std::ptr::null_mut(),
        dw_reserved: 0,
        flags_ex: 0,
    };
    let ok = unsafe { win::GetSaveFileNameW(&mut dialog) };
    if ok == 0 {
        return None;
    }
    let end = file.iter().position(|c| *c == 0).unwrap_or(file.len());
    Some(String::from_utf16_lossy(&file[..end]))
}

#[cfg(windows)]
fn notify_balloon(title: &str, body: &str) {
    let mut data = win::NotifyIconDataW {
        cb_size: std::mem::size_of::<win::NotifyIconDataW>() as u32,
        hwnd: std::ptr::null_mut(),
        u_id: 1,
        u_flags: win::NIF_ICON | win::NIF_INFO,
        u_callback_message: 0,
        h_icon: std::ptr::null_mut(),
        sz_tip: [0u16; 128],
        dw_state: 0,
        dw_state_mask: 0,
        sz_info: [0u16; 256],
        u_version: 0,
        sz_info_title: [0u16; 64],
        dw_info_flags: 0,
        h_balloon_icon: std::ptr::null_mut(),
        guid: [0u8; 16],
        h_balloon_icon_editable: std::ptr::null_mut(),
    };
    let body_w = wide(body);
    let title_w = wide(title);
    let copy_into = |dest: &mut [u16], src: &[u16]| {
        let len = src.len().min(dest.len());
        dest[..len].copy_from_slice(&src[..len]);
    };
    copy_into(&mut data.sz_info, &body_w);
    copy_into(&mut data.sz_info_title, &title_w);
    let mut slot = Box::new(data);
    let added = unsafe { win::Shell_NotifyIconW(win::NIM_ADD, &mut *slot) };
    if added == 0 {
        eprintln!("sys:notify Shell_NotifyIconW failed");
        return;
    }
    // Remove the transient tray icon shortly after the balloon shows, so we
    // do not leak a dead icon for the app's whole lifetime. The struct holds
    // raw pointers (not `Send`), so it crosses the thread boundary as a raw
    // address and is reconstructed on the worker side.
    let data_addr = Box::into_raw(slot) as usize;
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(3));
        unsafe {
            let mut slot = Box::from_raw(data_addr as *mut win::NotifyIconDataW);
            win::Shell_NotifyIconW(win::NIM_DELETE, &mut *slot);
        }
    });
}

// ---------------------------------------------------------------------------
// Drop-files bridge (Win32 subclass; non-Windows is a no-op)
// ---------------------------------------------------------------------------

#[cfg(windows)]
static OLD_PROC: AtomicUsize = AtomicUsize::new(0);
#[cfg(windows)]
static DROP_QUEUE: std::sync::OnceLock<Mutex<Vec<String>>> = std::sync::OnceLock::new();

#[cfg(windows)]
fn drop_queue() -> &'static Mutex<Vec<String>> {
    DROP_QUEUE.get_or_init(|| Mutex::new(Vec::new()))
}

#[cfg(windows)]
unsafe extern "system" fn subclass_proc(
    hwnd: win::Hwnd,
    msg: u32,
    w: usize,
    l: isize,
) -> isize {
    if msg == win::WM_DROPFILES {
        let hdrop = w as isize;
        let mut paths: Vec<String>;
        unsafe {
            let count = win::DragQueryFileW(hdrop, u32::MAX, std::ptr::null_mut(), 0);
            paths = Vec::with_capacity(count as usize);
            for index in 0..count {
                let needed = win::DragQueryFileW(hdrop, index, std::ptr::null_mut(), 0);
                let mut buffer = vec![0u16; needed as usize + 1];
                win::DragQueryFileW(hdrop, index, buffer.as_mut_ptr(), buffer.len() as u32);
                let end = buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len());
                paths.push(String::from_utf16_lossy(&buffer[..end]));
            }
            win::DragFinish(hdrop);
        }
        if let Ok(mut queue) = drop_queue().lock() {
            queue.extend(paths);
        }
        return 0;
    }
    let old = OLD_PROC.load(Ordering::Relaxed) as isize;
    unsafe { win::CallWindowProcW(old, hwnd, msg, w, l) }
}

/// Installs the drop-files subclass. Win32 only.
#[cfg(windows)]
fn install_drop_target(hwnd: isize) {
    unsafe {
        win::DragAcceptFiles(hwnd as win::Hwnd, 1);
        // Cast the window proc to its address via a raw pointer (a direct
        // fn-item-to-integer cast trips the lint); the proc pointer is
        // restored through `CallWindowProcW` later.
        let proc_addr = subclass_proc as *mut std::ffi::c_void as isize;
        let old = win::SetWindowLongPtrW(hwnd as win::Hwnd, win::GWLP_WNDPROC, proc_addr);
        OLD_PROC.store(old as usize, Ordering::Relaxed);
    }
}

#[cfg(not(windows))]
fn install_drop_target(_hwnd: isize) {}

#[cfg(windows)]
fn take_drop_paths() -> Vec<String> {
    drop_queue()
        .lock()
        .map(|mut queue| std::mem::take(&mut *queue))
        .unwrap_or_default()
}

#[cfg(not(windows))]
fn take_drop_paths() -> Vec<String> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_all_five_actions() {
        assert_eq!(
            parse("sys:notify=Build finished|Took 12s"),
            Some(SysRequest {
                action: SysAction::Notify {
                    title: "Build finished".into(),
                    body: "Took 12s".into(),
                },
                blocking: false,
            })
        );
        assert!(matches!(
            parse("sys:message=error=Crash|worker exited"),
            Some(SysRequest {
                action: SysAction::Message {
                    level: SysLevel::Error,
                    ..
                },
                blocking: false,
            })
        ));
        assert_eq!(
            parse("sys:open_file=path=*.png"),
            Some(SysRequest {
                action: SysAction::OpenFile {
                    key: "path".into(),
                    filter: Some("*.png".into()),
                },
                blocking: false,
            })
        );
        assert_eq!(
            parse("sys:save_file=target=report.txt"),
            Some(SysRequest {
                action: SysAction::SaveFile {
                    key: "target".into(),
                    name: Some("report.txt".into()),
                },
                blocking: false,
            })
        );
        assert_eq!(
            parse("sys:confirm=ok=Delete?|Cannot undo"),
            Some(SysRequest {
                action: SysAction::Confirm {
                    key: "ok".into(),
                    title: "Delete?".into(),
                    body: "Cannot undo".into(),
                },
                blocking: false,
            })
        );
    }

    #[test]
    fn parses_optional_filter_and_level_aliases() {
        assert!(matches!(
            parse("sys:open_file=path"),
            Some(SysRequest {
                action: SysAction::OpenFile { filter: None, .. },
                ..
            })
        ));
        for level in ["warn", "warning"] {
            assert!(matches!(
                parse(&format!("sys:message={level}=Title|Body")),
                Some(SysRequest {
                    action: SysAction::Message {
                        level: SysLevel::Warning,
                        ..
                    },
                    ..
                })
            ));
        }
        assert!(parse("sys:message=bogus=Title|Body").is_none());
        assert!(parse("sys:teleport=x").is_none());
        assert!(parse("increment:clicks").is_none());
        assert!(parse("sys:open_file==filter").is_none());
    }

    #[test]
    fn blocking_prefix_is_recorded() {
        let request = parse("blocking:sys:open_file=path=*.png").unwrap();
        assert!(request.blocking);
        assert!(matches!(request.action, SysAction::OpenFile { .. }));
    }

    #[test]
    fn background_request_drains_into_vars() {
        let hub = SysHub::new_test();
        let mut state = UiState::default();
        let request = parse("sys:open_file=path=*.png").unwrap();
        hub.dispatch(&mut state, request);
        // Wait for the worker thread to produce the canned result.
        for _ in 0..50 {
            if hub.pending() == 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let applied = hub.drain(&mut state);
        assert_eq!(applied, 1);
        assert_eq!(state.vars.get("path"), Some(&"C:/simulated/selected.png".to_owned()));
        assert_eq!(hub.pending(), 0);
    }

    #[test]
    fn blocking_request_writes_synchronously() {
        let hub = SysHub::new_test();
        let mut state = UiState::default();
        let request = parse("blocking:sys:confirm=ok=Sure?|Go ahead").unwrap();
        hub.dispatch(&mut state, request);
        assert_eq!(state.vars.get("ok"), Some(&"true".to_owned()));
        assert_eq!(hub.pending(), 0);
    }

    #[test]
    fn message_and_notify_produce_no_state_var() {
        let hub = SysHub::new_test();
        let mut state = UiState::default();
        let message = parse("sys:message=info=Hi|There").unwrap();
        hub.dispatch(&mut state, message);
        assert_eq!(hub.drain(&mut state), 0);
        let notify = parse("sys:notify=Title|Body").unwrap();
        hub.dispatch(&mut state, notify);
        assert_eq!(hub.drain(&mut state), 0);
    }

    #[test]
    fn drop_paths_format_first_and_joined() {
        let paths = vec!["C:/a.png".to_owned(), "C:/b.jpg".to_owned()];
        let (first, joined) = format_drop(&paths);
        assert_eq!(first, "C:/a.png");
        assert_eq!(joined, "C:/a.png\nC:/b.jpg");
        let (empty_first, empty_joined) = format_drop(&[]);
        assert_eq!(empty_first, "");
        assert_eq!(empty_joined, "");
    }
}
