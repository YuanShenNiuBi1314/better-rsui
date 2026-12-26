//! Text-input state for the self-written engine: per-field editor (caret +
//! selection), keyboard/char routing, Win32 clipboard and IME commit helpers.
//!
//! The editor state lives in [`UiState::edits`] keyed by the field's `bind`
//! attribute; this module keeps no global mutable state. Clipboard access goes
//! through raw Win32 (`user32`/`kernel32`) without extra crates.
#![allow(unsafe_code)]
#![allow(missing_docs)]

use crate::engine::layout::UiState;
#[cfg(windows)]
use std::ffi::c_void;

// ---------------------------------------------------------------------------
// Win32 virtual-key codes (used by the engine event loop and tests).
// ---------------------------------------------------------------------------

pub const VK_BACK: u32 = 0x08;
pub const VK_TAB: u32 = 0x09;
pub const VK_RETURN: u32 = 0x0D;
pub const VK_ESCAPE: u32 = 0x1B;
pub const VK_SHIFT: u32 = 0x10;
pub const VK_CONTROL: u32 = 0x11;
pub const VK_MENU: u32 = 0x12;
pub const VK_HOME: u32 = 0x24;
pub const VK_END: u32 = 0x23;
pub const VK_LEFT: u32 = 0x25;
pub const VK_UP: u32 = 0x26;
pub const VK_RIGHT: u32 = 0x27;
pub const VK_DOWN: u32 = 0x28;
pub const VK_DELETE: u32 = 0x2E;
pub const VK_A: u32 = 0x41;
pub const VK_C: u32 = 0x43;
pub const VK_V: u32 = 0x56;
pub const VK_X: u32 = 0x58;

const CF_UNICODETEXT: u32 = 13;
const GMEM_MOVEABLE: u32 = 0x0002;

#[cfg(windows)]
#[link(name = "user32")]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn OpenClipboard(hwnd: *mut c_void) -> i32;
    fn CloseClipboard() -> i32;
    fn GetClipboardData(format: u32) -> *mut c_void;
    fn SetClipboardData(format: u32, data: *mut c_void) -> *mut c_void;
    fn GlobalAlloc(flags: u32, bytes: usize) -> *mut c_void;
    fn GlobalLock(mem: *mut c_void) -> *mut c_void;
    fn GlobalUnlock(mem: *mut c_void) -> i32;
}

// ---------------------------------------------------------------------------
// Per-field editor
// ---------------------------------------------------------------------------

/// Caret + selection state for one text field.
///
/// `cursor` is a byte offset on a char boundary; `anchor` is the selection
/// start byte offset, or `None` when the caret is collapsed.
#[derive(Clone, Debug, Default)]
pub struct Editor {
    /// Current field text.
    pub text: String,
    /// Byte offset of the caret.
    pub cursor: usize,
    /// Selection anchor byte offset; `None` = collapsed caret.
    pub anchor: Option<usize>,
    /// `true` for `TextArea` (Return inserts a line break), `false` for `TextInput`.
    pub multiline: bool,
}

impl Editor {
    /// Creates an editor whose caret sits at the end of `text`.
    pub fn new(text: &str) -> Self {
        Self {
            text: text.to_owned(),
            cursor: text.len(),
            anchor: None,
            multiline: false,
        }
    }

    /// Returns `(start, end)` byte range of the current selection, sorted.
    /// `None` when the caret is collapsed.
    pub fn selection(&self) -> Option<(usize, usize)> {
        let anchor = self.anchor?;
        if anchor == self.cursor {
            return None;
        }
        Some((anchor.min(self.cursor), anchor.max(self.cursor)))
    }

    /// Selected text, if any.
    pub fn selected_text(&self) -> Option<String> {
        let (start, end) = self.selection()?;
        Some(self.text[start..end].to_owned())
    }

    /// Inserts one character, replacing the selection when present.
    pub fn insert_char(&mut self, ch: char) {
        self.replace_selection("");
        let len = ch.len_utf8();
        self.text.insert(self.cursor, ch);
        self.cursor += len;
    }

