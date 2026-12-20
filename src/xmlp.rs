//! `better-rsui`'s own XML parser — zero dependencies, single pass, no DTD,
//! no external entities.
//!
//! The public surface is intentionally close to what the rest of the crate
//! needs (a tiny read-only DOM: elements, attributes, text and byte ranges).
//! Performance comes from the storage layout: the whole document lives in two
//! flat arrays (nodes and attributes) and children are linked by index, so
//! parsing a page allocates a handful of times total instead of once per
//! element.
//!
//! Parsing rules (strict subset of XML 1.0 + Namespaces, the part UI markup
//! uses):
//! * `<?...?>` processing instructions are skipped;
//! * `<!-- ... -->` comments are skipped;
//! * `<![CDATA[ ... ]]>` yields raw text;
//! * `<!DOCTYPE` / `<!ENTITY` are rejected;
//! * the five predefined entities and `&#...;` / `&#x...;` are decoded in
//!   attribute values and text; unknown entities are a parse error;
//! * `xmlns` / `xmlns:prefix` bindings are tracked while scanning, so
//!   `tag_name().namespace()` / `attribute.namespace()` behave like a real
//!   namespace-aware parser while `name()` returns the local name;
//! * whitespace-only text between elements is dropped, so element children
//!   cost nothing extra.

use std::borrow::Cow;
use std::fmt;
use std::ops::Range;

const XMLNS_NS: &str = "http://www.w3.org/2000/xmlns/";
const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";
const NONE: u32 = u32::MAX;

/// A 1-based line/column pair.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Position {
    /// 1-based line number.
    pub row: u32,
    /// 1-based column number (counted in characters).
    pub col: u32,
}

/// A parse error with its position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pos: Position,
    message: String,
}

impl ParseError {
    /// Position of the error in the source.
    #[must_use]
    pub fn pos(&self) -> Position {
        self.pos
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for ParseError {}

/// Computes a 1-based row and character column for a byte offset.
fn position_of(source: &str, offset: usize) -> Position {
    let mut row = 1u32;
    let mut col = 1u32;
    for (index, character) in source.char_indices() {
        if index >= offset {
            break;
        }
        if character == '\n' {
            row += 1;
            col = 1;
        } else {
            col += 1;
        }
    }
    Position { row, col }
}

#[derive(Debug)]
struct AttributeData<'a> {
    name: &'a str,
    namespace: Option<u32>,
    value: Cow<'a, str>,
}

#[derive(Debug)]
enum NodeData<'a> {
    Element {
        name: &'a str,
        namespace: Option<u32>,
        attr_start: u32,
        attr_len: u32,
    },
    Text(Cow<'a, str>),
}

#[derive(Debug)]
struct RawNode<'a> {
    start: u32,
    end: u32,
    first_child: u32,
    last_child: u32,
    next_sibling: u32,
    /// 1-based line, filled in one linear pass after parsing.
    line: u32,
    data: NodeData<'a>,
}

/// A parsed XML document borrowing from the source string.
#[derive(Debug)]
pub struct Document<'a> {
    source: &'a str,
    nodes: Vec<RawNode<'a>>,
    attributes: Vec<AttributeData<'a>>,
    namespaces: Vec<Cow<'a, str>>,
    /// Byte offset of the start of every line (empty for single-line sources).
    line_starts: Vec<u32>,
    root: u32,
}

/// The element name view (local name + resolved namespace).
#[derive(Clone, Copy, Debug)]
pub struct Name<'d> {
    name: &'d str,
    namespace: Option<&'d str>,
}

impl<'d> Name<'d> {
    /// Local name, i.e. without the namespace prefix.
    #[must_use]
    pub fn name(&self) -> &'d str {
        self.name
    }

    /// Resolved namespace URI, if any.
    #[must_use]
    pub fn namespace(&self) -> Option<&'d str> {
        self.namespace
    }
}

/// An attribute name/value pair.
#[derive(Clone, Copy, Debug)]
pub struct Attribute<'d> {
    name: &'d str,
    namespace: Option<&'d str>,
    value: &'d str,
}

impl<'d> Attribute<'d> {
    /// Attribute local name, verbatim from the source.
    #[must_use]
    pub fn name(&self) -> &'d str {
        self.name
    }

    /// Resolved namespace URI for prefixed attributes (`xmlns:*`, `xml:*`).
    #[must_use]
    pub fn namespace(&self) -> Option<&'d str> {
        self.namespace
    }

    /// Attribute value with entities decoded.
    #[must_use]
    pub fn value(&self) -> &'d str {
        self.value
    }
}

