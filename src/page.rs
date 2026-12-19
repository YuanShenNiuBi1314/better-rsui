//! Dynamic pages: a shell document can host pages that are discovered, loaded
//! and replaced at runtime.
//!
//! A page is any XML document whose root is `<Page id="…" title="…">`. Files
//! dropped into the page directory show up after a rescan; a page that fails to
//! parse is reported in place without taking the shell down.
//!
//! Rust callers can implement [`Page`] directly when the document is generated
//! rather than read from disk.

use crate::{Document, Error, Result};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::SystemTime;

/// Where a page's document comes from.
#[derive(Clone, Debug)]
pub enum PageSource {
    /// A file on disk, re-read when it changes.
    File(PathBuf),
    /// A document literal baked into the binary.
    Inline(String),
}

impl PageSource {
    /// Parses the source into a validated document.
    ///
    /// # Errors
    /// Returns an I/O or XML validation error.
    pub fn load(&self) -> Result<Document> {
        match self {
            Self::File(path) => Document::load(path),
            Self::Inline(xml) => Document::parse(xml),
        }
    }

    fn modified(&self) -> Option<SystemTime> {
        match self {
            Self::File(path) => fs::metadata(path)
                .ok()
                .and_then(|meta| meta.modified().ok()),
            Self::Inline(_) => None,
        }
    }

    fn path(&self) -> Option<&Path> {
        match self {
            Self::File(path) => Some(path),
            Self::Inline(_) => None,
        }
    }
}

/// One page the shell can display.
pub trait Page {
    /// Stable identifier used by `{{ page }}` bindings and actions.
    fn id(&self) -> &str;
    /// Label shown in the page strip.
    fn title(&self) -> String;
    /// Source document.
    fn source(&self) -> PageSource;
}

/// A file-backed page with an explicit id and title.
#[derive(Clone, Debug)]
pub struct XmlPage {
    id: String,
    title: String,
    source: PageSource,
}

impl XmlPage {
    /// Creates a page from a path; the file is not read until it is shown.
    #[must_use]
    pub fn file(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let id = path.file_stem().map_or_else(
            || "page".to_owned(),
            |stem| stem.to_string_lossy().into_owned(),
        );
        Self {
            title: id.clone(),
            id,
            source: PageSource::File(path),
        }
    }

    /// Overrides the strip label.
    #[must_use]
    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }

    /// Overrides the identifier.
    #[must_use]
    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = id.into();
        self
    }

    /// Creates a page from an in-memory document.
    #[must_use]
    pub fn inline(id: impl Into<String>, title: impl Into<String>, xml: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            source: PageSource::Inline(xml.into()),
        }
    }
}

impl Page for XmlPage {
    fn id(&self) -> &str {
        &self.id
    }

    fn title(&self) -> String {
        self.title.clone()
    }

    fn source(&self) -> PageSource {
        self.source.clone()
    }
}

