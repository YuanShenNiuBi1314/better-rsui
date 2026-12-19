//! Native system integration: message boxes, file/folder pickers, notifications
//! and clipboard, reachable from XML through declarative actions.
//!
//! Everything here is optional behind the `system` feature. Actions parse into
//! [`Request`] first, so the syntax is testable without opening a window.

use crate::{State, Value};
#[cfg(feature = "system")]
use std::sync::atomic::Ordering;

/// Severity of a native message box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    /// Informational dialog.
    Info,
    /// Warning dialog.
    Warning,
    /// Error dialog.
    Error,
}

/// One native side effect requested by an XML action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// Native message box with a single OK button.
    Message {
        /// Severity.
        level: Level,
        /// Window title.
        title: String,
        /// Body text.
        body: String,
    },
    /// Native yes/no dialog; the answer is written back to `key`.
    Confirm {
        /// State key receiving the boolean result.
        key: String,
        /// Window title.
        title: String,
        /// Body text.
        body: String,
    },
    /// Native open-file dialog; the chosen path is written to `key`.
    PickFile {
        /// State key receiving the path.
        key: String,
        /// Optional extension filter such as `png`.
        filter: Option<String>,
    },
    /// Native multi-select open dialog; paths are joined with `\n`.
    PickFiles {
        /// State key receiving the paths.
        key: String,
        /// Optional extension filter.
        filter: Option<String>,
    },
    /// Native folder picker.
    PickFolder {
        /// State key receiving the folder.
        key: String,
    },
    /// Native save dialog.
    SaveFile {
        /// State key receiving the path.
        key: String,
        /// Suggested file name.
        name: Option<String>,
    },
    /// Desktop notification.
    Notify {
        /// Notification title.
        title: String,
        /// Notification body.
        body: String,
    },
    /// Copy a state value to the system clipboard.
    Copy {
        /// State key to read.
        key: String,
    },
}

/// Parses a declarative system action.
///
/// Accepted forms:
///
/// ```text
/// dialog:info=Title|Body
/// dialog:warn=Title|Body
/// dialog:error=Title|Body
/// confirm:saved=Save changes?|This cannot be undone.
/// pick:file=path=*.png
/// pick:files=paths
/// pick:folder=dir
/// pick:save=path=report.txt
/// notify=Build finished|Took 12s
/// copy=name
/// ```
#[must_use]
pub fn parse(action: &str) -> Option<Request> {
    let action = action.trim();
    if let Some(rest) = action.strip_prefix("dialog:") {
        let (level, payload) = rest.split_once('=')?;
        let level = match level {
            "info" => Level::Info,
            "warn" | "warning" => Level::Warning,
            "error" => Level::Error,
            _ => return None,
        };
        let (title, body) = split_pair(payload);
        return Some(Request::Message { level, title, body });
    }
    if let Some(rest) = action.strip_prefix("confirm:") {
        let (key, payload) = rest.split_once('=')?;
        let (title, body) = split_pair(payload);
        return Some(Request::Confirm {
            key: key.trim().to_owned(),
            title,
            body,
        });
    }
    if let Some(rest) = action.strip_prefix("pick:") {
        let (kind, payload) = rest.split_once('=')?;
        let (key, argument) = match payload.split_once('=') {
            Some((key, argument)) => (key.trim().to_owned(), Some(argument.trim().to_owned())),
            None => (payload.trim().to_owned(), None),
        };
        if key.is_empty() {
            return None;
        }
        let filter = argument.filter(|value| !value.is_empty());
        return Some(match kind {
            "file" => Request::PickFile { key, filter },
            "files" => Request::PickFiles { key, filter },
            "folder" => Request::PickFolder { key },
            "save" => Request::SaveFile { key, name: filter },
            _ => return None,
        });
    }
    if let Some(rest) = action.strip_prefix("notify=") {
        let (title, body) = split_pair(rest);
        return Some(Request::Notify { title, body });
    }
    if let Some(key) = action.strip_prefix("copy=") {
        let key = key.trim();
        if key.is_empty() {
            return None;
        }
        return Some(Request::Copy {
            key: key.to_owned(),
        });
    }
    None
}

fn split_pair(payload: &str) -> (String, String) {
    match payload.split_once('|') {
        Some((title, body)) => (title.trim().to_owned(), body.trim().to_owned()),
        None => (payload.trim().to_owned(), String::new()),
    }
}