/// A read-only node handle (copyable, tied to its document).
#[derive(Clone, Copy)]
pub struct Node<'a, 'd> {
    document: &'d Document<'a>,
    id: u32,
}

impl<'a, 'd> Node<'a, 'd> {
    #[inline]
    fn raw(&self) -> &'d RawNode<'a> {
        &self.document.nodes[self.id as usize]
    }

    #[inline]
    fn attribute_range(&self) -> Range<usize> {
        match &self.raw().data {
            NodeData::Element {
                attr_start, attr_len, ..
            } => *attr_start as usize..(*attr_start + *attr_len) as usize,
            NodeData::Text(_) => 0..0,
        }
    }

    /// True for element nodes.
    #[must_use]
    pub fn is_element(&self) -> bool {
        matches!(self.raw().data, NodeData::Element { .. })
    }

    /// True for text nodes.
    #[must_use]
    pub fn is_text(&self) -> bool {
        matches!(self.raw().data, NodeData::Text(_))
    }

    /// Element tag name; empty for text nodes.
    #[must_use]
    pub fn tag_name(&self) -> Name<'d> {
        match &self.raw().data {
            NodeData::Element {
                name, namespace, ..
            } => Name {
                name,
                namespace: namespace.map(|index| self.document.namespaces[index as usize].as_ref()),
            },
            NodeData::Text(_) => Name {
                name: "",
                namespace: None,
            },
        }
    }

    /// Iterator over the attributes (empty for text nodes).
    pub fn attributes(&self) -> Attributes<'a, 'd> {
        let document = self.document;
        let range = self.attribute_range();
        Attributes {
            document,
            next: range.start,
            end: range.end,
        }
    }

    /// Most attributes are unprefixed, so a linear scan is the fastest option.
    #[must_use]
    pub fn attribute(&self, name: &str) -> Option<&'d str> {
        let range = self.attribute_range();
        self.document.attributes[range]
            .iter()
            .find(|attribute| attribute.namespace.is_none() && attribute.name == name)
            .map(|attribute| attribute.value.as_ref())
    }

    /// Child nodes (elements and non-blank text) in document order.
    pub fn children(&self) -> Children<'a, 'd> {
        Children {
            document: self.document,
            next: self.raw().first_child,
        }
    }

    /// Text content for text nodes.
    #[must_use]
    pub fn text(&self) -> Option<&'d str> {
        match &self.raw().data {
            NodeData::Text(text) => Some(text.as_ref()),
            NodeData::Element { .. } => None,
        }
    }

    /// Source byte range of this node (`<` of an element to just past its `>`).
    #[must_use]
    pub fn range(&self) -> Range<usize> {
        self.raw().start as usize..self.raw().end as usize
    }

    /// 1-based line number of the node's start, O(1).
    #[must_use]
    pub fn line(&self) -> usize {
        self.raw().line as usize
    }
}

/// Iterator over a node's attributes.
pub struct Attributes<'a, 'd> {
    document: &'d Document<'a>,
    next: usize,
    end: usize,
}

impl<'a, 'd> Iterator for Attributes<'a, 'd> {
    type Item = Attribute<'d>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.next >= self.end {
            return None;
        }
        let attribute = &self.document.attributes[self.next];
        self.next += 1;
        Some(Attribute {
            name: attribute.name,
            namespace: attribute
                .namespace
                .map(|index| self.document.namespaces[index as usize].as_ref()),
            value: attribute.value.as_ref(),
        })
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let remaining = self.end.saturating_sub(self.next);
        (remaining, Some(remaining))
    }
}

/// Iterator over a node's children.
pub struct Children<'a, 'd> {
    document: &'d Document<'a>,
    next: u32,
}

impl<'a, 'd> Iterator for Children<'a, 'd> {
    type Item = Node<'a, 'd>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.next == NONE {
            return None;
        }
        let id = self.next;
        self.next = self.document.nodes[id as usize].next_sibling;
        Some(Node {
            document: self.document,
            id,
        })
    }
}

struct OpenElement<'a> {
    id: u32,
    raw_name: &'a str,
    binding_mark: usize,
}