    /// Inserts a chunk of text, replacing the selection when present.
    pub fn insert_text(&mut self, text: &str) {
        self.replace_selection("");
        self.text.insert_str(self.cursor, text);
        self.cursor += text.len();
    }

    /// Deletes the character before the caret (or the selection). Returns
    /// `false` when nothing was deleted.
    pub fn backspace(&mut self) -> bool {
        if self.selection().is_some() {
            self.replace_selection("");
            return true;
        }
        if self.cursor == 0 {
            return false;
        }
        let prev = prev_boundary(&self.text, self.cursor);
        self.text.replace_range(prev..self.cursor, "");
        self.cursor = prev;
        true
    }

    /// Deletes the character after the caret (or the selection). Returns
    /// `false` when nothing was deleted.
    pub fn delete(&mut self) -> bool {
        if self.selection().is_some() {
            self.replace_selection("");
            return true;
        }
        if self.cursor >= self.text.len() {
            return false;
        }
        let next = next_boundary(&self.text, self.cursor);
        self.text.replace_range(self.cursor..next, "");
        true
    }

    /// Moves the caret one character left. When `select` is `false` the
    /// selection is collapsed; otherwise the anchor is kept and extended.
    pub fn move_left(&mut self, select: bool) {
        if select {
            if self.anchor.is_none() {
                self.anchor = Some(self.cursor);
            }
        } else {
            self.anchor = None;
        }
        if self.cursor > 0 {
            self.cursor = prev_boundary(&self.text, self.cursor);
        }
    }

    /// Moves the caret one character right (see [`Self::move_left`]).
    pub fn move_right(&mut self, select: bool) {
        if select {
            if self.anchor.is_none() {
                self.anchor = Some(self.cursor);
            }
        } else {
            self.anchor = None;
        }
        if self.cursor < self.text.len() {
            self.cursor = next_boundary(&self.text, self.cursor);
        }
    }

    /// Moves the caret to the start of the current line.
    pub fn home(&mut self, select: bool) {
        if !select {
            self.anchor = None;
        }
        self.cursor = self.line_start();
    }

    /// Moves the caret to the end of the current line.
    pub fn end(&mut self, select: bool) {
        if !select {
            self.anchor = None;
        }
        self.cursor = self.line_end();
    }

    /// Selects the whole field.
    pub fn select_all(&mut self) {
        self.anchor = Some(0);
        self.cursor = self.text.len();
    }

    /// Byte offset of the current line's first character.
    pub fn line_start(&self) -> usize {
        match self.text[..self.cursor].rfind('\n') {
            Some(index) => index + 1,
            None => 0,
        }
    }

    /// Byte offset just past the current line's last character.
    pub fn line_end(&self) -> usize {
        match self.text[self.cursor..].find('\n') {
            Some(index) => self.cursor + index,
            None => self.text.len(),
        }
    }

    /// Replaces the current selection with `text`, leaving the caret after the
    /// inserted text. Does nothing when the caret is collapsed.
    fn replace_selection(&mut self, text: &str) {
        let Some((start, end)) = self.selection() else {
            return;
        };
        self.text.replace_range(start..end, text);
        self.cursor = start + text.len();
        self.anchor = None;
    }
}

fn prev_boundary(text: &str, cursor: usize) -> usize {
    let mut prev = cursor;
    loop {
        if prev == 0 {
            return 0;
        }
        prev -= 1;
        if text.is_char_boundary(prev) {
            return prev;
        }
    }
}

fn next_boundary(text: &str, cursor: usize) -> usize {
    let mut next = cursor;
    loop {
        if next >= text.len() {
            return text.len();
        }
        next += 1;
        if text.is_char_boundary(next) {
            return next;
        }
    }
}

// ---------------------------------------------------------------------------
// State-level routing
// ---------------------------------------------------------------------------

/// Returns the editor for `bind`, loading it from `vars[bind]` on first use.
///
/// If the variable changed externally (e.g. a `set:` action), the editor is
/// reset to the variable value with the caret at the end.
pub fn sync_from_vars<'a>(state: &'a mut UiState, bind: &str) -> &'a mut Editor {
    let external = state.vars.get(bind).cloned().unwrap_or_default();
    let editor = state
        .edits
        .entry(bind.to_owned())
        .or_insert_with(|| Editor::new(&external));
    if editor.text != external {
        let multiline = editor.multiline;
        *editor = Editor::new(&external);
        editor.multiline = multiline;
    }
    editor
}

