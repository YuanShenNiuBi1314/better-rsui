//! Dynamic pages: runtime-received XML is first interpreted, and in the
//! background compiled into a native shared library (`.dll` / `.so` / `.dylib`)
//! that ships the page as a binary snapshot. When the library is ready the
//! host swaps the interpreter result for the compiled snapshot.
//!
//! The snapshot format is a tiny length-prefixed binary encoding owned by
//! this module; the generated library has no dependencies at all — it exports
//! one `extern "C"` function returning a pointer to a static byte array.

use crate::{Document, Error, Node, NodeKind, PseudoState, Result, Selector, StyleRule};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

const MAGIC: &[u8; 4] = b"BRSP";
const FORMAT_VERSION: u32 = 1;

fn put_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put_str(out: &mut Vec<u8>, value: &str) {
    put_u32(out, value.len() as u32);
    out.extend_from_slice(value.as_bytes());
}

fn put_map(out: &mut Vec<u8>, map: &BTreeMap<String, String>) {
    put_u32(out, map.len() as u32);
    for (key, value) in map {
        put_str(out, key);
        put_str(out, value);
    }
}

fn encode_node(out: &mut Vec<u8>, node: &Node) {
    put_str(out, node.kind.name());
    put_u32(out, node.line as u32);
    put_str(out, &node.text);
    put_map(out, &node.attributes);
    put_u32(out, node.children.len() as u32);
    for child in &node.children {
        encode_node(out, child);
    }
}

/// Encodes a parsed document into the compact binary snapshot format.
#[must_use]
pub fn encode(document: &Document) -> Vec<u8> {
    let mut out = Vec::with_capacity(1024);
    out.extend_from_slice(MAGIC);
    put_u32(&mut out, FORMAT_VERSION);
    encode_node(&mut out, &document.root);
    put_u32(&mut out, document.styles.len() as u32);
    for rule in &document.styles {
        put_str(&mut out, &selector_string(&rule.selector));
        put_str(
            &mut out,
            match rule.state {
                None => "",
                Some(PseudoState::Hover) => "hover",
                Some(PseudoState::Focus) => "focus",
                Some(PseudoState::Disabled) => "disabled",
            },
        );
        put_map(&mut out, &rule.attributes);
        put_u32(&mut out, rule.line as u32);
    }
    put_u32(&mut out, document.warnings.len() as u32);
    for warning in &document.warnings {
        put_str(&mut out, warning);
    }
    put_str(&mut out, &document.source_name);
    match &document.base_dir {
        Some(dir) => {
            put_u32(&mut out, 1);
            put_str(&mut out, &dir.display().to_string());
        }
        None => put_u32(&mut out, 0),
    }
    out
}

fn selector_string(selector: &Selector) -> String {
    match selector {
        Selector::Any => "*".to_owned(),
        Selector::Tag(kind) => kind.name().to_owned(),
        Selector::Class(class) => format!(".{class}"),
        Selector::TagClass(kind, class) => format!("{}.{class}", kind.name()),
        Selector::Id(id) => format!("#{id}"),
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
    source_name: String,
}

impl Reader<'_> {
    fn fail(&self, message: &str) -> Error {
        Error::Validation {
            source_name: self.source_name.clone(),
            line: 0,
            message: format!("compiled page snapshot: {message}"),
        }
    }

    fn take(&mut self, count: usize) -> Result<&[u8]> {
        if self.pos + count > self.bytes.len() {
            return Err(self.fail("truncated"));
        }
        let slice = &self.bytes[self.pos..self.pos + count];
        self.pos += count;
        Ok(slice)
    }

    fn u32(&mut self) -> Result<u32> {
        let slice = self.take(4)?;
        Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
    }

    fn string(&mut self) -> Result<String> {
        let length = self.u32()? as usize;
        let slice = self.take(length)?;
        String::from_utf8(slice.to_vec()).map_err(|_| self.fail("invalid UTF-8"))
    }

    fn map(&mut self) -> Result<BTreeMap<String, String>> {
        let count = self.u32()? as usize;
        let mut map = BTreeMap::new();
        for _ in 0..count {
            let key = self.string()?;
            let value = self.string()?;
            map.insert(key, value);
        }
        Ok(map)
    }

    fn node(&mut self) -> Result<Node> {
        let tag = self.string()?;
        let kind = NodeKind::parse(&tag)
            .ok_or_else(|| self.fail(&format!("unknown widget kind `{tag}`")))?;
        let line = self.u32()? as usize;
        let text = self.string()?;
        let attributes = self.map()?;
        let child_count = self.u32()? as usize;
        let mut children = Vec::with_capacity(child_count.min(1024));
        for _ in 0..child_count {
            children.push(self.node()?);
        }
        Ok(Node::compiled(kind, attributes, children, text, line))
    }
}

