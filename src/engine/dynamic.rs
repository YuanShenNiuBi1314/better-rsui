//! Runtime hot-loadable dynamic pages.
//!
//! A page registered through [`DynamicPages`] is served by the XML interpreter
//! immediately (no compile wait). In the background a `rustc --crate-type=cdylib`
//! job compiles the same markup into a native shared library that carries the
//! page as a binary snapshot; when the job finishes the host swaps the
//! interpreter result for the compiled snapshot. A failed compile leaves the
//! interpreted version live and records a toast message.
//!
//! This module owns only per-page metadata and background compile channels; the
//! render map (`HashMap<String, Document>`) stays owned by the app host.

use crate::Document;
use crate::engine::layout::UiState;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

static COMPILE_COUNTER: AtomicU64 = AtomicU64::new(0);

/// How a live page is currently served.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageOrigin {
    /// Parsed XML, served by the interpreter (fast path).
    Interpreted,
    /// Served from a compiled cdylib snapshot after a hot swap.
    Compiled,
}

/// Lifecycle of the background native compile for one page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CompileStatus {
    /// XML parsed; the compile thread has not reported yet.
    Pending,
    /// Compile succeeded and the snapshot is installed.
    Ready,
    /// Compile failed; the interpreter result is retained and a toast was shown.
    Failed(String),
}

enum Outcome {
    Ready(PathBuf),
    Failed(String),
}

struct Entry {
    origin: PageOrigin,
    status: CompileStatus,
    compiled: Option<PathBuf>,
    receiver: Option<Receiver<Outcome>>,
}

/// Owns the dynamic-page registry and drains background compile results on the
/// UI thread (via [`DynamicPages::poll`]).
pub struct DynamicPages {
    entries: HashMap<String, Entry>,
}

impl DynamicPages {
    /// Creates an empty registry.
    #[must_use]
    pub fn new() -> Self {
        Self {
            entries: HashMap::new(),
        }
    }

    /// Parses the XML immediately and starts a background compile into `dir`.
    ///
    /// Returns the interpreted document for the caller to install in the render
    /// map. Validation failures are returned before any thread is spawned.
    ///
    /// # Errors
    /// Returns the XML/validation error when the markup cannot be parsed.
    pub fn register(&mut self, name: &str, xml: &str, dir: &Path) -> Result<Document, String> {
        let document = Document::parse_named(xml, name).map_err(|error| error.to_string())?;
        self.spawn_compile(name, xml, dir);
        Ok(document)
    }

    /// Re-parses the XML and restarts the background compile for an existing or
    /// brand-new page. Replaces any previous pending compile for that name.
    ///
    /// # Errors
    /// Returns the XML/validation error when the markup cannot be parsed.
    pub fn reload(&mut self, name: &str, xml: &str, dir: &Path) -> Result<Document, String> {
        let document = Document::parse_named(xml, name).map_err(|error| error.to_string())?;
        self.spawn_compile(name, xml, dir);
        Ok(document)
    }

    /// Removes a page and its pending compile. Returns `true` if it existed.
    pub fn remove(&mut self, name: &str) -> bool {
        self.entries.remove(name).is_some()
    }

    /// Drains finished background compiles.
    ///
    /// On a successful compile the compiled snapshot replaces the document in
    /// `pages`. On failure the interpreted document is kept and a toast is raised
    /// on `state`. Pending jobs are left alone until the next poll.
    pub fn poll(&mut self, state: &mut UiState, pages: &mut HashMap<String, Document>) {
        let names: Vec<String> = self.entries.keys().cloned().collect();
        for name in names {
            let Some(entry) = self.entries.get_mut(&name) else {
                continue;
            };
            let Some(receiver) = entry.receiver.as_ref() else {
                continue;
            };
            match receiver.try_recv() {
                Ok(outcome) => {
                    entry.receiver = None;
                    self.apply_outcome(&name, outcome, state, pages);
                }
                Err(_) => {}
            }
        }
    }

    /// How the named page is currently served, if registered.
    pub fn origin(&self, name: &str) -> Option<PageOrigin> {
        self.entries.get(name).map(|entry| entry.origin)
    }