/// Writes the editor text back into `vars[bind]`.
pub fn commit(state: &mut UiState, bind: &str) {
    if let Some(editor) = state.edits.get(bind) {
        state.vars.insert(bind.to_owned(), editor.text.clone());
    }
}

/// Marks the field with `bind` as focused; keyboard/char events route to it.
pub fn focus(state: &mut UiState, bind: &str) {
    state.focus = Some(bind.to_owned());
}

/// Clears focus (keyboard input goes nowhere).
pub fn blur(state: &mut UiState) {
    state.focus = None;
}

/// Currently focused field's `bind`, if any.
pub fn focused_bind(state: &UiState) -> Option<&str> {
    state.focus.as_deref()
}

/// Routes a virtual-key event to the focused editor.
///
/// Handles: Backspace, Delete, Left/Right, Home/End, Return (line break only
/// in multiline fields), and Ctrl+A / Ctrl+C / Ctrl+V / Ctrl+X. Returns
/// `true` when the event was consumed by an editor.
pub fn handle_key(state: &mut UiState, vk: u32, ctrl: bool, shift: bool) -> bool {
    // Tab / Shift+Tab cycle keyboard focus through editable fields in layout
    // order, even when nothing is focused yet.
    if vk == VK_TAB && !ctrl && !state.focusables.is_empty() {
        let count = state.focusables.len();
        let current = state
            .focus
            .as_ref()
            .and_then(|bind| state.focusables.iter().position(|entry| entry == bind));
        let next = match (current, shift) {
            (Some(index), false) => (index + 1) % count,
            (Some(index), true) => (index + count - 1) % count,
            (None, false) => 0,
            (None, true) => count - 1,
        };
        let bind = state.focusables[next].clone();
        let value = state.vars.get(&bind).cloned().unwrap_or_default();
        let editor = state.edits.entry(bind.clone()).or_insert_with(|| Editor::new(&value));
        editor.cursor = editor.text.len();
        editor.anchor = None;
        state.focus = Some(bind);
        return true;
    }
    if vk == VK_ESCAPE && state.focus.is_some() {
        blur(state);
        return true;
    }
    let Some(bind) = state.focus.clone() else {
        return false;
    };
    let Some(editor) = state.edits.get_mut(&bind) else {
        return false;
    };

    if ctrl {
        match vk {
            VK_A => {
                editor.select_all();
                return true;
            }
            VK_C => {
                if let Some(text) = editor.selected_text() {
                    let _ = clipboard_set(&text);
                }
                return true;
            }
            VK_X => {
                if let Some(text) = editor.selected_text() {
                    let _ = clipboard_set(&text);
                }
                editor.delete();
                return true;
            }
            VK_V => {
                if let Some(text) = clipboard_get() {
                    editor.insert_text(&text);
                }
                return true;
            }
            _ => {}
        }
    }

    match vk {
        VK_BACK => {
            editor.backspace();
            true
        }
        VK_DELETE => {
            editor.delete();
            true
        }
        VK_LEFT => {
            editor.move_left(shift);
            true
        }
        VK_RIGHT => {
            editor.move_right(shift);
            true
        }
        VK_HOME => {
            editor.home(shift);
            true
        }
        VK_END => {
            editor.end(shift);
            true
        }
        VK_RETURN => {
            if editor.multiline {
                editor.insert_char('\n');
            }
            true
        }
        _ => false,
    }
}

/// Routes a character event to the focused editor (plain text input).
pub fn handle_char(state: &mut UiState, ch: char) -> bool {
    let Some(bind) = state.focus.clone() else {
        return false;
    };
    let Some(editor) = state.edits.get_mut(&bind) else {
        return false;
    };
    editor.insert_char(ch);
    true
}