struct Parser<'a> {
    source: &'a str,
    bytes: &'a [u8],
    pos: usize,
    nodes: Vec<RawNode<'a>>,
    attributes: Vec<AttributeData<'a>>,
    namespaces: Vec<Cow<'a, str>>,
    scratch_attributes: Vec<(&'a str, Cow<'a, str>, usize)>,
    stack: Vec<OpenElement<'a>>,
    bindings: Vec<(&'a str, u32)>,
    root: Option<u32>,
}

#[inline]
fn is_whitespace(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\r' | b'\n')
}

#[inline]
fn is_name_boundary(byte: u8) -> bool {
    matches!(
        byte,
        b' ' | b'\t' | b'\r' | b'\n' | b'>' | b'/' | b'=' | b'<' | b'"' | b'\''
    )
}

fn is_whitespace_char(character: char) -> bool {
    matches!(character, ' ' | '\t' | '\r' | '\n')
}

/// Decodes the five predefined entities plus numeric character references.
fn decode_entities<'a>(raw: &'a str, base: usize, source: &str) -> Result<Cow<'a, str>, ParseError> {
    if !raw.as_bytes().contains(&b'&') {
        return Ok(Cow::Borrowed(raw));
    }
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(raw.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'&' {
            let start = i;
            while i < bytes.len() && bytes[i] != b'&' {
                i += 1;
            }
            out.push_str(&raw[start..i]);
            continue;
        }
        let Some(semi) = raw[i..].find(';') else {
            return Err(ParseError {
                pos: position_of(source, base + i),
                message: "unterminated entity reference".into(),
            });
        };
        let entity = &raw[i + 1..i + semi];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            numeric if numeric.starts_with("#x") || numeric.starts_with("#X") => {
                u32::from_str_radix(&numeric[2..], 16).ok().and_then(char::from_u32)
            }
            numeric if numeric.starts_with('#') => {
                numeric[1..].parse::<u32>().ok().and_then(char::from_u32)
            }
            _ => None,
        };
        match decoded {
            Some(character) => out.push(character),
            None => {
                return Err(ParseError {
                    pos: position_of(source, base + i),
                    message: format!(
                        "unknown entity `&{entity};` (only the five predefined and numeric references are supported)"
                    ),
                });
            }
        }
        i += semi + 1;
    }
    Ok(Cow::Owned(out))
}

impl<'a> Parser<'a> {
    fn error(&self, at: usize, message: impl Into<String>) -> ParseError {
        ParseError {
            pos: position_of(self.source, at),
            message: message.into(),
        }
    }

    #[inline]
    fn skip_whitespace(&mut self) {
        let bytes = self.bytes;
        let mut pos = self.pos;
        while pos < bytes.len() && is_whitespace(bytes[pos]) {
            pos += 1;
        }
        self.pos = pos;
    }

    #[inline]
    fn starts_with(&self, prefix: &[u8]) -> bool {
        self.bytes[self.pos..].starts_with(prefix)
    }

    /// Skips `<?...?>` and `<!--...-->`; rejects `<!DOCTYPE` / `<!ENTITY`.
    fn skip_misc(&mut self) -> Result<bool, ParseError> {
        if self.starts_with(b"<!--") {
            let start = self.pos;
            match self.source[self.pos + 4..].find("-->") {
                Some(offset) => {
                    self.pos += 4 + offset + 3;
                    Ok(true)
                }
                None => Err(self.error(start, "unterminated comment")),
            }
        } else if self.starts_with(b"<?") {
            let start = self.pos;
            match self.source[self.pos + 2..].find("?>") {
                Some(offset) => {
                    self.pos += 2 + offset + 2;
                    Ok(true)
                }
                None => Err(self.error(start, "unterminated processing instruction")),
            }
        } else if self.starts_with(b"<!DOCTYPE") || self.starts_with(b"<!ENTITY") {
            Err(self.error(self.pos, "DOCTYPE and ENTITY declarations are disabled"))
        } else {
            Ok(false)
        }
    }