    /// Compile lifecycle of the named page, if registered.
    pub fn status(&self, name: &str) -> Option<CompileStatus> {
        self.entries.get(name).map(|entry| entry.status.clone())
    }

    /// Path of the installed compiled library, once the page is [`Compiled`].
    ///
    /// [`Compiled`]: PageOrigin::Compiled
    pub fn compiled_path(&self, name: &str) -> Option<&Path> {
        self.entries.get(name).and_then(|entry| entry.compiled.as_deref())
    }

    /// Whether the named page is registered.
    pub fn contains(&self, name: &str) -> bool {
        self.entries.contains_key(name)
    }

    /// Spawns the background compile thread and stores its receiver.
    fn spawn_compile(&mut self, name: &str, xml: &str, dir: &Path) {
        let source_name = format!("{name}.xml");
        let xml_owned = xml.to_owned();
        // A loaded cdylib stays locked for the process lifetime, so every
        // compile generation gets its own library file instead of overwriting.
        let nonce = COMPILE_COUNTER.fetch_add(1, Ordering::Relaxed);
        let micros = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| duration.as_micros() as u64);
        let tag = format!("{}_{nonce}_{micros}", sanitize_tag(name));
        let dir = dir.to_path_buf();
        let (tx, rx) = mpsc::channel::<Outcome>();
        thread::spawn(move || {
            let outcome = match crate::dynamic::compile_to_library(&xml_owned, &source_name, &dir, &tag) {
                Ok(path) => Outcome::Ready(path),
                Err(error) => Outcome::Failed(error.to_string()),
            };
            let _ = tx.send(outcome);
        });
        self.entries.insert(
            name.to_owned(),
            Entry {
                origin: PageOrigin::Interpreted,
                status: CompileStatus::Pending,
                compiled: None,
                receiver: Some(rx),
            },
        );
    }

    /// Applies a finished compile outcome to the registry and the render map.
    fn apply_outcome(
        &mut self,
        name: &str,
        outcome: Outcome,
        state: &mut UiState,
        pages: &mut HashMap<String, Document>,
    ) {
        let Some(entry) = self.entries.get_mut(name) else {
            return;
        };
        match outcome {
            Outcome::Ready(path) => {
                #[cfg(windows)]
                {
                    // SAFETY: the library was produced by our own compiler from
                    // the same XML; its snapshot static array outlives the read.
                    match unsafe { crate::dynamic::load_library(&path) } {
                        Ok(document) => {
                            if let Some(page) = pages.get_mut(name) {
                                *page = document;
                            }
                            entry.origin = PageOrigin::Compiled;
                            entry.status = CompileStatus::Ready;
                            entry.compiled = Some(path);
                            return;
                        }
                        Err(error) => {
                            let message = error.to_string();
                            entry.status = CompileStatus::Failed(message.clone());
                            toast(state, format!("页面 `{name}` 编译产物加载失败，保留解释版本：{message}"));
                        }
                    }
                }
                #[cfg(not(windows))]
                {
                    entry.status = CompileStatus::Failed(
                        "compiled snapshot loading is only supported on Windows".to_owned(),
                    );
                    toast(state, format!("页面 `{name}` 当前平台不支持编译产物加载，保留解释版本"));
                }
            }
            Outcome::Failed(message) => {
                entry.status = CompileStatus::Failed(message.clone());
                toast(state, format!("页面 `{name}` 编译失败，保留解释版本：{message}"));
            }
        }
    }
}

impl Default for DynamicPages {
    fn default() -> Self {
        Self::new()
    }
}

fn toast(state: &mut UiState, message: String) {
    state.toast = Some(message);
    state.toast_until = state.time + 2.6;
}