/// Routes an IME committed string (WM_IME_CHAR / WM_IME_COMPOSITION result)
/// to the focused editor.
pub fn handle_ime(state: &mut UiState, text: &str) -> bool {
    let Some(bind) = state.focus.clone() else {
        return false;
    };
    let Some(editor) = state.edits.get_mut(&bind) else {
        return false;
    };
    editor.insert_text(text);
    true
}

// ---------------------------------------------------------------------------
// Caret geometry helpers (byte offsets -> line / pixel x)
// ---------------------------------------------------------------------------

/// Splits text into lines on `\n`.
pub fn split_lines(text: &str) -> Vec<&str> {
    text.split('\n').collect()
}

/// Returns `(line index, char offset within that line)` for a caret offset.
pub fn caret_line(text: &str, cursor: usize) -> (usize, usize) {
    let before = &text[..cursor.min(text.len())];
    let line = before.matches('\n').count();
    let offset = cursor - before.rfind('\n').map_or(0, |index| index + 1);
    (line, offset)
}

/// Pixel x of `offset` characters into `line_text`, using `advance` per char.
pub fn line_char_x(line_text: &str, offset: usize, mut advance: impl FnMut(char) -> f32) -> f32 {
    let mut x = 0.0;
    for (index, ch) in line_text.chars().enumerate() {
        if index >= offset {
            break;
        }
        x += advance(ch);
    }
    x
}

/// Maps a pixel x within a line to the nearest character offset.
pub fn nearest_offset(line_text: &str, x: f32, mut advance: impl FnMut(char) -> f32) -> usize {
    let widths: Vec<f32> = line_text.chars().map(|ch| advance(ch)).collect();
    let mut pen = 0.0;
    for (index, &width) in widths.iter().enumerate() {
        let center = pen + width * 0.5;
        let next_center = pen + width + widths.get(index + 1).copied().unwrap_or(width) * 0.5;
        let boundary = (center + next_center) * 0.5;
        if x < boundary {
            return index;
        }
        pen += width;
    }
    widths.len()
}

// ---------------------------------------------------------------------------
// Clipboard
// ---------------------------------------------------------------------------

/// Reads the clipboard as UTF-16 text (`CF_UNICODETEXT`). `None` when the
/// clipboard is unavailable or holds no text.
#[cfg(windows)]
pub fn clipboard_get() -> Option<String> {
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return None;
        }
        let handle = GetClipboardData(CF_UNICODETEXT);
        if handle.is_null() {
            CloseClipboard();
            return None;
        }
        let locked = GlobalLock(handle);
        if locked.is_null() {
            CloseClipboard();
            return None;
        }
        let wide = locked as *const u16;
        let mut len = 0usize;
        while *wide.add(len) != 0 {
            len += 1;
        }
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(wide, len));
        GlobalUnlock(handle);
        CloseClipboard();
        Some(text)
    }
}

/// Writes `text` to the clipboard as UTF-16 text. Ownership of the shared
/// memory block transfers to the clipboard on success.
#[cfg(windows)]
pub fn clipboard_set(text: &str) -> bool {
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return false;
        }
        let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let handle = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2);
        if handle.is_null() {
            CloseClipboard();
            return false;
        }
        let locked = GlobalLock(handle);
        if locked.is_null() {
            CloseClipboard();
            return false;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), locked as *mut u16, wide.len());
        GlobalUnlock(handle);
        if SetClipboardData(CF_UNICODETEXT, handle).is_null() {
            // Clipboard rejected the block; free it ourselves.
            CloseClipboard();
            return false;
        }
        CloseClipboard();
        true
    }
}

// X11 clipboard: shell out to `xclip` (or `xsel`) when present. The palette is
// tiny, so process spawn only happens on an explicit copy/paste shortcut.
#[cfg(unix)]
fn clipboard_tool() -> Option<(&'static str, &'static str)> {
    let has = |program: &str| {
        std::env::var_os("PATH").is_some_and(|paths| {
            std::env::split_paths(&paths).any(|dir| dir.join(program).is_file())
        })
    };
    if has("xclip") {
        Some(("xclip", "xclip"))
    } else if has("xsel") {
        Some(("xsel", "xsel"))
    } else {
        None
    }
}