    #[inline]
    fn parse_name(&mut self) -> &'a str {
        let start = self.pos;
        let bytes = self.bytes;
        let mut pos = start;
        while pos < bytes.len() && !is_name_boundary(bytes[pos]) {
            pos += 1;
        }
        self.pos = pos;
        &self.source[start..pos]
    }

    fn intern(&mut self, uri: Cow<'a, str>) -> u32 {
        if let Some(index) = self.namespaces.iter().position(|existing| *existing == uri) {
            return index as u32;
        }
        self.namespaces.push(uri);
        (self.namespaces.len() - 1) as u32
    }

    fn lookup_binding(&self, prefix: &str) -> Option<u32> {
        self.bindings
            .iter()
            .rev()
            .find(|(name, _)| *name == prefix)
            .map(|(_, index)| *index)
    }

    fn resolve_prefix(&mut self, prefix: &str, at: usize) -> Result<Option<u32>, ParseError> {
        if prefix == "xml" {
            return Ok(Some(self.intern(Cow::Borrowed(XML_NS))));
        }
        match self.lookup_binding(prefix) {
            Some(index) => Ok(Some(index)),
            None => Err(self.error(at, format!("unknown namespace prefix `{prefix}`"))),
        }
    }

    fn attach(&mut self, id: u32) -> Result<(), ParseError> {
        if self.stack.is_empty() {
            if self.root.is_some() {
                return Err(self.error(
                    self.nodes[id as usize].start as usize,
                    "multiple root elements",
                ));
            }
            self.root = Some(id);
            return Ok(());
        }
        let parent = self.stack.last().map_or(0, |open| open.id as usize);
        let last = self.nodes[parent].last_child;
        if last == NONE {
            self.nodes[parent].first_child = id;
        } else {
            self.nodes[last as usize].next_sibling = id;
        }
        self.nodes[parent].last_child = id;
        Ok(())
    }

    /// Parses an opening tag starting at `<`. Consumes a self-closing tag
    /// completely; for `<name ...>` the element stays on the open stack.
    fn parse_open_tag(&mut self) -> Result<(), ParseError> {
        let start = self.pos;
        self.pos += 1; // '<'
        let raw_name = self.parse_name();
        if raw_name.is_empty() {
            return Err(self.error(start, "expected an element name after `<`"));
        }
        let mut scratch = std::mem::take(&mut self.scratch_attributes);
        scratch.clear();
        let self_closing;
        loop {
            self.skip_whitespace();
            let Some(&byte) = self.bytes.get(self.pos) else {
                self.scratch_attributes = scratch;
                return Err(self.error(start, format!("unterminated tag `<{raw_name}`")));
            };
            match byte {
                b'>' => {
                    self.pos += 1;
                    self_closing = false;
                    break;
                }
                b'/' => {
                    self.pos += 1;
                    if self.bytes.get(self.pos) != Some(&b'>') {
                        self.scratch_attributes = scratch;
                        return Err(self.error(self.pos, "expected `>` after `/`"));
                    }
                    self.pos += 1;
                    self_closing = true;
                    break;
                }
                _ => {
                    let attribute_start = self.pos;
                    let attribute_name = self.parse_name();
                    if attribute_name.is_empty() {
                        self.scratch_attributes = scratch;
                        return Err(self.error(
                            attribute_start,
                            format!("unexpected character in tag `<{raw_name}`"),
                        ));
                    }
                    self.skip_whitespace();
                    if self.bytes.get(self.pos) != Some(&b'=') {
                        self.scratch_attributes = scratch;
                        return Err(self.error(
                            self.pos,
                            format!("expected `=` after attribute `{attribute_name}`"),
                        ));
                    }
                    self.pos += 1;
                    self.skip_whitespace();
                    let Some(&quote) = self.bytes.get(self.pos) else {
                        self.scratch_attributes = scratch;
                        return Err(self.error(self.pos, "unterminated attribute value"));
                    };
                    if quote != b'"' && quote != b'\'' {
                        self.scratch_attributes = scratch;
                        return Err(self.error(self.pos, "attribute values must be quoted"));
                    }
                    self.pos += 1;
                    let value_start = self.pos;
                    while self.pos < self.bytes.len() && self.bytes[self.pos] != quote {
                        if self.bytes[self.pos] == b'<' {
                            let at = self.pos;
                            self.scratch_attributes = scratch;
                            return Err(
                                self.error(at, "`<` is not allowed in attribute values")
                            );
                        }
                        self.pos += 1;
                    }
                    if self.pos >= self.bytes.len() {
                        self.scratch_attributes = scratch;
                        return Err(self.error(value_start, "unterminated attribute value"));
                    }
                    let raw_value = &self.source[value_start..self.pos];
                    let value = match decode_entities(raw_value, value_start, self.source) {
                        Ok(value) => value,
                        Err(error) => {
                            self.scratch_attributes = scratch;
                            return Err(error);
                        }
                    };
                    self.pos += 1; // closing quote
                    scratch.push((attribute_name, value, attribute_start));
                }
            }
        }
        let binding_mark = self.bindings.len();
        // Namespace declarations first, so the element itself and its other
        // attributes see them.
        for (name, value, _) in &scratch {
            if *name == "xmlns" {
                let index = self.intern(value.clone());
                self.bindings.push(("", index));
            } else if let Some(prefix) = name.strip_prefix("xmlns:") {
                let index = self.intern(value.clone());
                self.bindings.push((prefix, index));
            }
        }
        let attr_start = self.attributes.len() as u32;
        let mut index = 0;
        while index < scratch.len() {
            let (raw_attribute_name, value, at) = (
                scratch[index].0,
                scratch[index].1.clone(),
                scratch[index].2,
            );
            index += 1;
            let (name, namespace) = if raw_attribute_name == "xmlns" {
                ("xmlns", None)
            } else if let Some(prefix) = raw_attribute_name.strip_prefix("xmlns:") {
                (prefix, Some(self.intern(Cow::Borrowed(XMLNS_NS))))
            } else if let Some((prefix, local)) = raw_attribute_name.split_once(':') {
                let resolved = match self.resolve_prefix(prefix, at) {
                    Ok(resolved) => resolved,
                    Err(error) => {
                        scratch.clear();
                        self.scratch_attributes = scratch;
                        return Err(error);
                    }
                };
                (local, resolved)
            } else {
                (raw_attribute_name, None)
            };
            self.attributes.push(AttributeData {
                name,
                namespace,
                value,
            });
        }
        scratch.clear();
        self.scratch_attributes = scratch;
        let attr_len = (self.attributes.len() as u32) - attr_start;
        let (name, namespace) = match raw_name.split_once(':') {
            Some((prefix, local)) => {
                let resolved = match self.resolve_prefix(prefix, start) {
                    Ok(resolved) => resolved,
                    Err(error) => return Err(error),
                };
                (local, resolved)
            }
            None => {
                let default_ns = self
                    .lookup_binding("")
                    .filter(|index| !self.namespaces[*index as usize].is_empty());
                (raw_name, default_ns)
            }
        };
        let id = self.nodes.len() as u32;
        self.nodes.push(RawNode {
            start: start as u32,
            end: self.pos as u32,
            first_child: NONE,
            last_child: NONE,
            next_sibling: NONE,
            line: 0,
            data: NodeData::Element {
                name,
                namespace,
                attr_start,
                attr_len,
            },
        });
        self.attach(id)?;
        if self_closing {
            self.bindings.truncate(binding_mark);
        } else {
            self.stack.push(OpenElement {
                id,
                raw_name,
                binding_mark,
            });
        }
        Ok(())
    }

    /// Parses `</name>` and closes the innermost open element.
    fn parse_close_tag(&mut self) -> Result<(), ParseError> {
        let start = self.pos;
        self.pos += 2;
        self.skip_whitespace();
        let name = self.parse_name();
        self.skip_whitespace();
        if self.bytes.get(self.pos) != Some(&b'>') {
            return Err(self.error(start, "expected `>` in closing tag"));
        }
        self.pos += 1;
        let Some(open) = self.stack.pop() else {
            return Err(self.error(start, format!("unexpected closing tag `</{name}>`")));
        };
        if open.raw_name != name {
            return Err(self.error(
                start,
                format!(
                    "mismatched closing tag: expected `</{}>`, found `</{name}>`",
                    open.raw_name
                ),
            ));
        }
        self.nodes[open.id as usize].end = self.pos as u32;
        self.bindings.truncate(open.binding_mark);
        Ok(())
    }

    fn push_text(&mut self, text: Cow<'a, str>, start: usize, end: usize) -> Result<(), ParseError> {
        if self.stack.is_empty() {
            if text.chars().all(is_whitespace_char) {
                return Ok(());
            }
            return Err(self.error(start, "text is not allowed outside the root element"));
        }
        let id = self.nodes.len() as u32;
        self.nodes.push(RawNode {
            start: start as u32,
            end: end as u32,
            first_child: NONE,
            last_child: NONE,
            next_sibling: NONE,
            line: 0,
            data: NodeData::Text(text),
        });
        self.attach(id)
    }
}