/// What the renderer sees for one page.
pub enum PageView<'a> {
    /// A parsed document ready to draw.
    Ready(&'a Document),
    /// The page exists but failed to load; the message is shown in place.
    Failed(&'a str),
    /// No page with that id.
    Missing,
}

struct Entry {
    id: String,
    title: String,
    source: PageSource,
    modified: Option<SystemTime>,
    document: Option<Document>,
    error: Option<String>,
}

impl Entry {
    fn new(page: &dyn Page) -> Self {
        Self {
            id: page.id().to_owned(),
            title: page.title(),
            modified: page.source().modified(),
            source: page.source(),
            document: None,
            error: None,
        }
    }

    fn load(&mut self, shared_styles: &[crate::StyleRule]) {
        match self.source.load() {
            Ok(mut document) => {
                document.apply_shared_styles(shared_styles);
                self.document = Some(document);
                self.error = None;
            }
            Err(error) => {
                self.document = None;
                self.error = Some(error.to_string());
            }
        }
        self.modified = self.source.modified();
    }

    fn changed_on_disk(&self) -> bool {
        match (&self.source, self.modified) {
            (PageSource::Inline(_), _) => false,
            (PageSource::File(_), Some(known)) => self.source.modified() != Some(known),
            (PageSource::File(_), None) => true,
        }
    }
}

/// Ordered collection of pages plus their cached documents.
#[derive(Default)]
pub struct PageRegistry {
    entries: Vec<Entry>,
    dir: Option<PathBuf>,
    active: Option<String>,
    /// The shell document's stylesheet, merged into every page it hosts.
    shared_styles: Vec<crate::StyleRule>,
}

impl PageRegistry {
    /// Creates an empty registry.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds or replaces a page. Documents are loaded lazily.
    pub fn add(&mut self, page: &dyn Page) -> &mut Self {
        self.entries.retain(|entry| entry.id != page.id());
        self.entries.push(Entry::new(page));
        self
    }

    /// Gives the registry the shell's stylesheet rules. Pages already parsed
    /// are dropped so the next view merges the rules into them.
    pub fn set_shared_styles(&mut self, rules: Vec<crate::StyleRule>) {
        self.shared_styles = rules;
        for entry in &mut self.entries {
            entry.document = None;
            entry.error = None;
        }
    }

    /// Removes a page by id.
    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.entries.len();
        self.entries.retain(|entry| entry.id != id);
        if self.active.as_deref() == Some(id) {
            self.active = None;
        }
        self.entries.len() != before
    }

    /// Id, label and whether the last load failed, in registration order.
    #[must_use]
    pub fn infos(&self) -> Vec<(String, String, bool)> {
        self.entries
            .iter()
            .map(|entry| (entry.id.clone(), entry.title.clone(), entry.error.is_some()))
            .collect()
    }

    /// Number of registered pages.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether no page is registered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Directory this registry rescans, when it was created from one.
    #[must_use]
    pub fn dir(&self) -> Option<&Path> {
        self.dir.as_deref()
    }

    /// Sets the active page id.
    pub fn set_active(&mut self, id: &str) {
        self.active = Some(id.to_owned());
    }

    /// Active page id, falling back to the first registered page.
    #[must_use]
    pub fn active_id(&self) -> Option<String> {
        self.active
            .clone()
            .filter(|id| self.entries.iter().any(|entry| &entry.id == id))
            .or_else(|| self.entries.first().map(|entry| entry.id.clone()))
    }

    /// Loads the page if needed and returns what to draw.
    pub fn view(&mut self, id: &str) -> PageView<'_> {
        let Some(index) = self.entries.iter().position(|entry| entry.id == id) else {
            return PageView::Missing;
        };
        if self.entries[index].document.is_none() && self.entries[index].error.is_none() {
            let styles = std::mem::take(&mut self.shared_styles);
            self.entries[index].load(&styles);
            self.shared_styles = styles;
        }
        match (&self.entries[index].document, &self.entries[index].error) {
            (Some(document), _) => PageView::Ready(document),
            (None, Some(error)) => PageView::Failed(error),
            (None, None) => PageView::Missing,
        }
    }

    /// Drops cached documents so the next frame re-reads every file.
    pub fn reload_all(&mut self) {
        for entry in &mut self.entries {
            entry.document = None;
            entry.error = None;
            entry.modified = entry.source.modified();
        }
    }

    /// Scans `dir` for `*.xml` files whose root is `<Page>`.
    ///
    /// Existing pages are kept (so state and the active page survive), changed
    /// files are marked for reload, and removed files are dropped.
    ///
    /// # Errors
    /// Returns an I/O error when the directory cannot be read.
    pub fn scan(&mut self, dir: impl Into<PathBuf>) -> Result<usize> {
        let dir = dir.into();
        let mut found: Vec<(String, String, PathBuf)> = Vec::new();
        let entries = fs::read_dir(&dir).map_err(|source| Error::Io {
            path: dir.clone(),
            source,
        })?;
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("xml") {
                continue;
            }
            let Ok(document) =
                Document::parse(&fs::read_to_string(&path).map_err(|source| Error::Io {
                    path: path.clone(),
                    source,
                })?)
            else {
                // A broken file still gets a slot so the shell can report it.
                let id = path.file_stem().map_or_else(
                    || "page".to_owned(),
                    |stem| stem.to_string_lossy().into_owned(),
                );
                found.push((id.clone(), id, path));
                continue;
            };
            if document.root.kind != crate::NodeKind::Page {
                // A shell in the same folder is not a page.
                continue;
            }
            let stem = path.file_stem().map_or_else(
                || "page".to_owned(),
                |stem| stem.to_string_lossy().into_owned(),
            );
            let id = document.root.attr("id").map_or(stem, str::to_owned);
            let title = document
                .root
                .attr("title")
                .map_or_else(|| id.clone(), str::to_owned);
            found.push((id, title, path));
        }
        found.sort_by(|left, right| left.0.cmp(&right.0));
        let scanned: Vec<PathBuf> = found.iter().map(|(_, _, path)| path.clone()).collect();
        self.entries.retain(|entry| match entry.source.path() {
            Some(path) => scanned.iter().any(|scanned| scanned == path),
            None => true,
        });

        for (id, title, path) in found {
            if let Some(existing) = self.entries.iter_mut().find(|entry| entry.id == id) {
                existing.title = title;
                if existing.changed_on_disk() {
                    existing.source = PageSource::File(path);
                    existing.document = None;
                    existing.error = None;
                    existing.modified = existing.source.modified();
                }
            } else {
                self.entries.push(Entry {
                    id,
                    title,
                    modified: PageSource::File(path.clone()).modified(),
                    source: PageSource::File(path),
                    document: None,
                    error: None,
                });
            }
        }
        self.dir = Some(dir);
        Ok(self.entries.len())
    }

    /// Forces one page to be re-read, including its error state.
    ///
    /// Returns `false` when no page carries that id.
    pub fn reload(&mut self, id: &str) -> bool {
        let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == id) else {
            return false;
        };
        entry.document = None;
        entry.error = None;
        let styles = std::mem::take(&mut self.shared_styles);
        entry.load(&styles);
        self.shared_styles = styles;
        true
    }

    /// Re-reads changed files. Returns the ids that were reloaded.
    pub fn refresh_changed(&mut self) -> Vec<String> {
        let mut reloaded = Vec::new();
        let styles = std::mem::take(&mut self.shared_styles);
        for entry in &mut self.entries {
            if entry.changed_on_disk() {
                entry.load(&styles);
                reloaded.push(entry.id.clone());
            }
        }
        self.shared_styles = styles;
        reloaded
    }
}