/// Turns a page name into a safe filesystem tag (`[A-Za-z0-9_-]`).
pub(crate) fn sanitize_tag(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.') {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        out.push_str("page");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::layout::UiState;
    use std::time::{Duration, Instant};

    const PAGE_V1: &str = r#"<Ui title="Dynamic" size="480x320">
  <Column>
    <Text>Version one</Text>
    <Button id="ok" on_click="increment:clicks">Clicks: {{clicks}}</Button>
  </Column>
</Ui>"#;

    const PAGE_V2: &str = r#"<Ui title="Dynamic" size="480x320">
  <Column>
    <Text>Version two</Text>
  </Column>
</Ui>"#;

    fn poll_until_ready(pages: &mut DynamicPages, name: &str, pages_map: &mut HashMap<String, Document>) -> CompileStatus {
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            let mut state = UiState::default();
            pages.poll(&mut state, pages_map);
            let status = pages.status(name).expect("entry exists");
            if !matches!(status, CompileStatus::Pending) {
                return status;
            }
            assert!(Instant::now() < deadline, "background compile timed out");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn interpreted_page_hot_swaps_to_compiled_snapshot() {
        let dir = std::env::temp_dir().join(format!("brs_ws10_ok_{}", std::process::id()));
        let mut registry = DynamicPages::new();
        let document = registry.register("live", PAGE_V1, &dir).unwrap();
        let mut pages_map = HashMap::new();
        pages_map.insert("live".to_owned(), document);

        let status = poll_until_ready(&mut registry, "live", &mut pages_map);
        assert_eq!(status, CompileStatus::Ready);
        assert_eq!(registry.origin("live"), Some(PageOrigin::Compiled));
        assert!(registry.compiled_path("live").unwrap().exists());

        let compiled = pages_map.get("live").expect("document installed");
        let interpreted = Document::parse_named(PAGE_V1, "live").unwrap();
        // The snapshot's `source_name` is the compiler's own label; compare the
        // structural tree and stylesheet instead of the whole document.
        assert_eq!(compiled.root, interpreted.root);
        assert_eq!(compiled.styles, interpreted.styles);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn invalid_xml_is_rejected_before_compile_spawns() {
        let dir = std::env::temp_dir().join(format!("brs_ws10_bad_{}", std::process::id()));
        let mut registry = DynamicPages::new();
        let result = registry.register("broken", "<Ui><NoSuchWidget /></Ui>", &dir);
        assert!(result.is_err());
        assert!(!registry.contains("broken"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn compiler_failure_keeps_interpreted_page_and_toasts() {
        let dir = std::env::temp_dir().join(format!("brs_ws10_fail_{}", std::process::id()));
        let mut registry = DynamicPages::new();
        let document = registry.register("flaky", PAGE_V1, &dir).unwrap();
        let mut pages_map = HashMap::new();
        pages_map.insert("flaky".to_owned(), document.clone());
        let mut state = UiState::default();

        registry.apply_outcome(
            "flaky",
            Outcome::Failed("rustc exited with code 1".to_owned()),
            &mut state,
            &mut pages_map,
        );

        assert_eq!(registry.origin("flaky"), Some(PageOrigin::Interpreted));
        assert!(matches!(
            registry.status("flaky"),
            Some(CompileStatus::Failed(message)) if message.contains("rustc")
        ));
        assert_eq!(pages_map.get("flaky").unwrap(), &document, "interpreter result retained");
        assert!(state.toast.as_ref().unwrap().contains("编译失败"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn remove_then_reload_swaps_document_without_restart() {
        let dir = std::env::temp_dir().join(format!("brs_ws10_reload_{}", std::process::id()));
        let mut registry = DynamicPages::new();
        let v1 = registry.register("reloadable", PAGE_V1, &dir).unwrap();
        let mut pages_map = HashMap::new();
        pages_map.insert("reloadable".to_owned(), v1);

        assert!(registry.remove("reloadable"));
        assert!(!registry.contains("reloadable"));

        let v2 = registry.reload("reloadable", PAGE_V2, &dir).unwrap();
        pages_map.insert("reloadable".to_owned(), v2);
        let status = poll_until_ready(&mut registry, "reloadable", &mut pages_map);
        assert_eq!(status, CompileStatus::Ready);

        let compiled = pages_map.get("reloadable").unwrap();
        let interpreted_v2 = Document::parse_named(PAGE_V2, "reloadable").unwrap();
        assert_eq!(compiled.root, interpreted_v2.root);
        assert_eq!(compiled.styles, interpreted_v2.styles);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