impl<'a> Document<'a> {
    /// Parses a complete document. Comments and processing instructions around
    /// and inside the root element are skipped.
    ///
    /// # Errors
    /// Returns the first syntax error with its line/column.
    pub fn parse(source: &'a str) -> Result<Self, ParseError> {
        let source = source.strip_prefix('\u{feff}').unwrap_or(source);
        let mut parser = Parser {
            source,
            bytes: source.as_bytes(),
            pos: 0,
            nodes: Vec::with_capacity(64),
            attributes: Vec::with_capacity(64),
            namespaces: Vec::new(),
            scratch_attributes: Vec::with_capacity(8),
            stack: Vec::with_capacity(16),
            bindings: Vec::new(),
            root: None,
        };
        while parser.skip_misc()? {}
        while parser.pos < parser.bytes.len() {
            if parser.bytes[parser.pos] == b'<' {
                let start = parser.pos;
                let next = parser.bytes.get(parser.pos + 1).copied();
                if next == Some(b'/') {
                    parser.parse_close_tag()?;
                } else if next == Some(b'!') && parser.starts_with(b"<!--") {
                    parser.skip_misc()?;
                } else if next == Some(b'?') {
                    parser.skip_misc()?;
                } else if parser.starts_with(b"<![CDATA[") {
                    let content_start = parser.pos + 9;
                    match source[content_start..].find("]]>") {
                        Some(offset) => {
                            let content = &source[content_start..content_start + offset];
                            parser.pos = content_start + offset + 3;
                            let end = parser.pos;
                            parser.push_text(Cow::Borrowed(content), start, end)?;
                        }
                        None => return Err(parser.error(start, "unterminated CDATA section")),
                    }
                } else if next == Some(b'!') {
                    return Err(parser.error(start, "unsupported declaration"));
                } else {
                    parser.parse_open_tag()?;
                }
            } else {
                let start = parser.pos;
                let bytes = parser.bytes;
                let mut pos = start;
                while pos < bytes.len() && bytes[pos] != b'<' {
                    pos += 1;
                }
                parser.pos = pos;
                let raw = &source[start..pos];
                if raw.chars().all(is_whitespace_char) {
                    // Whitespace between elements carries no meaning for UI markup.
                    continue;
                }
                let decoded = decode_entities(raw, start, source)?;
                parser.push_text(decoded, start, pos)?;
            }
        }
        if let Some(open) = parser.stack.last() {
            return Err(parser.error(
                parser.nodes[open.id as usize].start as usize,
                format!("unclosed element `<{}>`", open.raw_name),
            ));
        }
        let Some(root) = parser.root else {
            return Err(parser.error(source.len(), "document has no root element"));
        };
        // One O(n) pass builds the line index; node starts are strictly
        // increasing in push order, so assigning lines is a single merge.
        let mut line_starts = Vec::new();
        if source.as_bytes().contains(&b'\n') {
            line_starts.push(0u32);
            for (index, byte) in source.bytes().enumerate() {
                if byte == b'\n' {
                    line_starts.push((index + 1) as u32);
                }
            }
            let mut line_index = 0usize;
            for raw in &mut parser.nodes {
                let start = raw.start as usize;
                while line_index + 1 < line_starts.len()
                    && line_starts[line_index + 1] as usize <= start
                {
                    line_index += 1;
                }
                raw.line = line_index as u32 + 1;
            }
        } else {
            for raw in &mut parser.nodes {
                raw.line = 1;
            }
        }
        Ok(Self {
            source,
            nodes: parser.nodes,
            attributes: parser.attributes,
            namespaces: parser.namespaces,
            line_starts,
            root,
        })
    }