/// Decodes a snapshot produced by [`encode`].
///
/// # Errors
/// Returns a validation error when the bytes are truncated or malformed.
pub fn decode(bytes: &[u8]) -> Result<Document> {
    let mut reader = Reader {
        bytes,
        pos: 0,
        source_name: "compiled page".into(),
    };
    if reader.take(4)? != MAGIC {
        return Err(reader.fail("bad magic"));
    }
    let version = reader.u32()?;
    if version != FORMAT_VERSION {
        return Err(reader.fail(&format!("unsupported format version {version}")));
    }
    let root = reader.node()?;
    let style_count = reader.u32()? as usize;
    let mut styles = Vec::with_capacity(style_count.min(256));
    for _ in 0..style_count {
        let selector_text = reader.string()?;
        let state_text = reader.string()?;
        let attributes = reader.map()?;
        let line = reader.u32()? as usize;
        let selector = Selector::parse(&selector_text, "compiled page", line)?;
        let state = if state_text.is_empty() {
            None
        } else {
            Some(
                PseudoState::parse(&state_text)
                    .ok_or_else(|| reader.fail(&format!("unknown state `{state_text}`")))?,
            )
        };
        styles.push(StyleRule {
            selector,
            state,
            attributes,
            line,
        });
    }
    let warning_count = reader.u32()? as usize;
    let mut warnings = Vec::with_capacity(warning_count.min(128));
    for _ in 0..warning_count {
        warnings.push(reader.string()?);
    }
    let source_name = reader.string()?;
    let has_base_dir = reader.u32()?;
    let base_dir = if has_base_dir == 1 {
        Some(PathBuf::from(reader.string()?))
    } else {
        None
    };
    Ok(Document {
        root,
        styles,
        warnings,
        source_name,
        base_dir,
    })
}

/// Rust source for a dependency-free cdylib exporting the page snapshot.
///
/// # Errors
/// Returns XML/validation errors when the markup is invalid.
pub fn cdylib_source(xml: &str, source_name: &str) -> Result<String> {
    let document = Document::parse_named(xml, source_name)?;
    let bytes = encode(&document);
    let mut out = String::with_capacity(bytes.len() * 5 + 512);
    out.push_str("// @generated by better-rsui dynamic page compiler\n");
    out.push_str("#![allow(clippy::all)]\n");
    out.push_str("static DATA: &[u8] = &[");
    for (index, byte) in bytes.iter().enumerate() {
        if index % 24 == 0 {
            out.push_str("\n    ");
        }
        let _ = write!(out, "{byte},");
    }
    out.push_str("\n];\n\n");
    out.push_str(
        "/// Returns a pointer to the snapshot; `len` receives its byte length.\n\
         /// # Safety\n\
         /// `len` must be a valid, writable pointer.\n\
         #[unsafe(no_mangle)]\n\
         pub unsafe extern \"C\" fn better_rsui_page(len: *mut usize) -> *const u8 {\n\
         \x20   unsafe { *len = DATA.len(); }\n\
         \x20   DATA.as_ptr()\n\
         }\n",
    );
    Ok(out)
}