/// Executes a request from the UI thread without blocking the frame.
///
/// Dialogs, pickers and notifications are handed to a background thread; their
/// result is applied to [`State`] by [`drain`] as soon as the user answers.
/// Only the `blocking:` action prefix routes to [`execute_blocking`].
///
/// Returns whether the request was accepted.
#[cfg(feature = "system")]
pub fn execute(request: &Request, state: &mut State, context: &eframe::egui::Context) -> bool {
    match request {
        // Instant, frame-safe operations stay on the UI thread.
        Request::Copy { key } => {
            let text = state.text(key).unwrap_or_default();
            context.copy_text(text);
            return true;
        }
        _ => {}
    }
    let request = request.clone();
    let context = context.clone();
    PENDING.fetch_add(1, Ordering::Relaxed);
    std::thread::spawn(move || {
        let mut produced: Vec<(String, Value)> = Vec::new();
        match &request {
            Request::Message { level, title, body } => show_message(*level, title, body),
            Request::Confirm { key, title, body } => {
                let confirmed = rfd::MessageDialog::new()
                    .set_title(title)
                    .set_description(body)
                    .set_buttons(rfd::MessageButtons::YesNo)
                    .set_level(rfd::MessageLevel::Warning)
                    .show()
                    == rfd::MessageDialogResult::Yes;
                produced.push((key.clone(), Value::Bool(confirmed)));
            }
            Request::PickFile { key, filter } => {
                let mut dialog = rfd::FileDialog::new();
                if let Some(filter) = filter {
                    dialog = dialog.add_filter(filter, &[filter.as_str()]);
                }
                if let Some(path) = dialog.pick_file() {
                    produced.push((key.clone(), Value::Text(path.display().to_string())));
                }
            }
            Request::PickFiles { key, filter } => {
                let mut dialog = rfd::FileDialog::new();
                if let Some(filter) = filter {
                    dialog = dialog.add_filter(filter, &[filter.as_str()]);
                }
                if let Some(paths) = dialog.pick_files() {
                    let joined = paths
                        .iter()
                        .map(|path| path.display().to_string())
                        .collect::<Vec<_>>()
                        .join("\n");
                    produced.push((key.clone(), Value::Text(joined)));
                }
            }
            Request::PickFolder { key } => {
                if let Some(path) = rfd::FileDialog::new().pick_folder() {
                    produced.push((key.clone(), Value::Text(path.display().to_string())));
                }
            }
            Request::SaveFile { key, name } => {
                let mut dialog = rfd::FileDialog::new();
                if let Some(name) = name {
                    dialog = dialog.set_file_name(name);
                }
                if let Some(path) = dialog.save_file() {
                    produced.push((key.clone(), Value::Text(path.display().to_string())));
                }
            }
            Request::Notify { title, body } => notification(title, body),
            Request::Copy { .. } => {}
        }
        PENDING.fetch_sub(1, Ordering::Relaxed);
        if let Ok(mut queue) = results().lock() {
            queue.extend(produced);
        }
        context.request_repaint();
    });
    true
}

#[cfg(feature = "system")]
fn show_message(level: Level, title: &str, body: &str) {
    let dialog = rfd::MessageDialog::new()
        .set_title(title)
        .set_description(body)
        .set_buttons(rfd::MessageButtons::Ok);
    let dialog = match level {
        Level::Info => dialog.set_level(rfd::MessageLevel::Info),
        Level::Warning => dialog.set_level(rfd::MessageLevel::Warning),
        Level::Error => dialog.set_level(rfd::MessageLevel::Error),
    };
    dialog.show();
}

/// Executes a request synchronously on the calling thread. Used when the XML
/// action carries the explicit `blocking:` prefix, e.g.
/// `blocking:pick:file=path=*.png`. The UI freezes until the user answers.
#[cfg(feature = "system")]
pub fn execute_blocking(
    request: &Request,
    state: &mut State,
    context: &eframe::egui::Context,
) -> bool {
    match request {
        Request::Message { level, title, body } => {
            let dialog = rfd::MessageDialog::new()
                .set_title(title)
                .set_description(body)
                .set_buttons(rfd::MessageButtons::Ok);
            let dialog = match level {
                Level::Info => dialog.set_level(rfd::MessageLevel::Info),
                Level::Warning => dialog.set_level(rfd::MessageLevel::Warning),
                Level::Error => dialog.set_level(rfd::MessageLevel::Error),
            };
            dialog.show();
            true
        }
        Request::Confirm { key, title, body } => {
            let confirmed = rfd::MessageDialog::new()
                .set_title(title)
                .set_description(body)
                .set_buttons(rfd::MessageButtons::YesNo)
                .set_level(rfd::MessageLevel::Warning)
                .show()
                == rfd::MessageDialogResult::Yes;
            state.set(key.as_str(), confirmed);
            true
        }
        Request::PickFile { key, filter } => {
            let mut dialog = rfd::FileDialog::new();
            if let Some(filter) = filter {
                dialog = dialog.add_filter(filter, &[filter.as_str()]);
            }
            if let Some(path) = dialog.pick_file() {
                state.set(key.as_str(), Value::Text(path.display().to_string()));
            }
            true
        }
        Request::PickFiles { key, filter } => {
            let mut dialog = rfd::FileDialog::new();
            if let Some(filter) = filter {
                dialog = dialog.add_filter(filter, &[filter.as_str()]);
            }
            if let Some(paths) = dialog.pick_files() {
                let joined = paths
                    .iter()
                    .map(|path| path.display().to_string())
                    .collect::<Vec<_>>()
                    .join("\n");
                state.set(key.as_str(), Value::Text(joined));
            }
            true
        }
        Request::PickFolder { key } => {
            if let Some(path) = rfd::FileDialog::new().pick_folder() {
                state.set(key.as_str(), Value::Text(path.display().to_string()));
            }
            true
        }
        Request::SaveFile { key, name } => {
            let mut dialog = rfd::FileDialog::new();
            if let Some(name) = name {
                dialog = dialog.set_file_name(name);
            }
            if let Some(path) = dialog.save_file() {
                state.set(key.as_str(), Value::Text(path.display().to_string()));
            }
            true
        }
        Request::Notify { title, body } => {
            notification(title, body);
            true
        }
        Request::Copy { key } => {
            let text = state.text(key).unwrap_or_default();
            context.copy_text(text);
            true
        }
    }
}