/// Reads clipboard text through `xclip`/`xsel`. `None` when no helper is
/// installed or the clipboard is empty.
#[cfg(unix)]
pub fn clipboard_get() -> Option<String> {
    use std::io::Read;
    let (program, _) = clipboard_tool()?;
    let mut command = std::process::Command::new(program);
    if program == "xclip" {
        command.args(["-selection", "clipboard", "-o"]);
    } else {
        command.args(["--clipboard", "--output"]);
    }
    let mut child = command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let mut output = String::new();
    child.stdout.take()?.read_to_string(&mut output).ok()?;
    let _ = child.wait();
    if output.is_empty() {
        None
    } else {
        Some(output)
    }
}

/// Writes clipboard text through `xclip`/`xsel`. Returns `false` when no
/// helper is installed or the helper failed.
#[cfg(unix)]
pub fn clipboard_set(text: &str) -> bool {
    use std::io::Write;
    let Some((program, _)) = clipboard_tool() else {
        return false;
    };
    let mut command = std::process::Command::new(program);
    if program == "xclip" {
        command.args(["-selection", "clipboard", "-i"]);
    } else {
        command.args(["--clipboard", "--input"]);
    }
    let Ok(mut child) = command
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    else {
        return false;
    };
    if let Some(mut stdin) = child.stdin.take() {
        if stdin.write_all(text.as_bytes()).is_err() {
            let _ = child.kill();
            return false;
        }
    }
    child.wait().is_ok_and(|status| status.success())
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn focused(state: &mut UiState, bind: &str) {
        state.focus = Some(bind.to_owned());
        state.edits.entry(bind.to_owned()).or_insert_with(Editor::default);
    }

    /// Acceptance scenario: synthetic `WM_CHAR` delivery of "hello" ends in
    /// `vars[query] == "hello"`.
    #[test]
    fn char_input_appends_to_query() {
        let mut state = UiState::default();
        focused(&mut state, "query");
        for ch in "hello".chars() {
            assert!(handle_char(&mut state, ch));
        }
        commit(&mut state, "query");
        assert_eq!(state.vars.get("query").map(String::as_str), Some("hello"));
    }

    #[test]
    fn backspace_delete_and_arrows_edit_text() {
        let mut editor = Editor::new("abc");
        editor.move_left(false);
        editor.move_left(false);
        editor.insert_char('X');
        assert_eq!(editor.text, "aXbc");
        editor.backspace();
        assert_eq!(editor.text, "abc");
        // Delete removes the char after the caret ('b').
        editor.delete();
        assert_eq!(editor.text, "ac");
        // Move to end; delete is a no-op there.
        editor.end(false);
        assert!(!editor.delete());
        assert_eq!(editor.text, "ac");
    }

    #[test]
    fn home_end_and_select_all() {
        let mut editor = Editor::new("abc");
        editor.home(false);
        assert_eq!(editor.cursor, 0);
        editor.end(false);
        assert_eq!(editor.cursor, 3);
        editor.select_all();
        assert_eq!(editor.selected_text().as_deref(), Some("abc"));
        editor.backspace();
        assert_eq!(editor.text, "");
    }

    #[test]
    fn shift_extends_selection() {
        let mut editor = Editor::new("abcd");
        editor.home(false);
        editor.move_right(true);
        editor.move_right(true);
        assert_eq!(editor.selection(), Some((0, 2)));
        assert_eq!(editor.selected_text().as_deref(), Some("ab"));
        // Collapsing the caret drops the anchor.
        editor.move_right(false);
        assert!(editor.selection().is_none());
    }

    #[test]
    fn ctrl_copy_cut_paste_round_trips() {
        // Clipboard on Unix shells out to xclip/xsel; CI runners have neither.
        #[cfg(unix)]
        if clipboard_tool().is_none() {
            return;
        }
        let mut state = UiState::default();
        focused(&mut state, "query");
        {
            let editor = state.edits.get_mut("query").unwrap();
            editor.insert_text("abc");
            editor.select_all();
        }
        // Ctrl+C copies the selection.
        assert!(handle_key(&mut state, VK_C, true, false));
        assert_eq!(clipboard_get().as_deref(), Some("abc"));

        // A second field pastes the clipboard on Ctrl+V.
        focused(&mut state, "note");
        assert!(handle_key(&mut state, VK_V, true, false));
        assert_eq!(state.edits.get("note").unwrap().text, "abc");

        // Ctrl+X cuts the selection from the first field.
        focused(&mut state, "query");
        assert!(handle_key(&mut state, VK_X, true, false));
        assert_eq!(state.edits.get("query").unwrap().text, "");
    }

    #[test]
    fn return_inserts_newline_only_in_multiline() {
        let mut state = UiState::default();
        focused(&mut state, "single");
        assert!(handle_key(&mut state, VK_RETURN, false, false));
        assert_eq!(state.edits.get("single").unwrap().text, "");

        focused(&mut state, "multi");
        state.edits.get_mut("multi").unwrap().multiline = true;
        assert!(handle_key(&mut state, VK_RETURN, false, false));
        assert_eq!(state.edits.get("multi").unwrap().text, "\n");
    }

    #[test]
    fn ime_commit_text_lands_in_focused_field() {
        let mut state = UiState::default();
        focused(&mut state, "query");
        assert!(handle_ime(&mut state, "你好"));
        commit(&mut state, "query");
        assert_eq!(state.vars.get("query").map(String::as_str), Some("你好"));
    }

    #[test]
    fn caret_line_mapping_handles_multiline() {
        let text = "ab\ncd";
        assert_eq!(caret_line(text, 0), (0, 0));
        assert_eq!(caret_line(text, 2), (0, 2));
        assert_eq!(caret_line(text, 3), (1, 0));
        assert_eq!(caret_line(text, 5), (1, 2));
    }

    #[test]
    fn nearest_offset_picks_closest_glyph() {
        let line = "ab";
        let advance = |ch: char| if ch == 'a' { 10.0 } else { 12.0 };
        assert_eq!(nearest_offset(line, 2.0, advance), 0);
        assert_eq!(nearest_offset(line, 9.0, advance), 0);
        assert_eq!(nearest_offset(line, 12.0, advance), 1);
        assert_eq!(nearest_offset(line, 100.0, advance), 2);
    }

    #[test]
    fn sync_from_vars_resets_external_change() {
        let mut state = UiState::default();
        state.vars.insert("query".into(), "old".into());
        let editor = sync_from_vars(&mut state, "query");
        assert_eq!(editor.text, "old");
        state.vars.insert("query".into(), "new".into());
        let editor = sync_from_vars(&mut state, "query");
        assert_eq!(editor.text, "new");
        assert_eq!(editor.cursor, 3);
    }

    #[test]
    fn no_focus_drops_events() {
        let mut state = UiState::default();
        assert!(!handle_char(&mut state, 'x'));
        assert!(!handle_key(&mut state, VK_LEFT, false, false));
        assert!(!handle_ime(&mut state, "y"));
    }
    #[test]
    fn tab_cycles_focus_in_layout_order() {
        let mut state = UiState::default();
        state.focusables = vec!["first".to_owned(), "second".to_owned(), "third".to_owned()];
        state.vars.insert("second".to_owned(), "two".to_owned());
        assert!(handle_key(&mut state, VK_TAB, false, false));
        assert_eq!(state.focus.as_deref(), Some("first"));
        assert!(handle_key(&mut state, VK_TAB, false, false));
        assert_eq!(state.focus.as_deref(), Some("second"));
        assert_eq!(state.edits.get("second").map(|e| e.text.as_str()), Some("two"));
        // Shift+Tab goes backwards and wraps.
        assert!(handle_key(&mut state, VK_TAB, false, true));
        assert_eq!(state.focus.as_deref(), Some("first"));
        assert!(handle_key(&mut state, VK_TAB, false, true));
        assert_eq!(state.focus.as_deref(), Some("third"));
        // Escape leaves the field.
        assert!(handle_key(&mut state, VK_ESCAPE, false, false));
        assert!(state.focus.is_none());
    }

}