/// Compiles the XML into a shared library in `out_dir` and returns its path.
///
/// # Errors
/// Returns validation errors for bad markup or I/O errors from `rustc`.
pub fn compile_to_library(xml: &str, source_name: &str, out_dir: &Path, tag: &str) -> Result<PathBuf> {
    std::fs::create_dir_all(out_dir).map_err(|source| Error::Io {
        path: out_dir.to_path_buf(),
        source,
    })?;
    let source_path = out_dir.join(format!("{tag}.rs"));
    std::fs::write(&source_path, cdylib_source(xml, source_name)?).map_err(|source| Error::Io {
        path: source_path.clone(),
        source,
    })?;
    let library_name = format!("{tag}{}", std::env::consts::DLL_SUFFIX);
    let library_path = out_dir.join(&library_name);
    let rustc = std::env::var_os("RUSTC")
        .map_or_else(|| PathBuf::from("rustc"), PathBuf::from);
    let output = std::process::Command::new(&rustc)
        .arg("--edition=2024")
        .arg("--crate-type=cdylib")
        .arg("-C")
        .arg("opt-level=s")
        .arg("-o")
        .arg(&library_path)
        .arg(&source_path)
        .output()
        .map_err(|source| Error::Io {
            path: rustc.clone(),
            source,
        })?;
    if !output.status.success() {
        return Err(Error::Validation {
            source_name: source_name.to_owned(),
            line: 0,
            message: format!(
                "page compiler failed: {}",
                String::from_utf8_lossy(&output.stderr)
            ),
        });
    }
    Ok(library_path)
}

/// Loads a page snapshot from a compiled shared library.
///
/// The snapshot bytes are copied out of the library and the module is
/// unloaded again before this function returns, so repeated hot reloads do
/// not pin every historical compile generation in the process.
///
/// # Safety
/// The library must have been produced by [`compile_to_library`] (or
/// [`cdylib_source`]) and must not be unloaded by anyone else while the call
/// runs.
///
/// # Errors
/// Returns a validation error when the library cannot be loaded or decoded.
#[allow(unsafe_code)]
pub unsafe fn load_library(path: &Path) -> Result<Document> {
    let bytes = unsafe { snapshot_bytes(path)? };
    decode(&bytes)
}

/// Copies the exported snapshot into owned memory and unloads the module.
#[cfg(windows)]
#[allow(unsafe_code)]
unsafe fn snapshot_bytes(path: &Path) -> Result<Vec<u8>> {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryW(name: *const u16) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const u8) -> *const c_void;
        fn FreeLibrary(module: *mut c_void) -> i32;
    }
    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: `wide` is a NUL-terminated UTF-16 string that outlives the call.
    let module = unsafe { LoadLibraryW(wide.as_ptr()) };
    if module.is_null() {
        return Err(Error::Validation {
            source_name: path.display().to_string(),
            line: 0,
            message: "page library failed to load".into(),
        });
    }
    // SAFETY: the symbol name is NUL-terminated.
    let symbol = unsafe { GetProcAddress(module, c"better_rsui_page".as_ptr().cast()) };
    if symbol.is_null() {
        // SAFETY: `module` was loaded by us above.
        unsafe { FreeLibrary(module) };
        return Err(Error::Validation {
            source_name: path.display().to_string(),
            line: 0,
            message: "page library does not export better_rsui_page".into(),
        });
    }
    // SAFETY: the exported function has this exact signature.
    let entry: unsafe extern "C" fn(*mut usize) -> *const u8 = unsafe { std::mem::transmute(symbol) };
    let mut length = 0usize;
    // SAFETY: `length` is a valid writable pointer for the duration of the call.
    let pointer = unsafe { entry(&mut length) };
    if pointer.is_null() || length == 0 {
        // SAFETY: `module` was loaded by us above.
        unsafe { FreeLibrary(module) };
        return Err(Error::Validation {
            source_name: path.display().to_string(),
            line: 0,
            message: "page library returned a null snapshot".into(),
        });
    }
    // SAFETY: the library owns the static data; it is still loaded here.
    let owned = unsafe { std::slice::from_raw_parts(pointer, length) }.to_vec();
    // SAFETY: last use of the module; owned bytes no longer reference it.
    unsafe { FreeLibrary(module) };
    Ok(owned)
}