    /// The document's root element.
    #[must_use]
    pub fn root_element(&self) -> Node<'a, '_> {
        Node {
            document: self,
            id: self.root,
        }
    }

    /// Number of stored nodes (elements + non-blank text).
    #[must_use]
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// Computes the 1-based line/column of a byte offset in O(log lines + line width).
    #[must_use]
    pub fn text_pos_at(&self, offset: usize) -> Position {
        let mut offset = offset.min(self.source.len());
        while offset > 0 && !self.source.is_char_boundary(offset) {
            offset -= 1;
        }
        if self.line_starts.is_empty() {
            let col = self.source[..offset].chars().count() as u32 + 1;
            return Position { row: 1, col };
        }
        // The first line starts at 0, so `partition_point >= 1` always holds.
        let line_index = self
            .line_starts
            .partition_point(|&start| start as usize <= offset)
            - 1;
        let line_start = self.line_starts[line_index] as usize;
        let col = self.source[line_start..offset].chars().count() as u32 + 1;
        Position {
            row: line_index as u32 + 1,
            col,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_elements_attributes_and_text() {
        let document = Document::parse(
            r#"<?xml version="1.0"?>
            <Ui title="Demo" theme='dark'>
                <!-- comment -->
                <Row><Button on_click="increment:clicks">Count: {{clicks}}</Button></Row>
                <Progress value="40" />
            </Ui>"#,
        )
        .unwrap();
        let root = document.root_element();
        assert_eq!(root.tag_name().name(), "Ui");
        let attributes: Vec<(String, String)> = root
            .attributes()
            .map(|a| (a.name().to_owned(), a.value().to_owned()))
            .collect();
        assert_eq!(
            attributes,
            vec![
                ("title".to_owned(), "Demo".to_owned()),
                ("theme".to_owned(), "dark".to_owned()),
            ]
        );
        let elements: Vec<_> = root.children().filter(Node::is_element).collect();
        assert_eq!(elements.len(), 2);
        assert_eq!(elements[0].tag_name().name(), "Row");
        let button = elements[0].children().next().unwrap();
        let text: String = button
            .children()
            .filter(Node::is_text)
            .filter_map(|node| node.text())
            .collect();
        assert_eq!(text, "Count: {{clicks}}");
        assert_eq!(document.node_count(), 5); // Ui, Row, Button, text, Progress
    }

    #[test]
    fn decodes_entities_and_cdata() {
        let document = Document::parse(
            r#"<Ui label="a &amp; b &#65; &#x42;"><Text><![CDATA[<raw & stuff>]]></Text></Ui>"#,
        )
        .unwrap();
        let root = document.root_element();
        assert_eq!(root.attributes().next().unwrap().value(), "a & b A B");
        let text = root.children().next().unwrap().children().next().unwrap();
        assert_eq!(text.text(), Some("<raw & stuff>"));
    }

    #[test]
    fn resolves_namespaces() {
        let document = Document::parse(
            r#"<Window xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"
                       xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml"
                       xmlns:local="clr-namespace:My" x:Name="root">
                 <StackPanel local:Tag="a"><Grid.RowDefinitions /></StackPanel>
               </Window>"#,
        )
        .unwrap();
        let root = document.root_element();
        assert_eq!(
            root.tag_name().namespace(),
            Some("http://schemas.microsoft.com/winfx/2006/xaml/presentation")
        );
        let name_attr = root.attributes().find(|a| a.name() == "Name").unwrap();
        assert_eq!(
            name_attr.namespace(),
            Some("http://schemas.microsoft.com/winfx/2006/xaml")
        );
        assert_eq!(root.attribute("x:Name"), None);
        let panel = root.children().next().unwrap();
        assert_eq!(panel.tag_name().name(), "StackPanel");
        let tag_attr = panel.attributes().find(|a| a.name() == "Tag").unwrap();
        assert_eq!(tag_attr.namespace(), Some("clr-namespace:My"));
        let defs = panel.children().next().unwrap();
        assert_eq!(defs.tag_name().namespace(), root.tag_name().namespace());
        assert_eq!(defs.tag_name().name(), "Grid.RowDefinitions");
        assert!(Document::parse("<a:b/>").is_err());
    }

    #[test]
    fn reports_lines_and_columns() {
        let error = Document::parse("<Ui>\n  <Row>\n</Ui>").unwrap_err();
        assert_eq!(error.pos().row, 3);
        assert_eq!(error.pos().col, 1);
        assert!(error.to_string().contains("mismatched closing tag"));

        let error = Document::parse("<Ui>\n  <Row></Row>\n").unwrap_err();
        assert!(error.to_string().contains("unclosed element"));

        let error = Document::parse("<Ui label=\"a &nope; b\" />").unwrap_err();
        assert!(error.to_string().contains("&nope;"), "{error}");

        let error = Document::parse("<!DOCTYPE Ui []><Ui/>").unwrap_err();
        assert!(error.to_string().contains("DOCTYPE"));
    }

    #[test]
    fn rejects_trailing_garbage_and_multiple_roots() {
        assert!(Document::parse("<Ui/> junk").is_err());
        assert!(Document::parse("<Ui/><Other/>").is_err());
        assert!(Document::parse("<Ui/><Ui/>").is_err());
        assert!(Document::parse("<Ui a=b/>").is_err());
        assert!(Document::parse("<Ui a='1' a='2'></Ui>").is_ok());
    }

    #[test]
    fn ranges_point_at_the_source() {
        let source = "  \n<Ui>\n  <Row />\n</Ui>";
        let document = Document::parse(source).unwrap();
        let root = document.root_element();
        assert_eq!(&source[root.range()], "<Ui>\n  <Row />\n</Ui>");
        let row = root.children().next().unwrap();
        assert_eq!(&source[row.range()], "<Row />");
        assert_eq!(document.text_pos_at(root.range().start).row, 2);
    }

    /// Benchmark: our parser vs `roxmltree` on the real showcase markup.
    #[test]
    fn own_parser_is_fast() {
        let pages: Vec<&str> = vec![
            include_str!("../examples/showcase.xml"),
            include_str!("../examples/dashboard.xml"),
            include_str!("../examples/gallery.xml"),
            include_str!("../showcase/ui.xml"),
            include_str!("../showcase/pages/home.xml"),
            include_str!("../showcase/pages/theme.xml"),
            include_str!("../showcase/pages/motion.xml"),
            include_str!("../showcase/pages/heavy.xml"),
            include_str!("../showcase/pages/plugins.xml"),
        ];
        let iterations = 200u32;
        // warm-up + correctness cross-check
        for page in &pages {
            let ours = Document::parse(page).unwrap();
            let theirs = roxmltree::Document::parse(page).unwrap();
            assert_eq!(
                ours.root_element().tag_name().name(),
                theirs.root_element().tag_name().name()
            );
        }
        let count_nodes = |document: &Document<'_>| document.node_count();
        let start = std::time::Instant::now();
        let mut ours_total = 0usize;
        for _ in 0..iterations {
            for page in &pages {
                ours_total += count_nodes(&std::hint::black_box(Document::parse(page).unwrap()));
            }
        }
        let ours = start.elapsed();

        let start = std::time::Instant::now();
        let mut theirs_total = 0usize;
        for _ in 0..iterations {
            for page in &pages {
                let document = roxmltree::Document::parse(page).unwrap();
                theirs_total += document.descendants().count();
            }
        }
        let theirs = start.elapsed();
        std::hint::black_box((ours_total, theirs_total));
        let total = pages.len() as u32 * iterations;
        eprintln!(
            "[xml] ours: {:.2} us/page over {} parses, roxmltree: {:.2} us/page, speedup: {:.2}x",
            ours.as_secs_f64() * 1e6 / f64::from(total),
            total,
            theirs.as_secs_f64() * 1e6 / f64::from(total),
            theirs.as_secs_f64() / ours.as_secs_f64()
        );
        assert!(ours < theirs, "own parser must be faster than roxmltree");
    }

    /// Regression guard: parsing and per-node line lookup must scale ~linearly.
    /// (Before 0.2.0-nt: 500 rows = 40 ms, 8000 rows = 10.6 s -> 264x, pure O(n^2).)
    #[test]
    fn parse_scales_linearly() {
        fn build(rows: usize) -> String {
            let mut s = String::from("<Ui>\n");
            for i in 0..rows {
                s.push_str(&format!(
                    "  <Row id=\"r{i}\"><Text>row {i}</Text><Button class=\"ghost\">go</Button></Row>\n"
                ));
            }
            s.push_str("</Ui>\n");
            s
        }
        let measure = |rows: usize| -> std::time::Duration {
            let xml = build(rows);
            let mut best = std::time::Duration::MAX;
            for _ in 0..5 {
                let start = std::time::Instant::now();
                let doc = Document::parse(&xml).unwrap();
                let mut acc = doc.text_pos_at(xml.len()).row as usize;
                for node in &doc.nodes {
                    assert!(node.line >= 1);
                    acc += node.line as usize;
                }
                for probe in [0usize, xml.len() / 3, xml.len() / 2, xml.len() - 1] {
                    acc += doc.text_pos_at(probe).row as usize * 31 + doc.text_pos_at(probe).col as usize;
                }
                std::hint::black_box(acc);
                best = best.min(start.elapsed());
            }
            best
        };
        let small = measure(500);
        let large = measure(8000);
        let ratio = large.as_secs_f64() / small.as_secs_f64().max(1e-9);
        eprintln!(
            "[scale] rows=500 {:?}, rows=8000 {:?}, size 16x -> time {:.1}x (linear=16x, quadratic=256x)",
            small, large, ratio
        );
        assert!(
            ratio < 48.0,
            "scaling regressed: 16x input took {ratio:.1}x time (quadratic would be 256x)"
        );
    }
}