#[cfg(feature = "system")]
type ResultQueue = std::sync::Mutex<Vec<(String, Value)>>;

#[cfg(feature = "system")]
fn results() -> &'static ResultQueue {
    static QUEUE: std::sync::OnceLock<ResultQueue> = std::sync::OnceLock::new();
    QUEUE.get_or_init(|| std::sync::Mutex::new(Vec::new()))
}

#[cfg(feature = "system")]
static PENDING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Number of background system dialogs currently open.
#[cfg(feature = "system")]
#[must_use]
pub fn pending() -> usize {
    PENDING.load(Ordering::Relaxed)
}

/// Applies results produced by background dialogs and pickers to `state`.
/// Called by the runtime at the start of every frame; returns how many values
/// were applied (a non-zero count also means new state arrived).
#[cfg(feature = "system")]
pub fn drain(state: &mut State) -> usize {
    let finished = match results().lock() {
        Ok(mut queue) => std::mem::take(&mut *queue),
        Err(poisoned) => std::mem::take(&mut *poisoned.into_inner()),
    };
    let count = finished.len();
    for (key, value) in finished {
        state.set(key, value);
    }
    count
}

/// Posts a desktop notification, degrading to stderr when the platform refuses.
#[cfg(feature = "system")]
pub fn notification(title: &str, body: &str) {
    match notify_rust::Notification::new()
        .summary(title)
        .body(body)
        .appname("bettterrsui")
        .show()
    {
        Ok(_) => {}
        Err(error) => eprintln!("bettterrsui: notification failed: {error}"),
    }
}

/// Without the `system` feature, requests are reported but not executed.
#[cfg(not(feature = "system"))]
pub fn execute(request: &Request, _state: &mut State, _context: &eframe::egui::Context) -> bool {
    eprintln!("bettterrsui: `system` feature disabled, ignored {request:?}");
    true
}

/// Without the `system` feature, blocking execution is a no-op too.
#[cfg(not(feature = "system"))]
pub fn execute_blocking(
    request: &Request,
    state: &mut State,
    context: &eframe::egui::Context,
) -> bool {
    execute(request, state, context)
}

/// Without the `system` feature there is never a pending result.
#[cfg(not(feature = "system"))]
pub fn drain(_state: &mut State) -> usize {
    0
}

/// Without the `system` feature, notifications fall back to stderr.
#[cfg(not(feature = "system"))]
pub fn notification(title: &str, body: &str) {
    eprintln!("bettterrsui: notification `{title}`: {body}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_dialog_levels() {
        assert_eq!(
            parse("dialog:info=Saved|All changes written"),
            Some(Request::Message {
                level: Level::Info,
                title: "Saved".into(),
                body: "All changes written".into(),
            })
        );
        assert!(matches!(
            parse("dialog:error=Oops"),
            Some(Request::Message {
                level: Level::Error,
                ..
            })
        ));
        assert!(parse("dialog:nope=x").is_none());
    }

    #[test]
    fn parses_confirm_with_a_state_key() {
        assert_eq!(
            parse("confirm:saved=Save changes?|Cannot be undone"),
            Some(Request::Confirm {
                key: "saved".into(),
                title: "Save changes?".into(),
                body: "Cannot be undone".into(),
            })
        );
    }

    #[test]
    fn parses_pickers_with_optional_filters() {
        assert_eq!(
            parse("pick:file=path=*.png"),
            Some(Request::PickFile {
                key: "path".into(),
                filter: Some("*.png".into()),
            })
        );
        assert_eq!(
            parse("pick:folder=dir"),
            Some(Request::PickFolder { key: "dir".into() })
        );
        assert_eq!(
            parse("pick:save=target=report.txt"),
            Some(Request::SaveFile {
                key: "target".into(),
                name: Some("report.txt".into()),
            })
        );
        assert!(parse("pick:teleport=x").is_none());
    }

    #[test]
    fn parses_notifications_and_clipboard() {
        assert_eq!(
            parse("notify=Build finished|Took 12s"),
            Some(Request::Notify {
                title: "Build finished".into(),
                body: "Took 12s".into(),
            })
        );
        assert_eq!(
            parse("copy=name"),
            Some(Request::Copy { key: "name".into() })
        );
        assert!(parse("save").is_none());
    }
}