impl std::fmt::Debug for PageRegistry {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PageRegistry")
            .field("pages", &self.infos())
            .field("active", &self.active)
            .field("dir", &self.dir)
            .field("entries", &self.entries.len())
            .finish_non_exhaustive()
    }
}

/// Shared, thread-safe page registry.
pub type SharedPages = Arc<RwLock<PageRegistry>>;

/// Creates an empty shared registry.
#[must_use]
pub fn shared() -> SharedPages {
    Arc::new(RwLock::new(PageRegistry::default()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn write(path: &Path, body: &str) {
        let mut file = fs::File::create(path).unwrap();
        file.write_all(body.as_bytes()).unwrap();
    }

    #[test]
    fn scans_a_directory_and_sorts_by_id() {
        let dir = tempfile::tempdir().unwrap();
        write(
            &dir.path().join("settings.xml"),
            r#"<Page id="settings" title="Settings"><Text>s</Text></Page>"#,
        );
        write(
            &dir.path().join("overview.xml"),
            r#"<Page id="overview" title="Overview"><Text>o</Text></Page>"#,
        );
        let mut registry = PageRegistry::new();
        assert_eq!(registry.scan(dir.path()).unwrap(), 2);
        let infos = registry.infos();
        assert_eq!(infos[0].0, "overview");
        assert_eq!(infos[0].1, "Overview");
        assert!(!infos[0].2);
    }

    #[test]
    fn a_broken_page_is_reported_but_does_not_hide_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        write(
            &dir.path().join("good.xml"),
            r#"<Page id="good" title="Good"><Text>ok</Text></Page>"#,
        );
        write(
            &dir.path().join("bad.xml"),
            "<Page id=\"bad\"><Unknown /></Page>",
        );
        let mut registry = PageRegistry::new();
        registry.scan(dir.path()).unwrap();
        assert!(matches!(registry.view("good"), PageView::Ready(_)));
        assert!(matches!(registry.view("bad"), PageView::Failed(_)));
    }

    #[test]
    fn adding_a_file_is_picked_up_by_a_rescan() {
        let dir = tempfile::tempdir().unwrap();
        write(
            &dir.path().join("one.xml"),
            r#"<Page id="one" title="One"><Text>1</Text></Page>"#,
        );
        let mut registry = PageRegistry::new();
        registry.scan(dir.path()).unwrap();
        write(
            &dir.path().join("two.xml"),
            r#"<Page id="two" title="Two"><Text>2</Text></Page>"#,
        );
        registry.scan(dir.path()).unwrap();
        assert_eq!(registry.len(), 2);
        assert!(matches!(registry.view("two"), PageView::Ready(_)));
    }
}