/// Copies the exported snapshot into owned memory and unloads the module.
#[cfg(all(unix, not(target_os = "macos")))]
#[allow(unsafe_code)]
unsafe fn snapshot_bytes(path: &Path) -> Result<Vec<u8>> {
    use std::ffi::c_void;
    use std::os::unix::ffi::OsStrExt;
    #[cfg(target_os = "linux")]
    #[link(name = "dl")]
    unsafe extern "C" {
        fn dlopen(file: *const c_char, mode: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
        fn dlclose(handle: *mut c_void) -> c_int;
    }
    #[cfg(all(unix, not(target_os = "linux"), not(target_os = "macos")))]
    unsafe extern "C" {
        fn dlopen(file: *const c_char, mode: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
        fn dlclose(handle: *mut c_void) -> c_int;
    }
    use std::os::raw::{c_char, c_int};
    const RTLD_NOW: c_int = 2;
    const RTLD_LOCAL: c_int = 0;
    let file = std::ffi::CString::new(path.as_os_str().as_bytes()).map_err(|_| Error::Validation {
        source_name: path.display().to_string(),
        line: 0,
        message: "page library path contains a NUL byte".into(),
    })?;
    // SAFETY: `file` is NUL-terminated.
    let handle = unsafe { dlopen(file.as_ptr(), RTLD_NOW | RTLD_LOCAL) };
    if handle.is_null() {
        return Err(Error::Validation {
            source_name: path.display().to_string(),
            line: 0,
            message: "page library failed to load".into(),
        });
    }
    // SAFETY: the symbol name is NUL-terminated.
    let symbol = unsafe { dlsym(handle, c"better_rsui_page".as_ptr()) };
    if symbol.is_null() {
        // SAFETY: `handle` was opened by us above.
        unsafe { dlclose(handle) };
        return Err(Error::Validation {
            source_name: path.display().to_string(),
            line: 0,
            message: "page library does not export better_rsui_page".into(),
        });
    }
    // SAFETY: the exported function has this exact signature.
    let entry: unsafe extern "C" fn(*mut usize) -> *const u8 = unsafe { std::mem::transmute(symbol) };
    let mut length = 0usize;
    // SAFETY: `length` is a valid writable pointer for the duration of the call.
    let pointer = unsafe { entry(&mut length) };
    if pointer.is_null() || length == 0 {
        // SAFETY: `handle` was opened by us above.
        unsafe { dlclose(handle) };
        return Err(Error::Validation {
            source_name: path.display().to_string(),
            line: 0,
            message: "page library returned a null snapshot".into(),
        });
    }
    // SAFETY: the library owns the static data; it is still loaded here.
    let owned = unsafe { std::slice::from_raw_parts(pointer, length) }.to_vec();
    // SAFETY: last use of the module; owned bytes no longer reference it.
    unsafe { dlclose(handle) };
    Ok(owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = r#"<Ui title="Dynamic" size="480x320">
  <Styles><Style selector="Text.muted" color="muted" /></Styles>
  <Column>
    <Text class="muted">Loaded from a compiled library</Text>
    <Button id="ok" on_click="increment:clicks">Clicks: {{clicks}}</Button>
  </Column>
</Ui>"#;

    #[test]
    fn snapshot_roundtrip_is_lossless() {
        let document = Document::parse_named(PAGE, "page.xml").unwrap();
        let bytes = encode(&document);
        assert_eq!(&bytes[..4], MAGIC);
        let decoded = decode(&bytes).unwrap();
        assert_eq!(document, decoded);
        assert!(decode(&bytes[..20]).is_err());
        assert!(decode(b"nope").is_err());
    }

    #[cfg(windows)]
    #[test]
    #[allow(unsafe_code)]
    fn xml_compiles_to_cdylib_and_loads_back() {
        let directory = std::env::temp_dir().join(format!("brs_dyn_{}", std::process::id()));
        let library = compile_to_library(PAGE, "page.xml", &directory, "page").unwrap();
        assert!(library.exists());
        // SAFETY: the library was just produced by our own compiler.
        let compiled = unsafe { load_library(&library) }.unwrap();
        let interpreted = Document::parse_named(PAGE, "page.xml").unwrap();
        assert_eq!(compiled, interpreted);
        let _ = std::fs::remove_dir_all(&directory);
    }
}