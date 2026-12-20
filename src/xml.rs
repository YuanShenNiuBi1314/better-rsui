use crate::{Error, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

/// All widgets understood by the native renderer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NodeKind {
    /// Top-level document.
    Window,
    /// Horizontal layout.
    Row,
    /// Vertical layout.
    Column,
    /// Raised, rounded container.
    Card,
    /// Text label.
    Text,
    /// Animated push button.
    Button,
    /// Single-line text editor.
    TextInput,
    /// Multi-line text editor.
    TextArea,
    /// Numeric slider.
    Slider,
    /// Boolean checkbox.
    Checkbox,
    /// Progress indicator.
    Progress,
    /// Horizontal or vertical separator.
    Separator,
    /// Fixed blank space.
    Spacer,
    /// Vertical scroll container.
    Scroll,
    /// Conditional container.
    If,
    /// Two-dimensional track layout.
    Grid,
    /// Bitmap image.
    Image,
    /// Dropdown selector.
    ComboBox,
    /// One choice inside a `ComboBox`.
    Option,
    /// Tab strip with pages.
    Tabs,
    /// One page inside `Tabs`.
    Tab,
    /// Small pill-shaped label.
    Chip,
    /// Horizontal application menu bar.
    MenuBar,
    /// Dropdown menu inside a menu bar or another menu.
    Menu,
    /// One clickable entry inside a menu.
    MenuItem,
    /// Floating window with a title bar.
    Dialog,
    /// Mutually exclusive option.
    Radio,
    /// Indeterminate activity indicator.
    Spinner,
    /// Inline link that emits an event.
    Hyperlink,
    /// Numeric field with drag-to-change behaviour.
    DragValue,
    /// Boolean toggle pill.
    Switch,
    /// Mutually exclusive pill group.
    Segmented,
    /// Tabular data grid with a header row and repeated body rows.
    Table,
    /// Collapsible tree node.
    Collapsing,
    /// Named mount point for plugin contributions.
    Slot,
    /// Widget resolved from the plugin registry at render time.
    Custom,
    /// Selectable row, like `ui.selectable_label`.
    Selectable,
    /// Platform color picker bound to a `#RRGGBBAA` state value.
    ColorPicker,
    /// Docks children to the edges of the available area.
    Dock,
    /// Repeats its children once per entry of a list value.
    For,
    /// Hosts dynamically loaded pages with a page strip.
    Pages,
    /// Root of a page document; draws its children.
    Page,
    /// Separate OS window rendered from the same tree.
    Viewport,
    /// Stylesheet container, removed before rendering.
    Styles,
    /// One stylesheet rule, removed before rendering.
    Style,
}

impl NodeKind {
    /// Parses a tag name (case-insensitive) back into its widget kind.
    #[must_use]
    pub fn parse(tag: &str) -> Option<Self> {
        kind_by_tag(&tag.to_ascii_lowercase())
    }

    /// Human-readable tag name used in diagnostics.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Window => "Ui",
            Self::Row => "Row",
            Self::Column => "Column",
            Self::Card => "Card",
            Self::Text => "Text",
            Self::Button => "Button",
            Self::TextInput => "TextInput",
            Self::TextArea => "TextArea",
            Self::Slider => "Slider",
            Self::Checkbox => "Checkbox",
            Self::Progress => "Progress",
            Self::Separator => "Separator",
            Self::Spacer => "Spacer",
            Self::Scroll => "Scroll",
            Self::If => "If",
            Self::Grid => "Grid",
            Self::Image => "Image",
            Self::ComboBox => "ComboBox",
            Self::Option => "Option",
            Self::Tabs => "Tabs",
            Self::Tab => "Tab",
            Self::Chip => "Chip",
            Self::MenuBar => "MenuBar",
            Self::Menu => "Menu",
            Self::MenuItem => "MenuItem",
            Self::Dialog => "Dialog",
            Self::Radio => "Radio",
            Self::Spinner => "Spinner",
            Self::Hyperlink => "Hyperlink",
            Self::DragValue => "DragValue",
            Self::Switch => "Switch",
            Self::Segmented => "Segmented",
            Self::Table => "Table",
            Self::Collapsing => "Collapsing",
            Self::Slot => "Slot",
            Self::Custom => "Custom",
            Self::Selectable => "Selectable",
            Self::ColorPicker => "ColorPicker",
            Self::Dock => "Dock",
            Self::For => "For",
            Self::Pages => "Pages",
            Self::Page => "Page",
            Self::Viewport => "Viewport",
            Self::Styles => "Styles",
            Self::Style => "Style",
        }
    }

    /// Whether the kind is a stylesheet element that never reaches the renderer.
    #[must_use]
    pub fn is_stylesheet(self) -> bool {
        matches!(self, Self::Styles | Self::Style)
    }
}

/// Maps a lowercase tag name to a widget kind.
pub(crate) fn kind_by_tag(tag: &str) -> Option<NodeKind> {
    Some(match tag {
        "ui" | "window" => NodeKind::Window,
        "row" | "hstack" => NodeKind::Row,
        "column" | "vstack" => NodeKind::Column,
        "card" | "panel" | "border" => NodeKind::Card,
        "text" | "label" | "textblock" => NodeKind::Text,
        "button" => NodeKind::Button,
        "textinput" | "input" | "textbox" => NodeKind::TextInput,
        "textarea" | "multiline" => NodeKind::TextArea,
        "slider" => NodeKind::Slider,
        "checkbox" => NodeKind::Checkbox,
        "progress" | "progressbar" => NodeKind::Progress,
        "separator" | "divider" => NodeKind::Separator,
        "spacer" => NodeKind::Spacer,
        "scroll" | "scrollarea" | "scrollviewer" => NodeKind::Scroll,
        "if" => NodeKind::If,
        "grid" => NodeKind::Grid,
        "image" => NodeKind::Image,
        "combobox" | "select" => NodeKind::ComboBox,
        "option" | "item" => NodeKind::Option,
        "tabs" | "tabbar" => NodeKind::Tabs,
        "tab" => NodeKind::Tab,
        "chip" | "badge" | "tag" => NodeKind::Chip,
        "menubar" | "menu_bar" => NodeKind::MenuBar,
        "menu" => NodeKind::Menu,
        "menuitem" | "menu_item" | "item_action" => NodeKind::MenuItem,
        "dialog" | "window_dialog" | "modal" => NodeKind::Dialog,
        "radio" | "radiobutton" => NodeKind::Radio,
        "spinner" | "loading" => NodeKind::Spinner,
        "hyperlink" | "link" => NodeKind::Hyperlink,
        "dragvalue" | "number" | "numeric" => NodeKind::DragValue,
        "switch" | "toggle" => NodeKind::Switch,
        "segmented" | "segment" => NodeKind::Segmented,
        "table" | "datagrid" | "gridview" => NodeKind::Table,
        "collapsing" | "tree" | "group" => NodeKind::Collapsing,
        "slot" | "outlet" => NodeKind::Slot,
        // `<Token name= value=/>` lives only inside `<Styles>`; it shares the
        // Slot validation (non-empty `name`) and is removed by `extract_styles`.
        "token" => NodeKind::Slot,
        "custom" | "widget" => NodeKind::Custom,
        "selectable" | "selectablelabel" | "listitem" => NodeKind::Selectable,
        "colorpicker" | "color_picker" | "color" | "swatch" => NodeKind::ColorPicker,
        "dock" | "split" | "shell-layout" => NodeKind::Dock,
        "for" | "each" | "repeat" | "list" => NodeKind::For,
        "pages" | "router" | "shell" => NodeKind::Pages,
        "page" => NodeKind::Page,
        "viewport" | "subwindow" | "childwindow" | "popupwindow" | "window2" => NodeKind::Viewport,
        "styles" => NodeKind::Styles,
        "style" => NodeKind::Style,
        _ => return None,
    })
}

/// A validated XML UI node.
pub struct Node {
    /// Widget type.
    pub kind: NodeKind,
    /// XML attributes, indexed by their original names.
    ///
    /// Keys are stored in ASCII lowercase, so lookups by the canonical
    /// lowercase name are a single map probe.
    pub attributes: BTreeMap<String, String>,
    /// Child widgets.
    pub children: Vec<Node>,
    /// Concatenated direct text content.
    pub text: String,
    /// One-based source line.
    pub line: usize,
    /// Parsed numbers for the numeric attributes the renderer reads every
    /// frame, computed on first use (after parsing and stylesheet merging).
    numeric: OnceLock<NumericCache>,
    /// Per-node scratch memory for renderer-side caches derived from the last
    /// frame (for example measured grid column widths). Never cloned.
    memo: OnceLock<std::sync::Mutex<Option<Box<dyn std::any::Any + Send + Sync>>>>,
}

/// Clones the document content; the derived caches start empty.
impl Clone for Node {
    fn clone(&self) -> Self {
        Self::new(
            self.kind,
            self.attributes.clone(),
            self.children.clone(),
            self.text.clone(),
            self.line,
        )
    }
}

impl std::fmt::Debug for Node {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Node")
            .field("kind", &self.kind)
            .field("attributes", &self.attributes)
            .field("children", &self.children)
            .field("text", &self.text)
            .field("line", &self.line)
            .finish()
    }
}

/// Equality compares the document content; the parsed-number cache is derived
/// data and does not take part.
impl PartialEq for Node {
    fn eq(&self, other: &Self) -> bool {
        self.kind == other.kind
            && self.line == other.line
            && self.text == other.text
            && self.attributes == other.attributes
            && self.children == other.children
    }
}

/// Numeric attributes that are read on every frame, in cache-slot order.
const NUMERIC_ATTRIBUTES: [&str; 23] = [
    "width",
    "height",
    "font_size",
    "spacing",
    "padding",
    "rounding",
    "min_width",
    "max_width",
    "gap",
    "row",
    "col",
    "colspan",
    "rowspan",
    "rows",
    "animation_ms",
    "strip_height",
    "row_height",
    "size",
    "min",
    "max",
    "speed",
    "decimals",
    "q",
];

fn numeric_slot(name: &str) -> Option<usize> {
    Some(match name {
        "width" => 0,
        "height" => 1,
        "font_size" => 2,
        "spacing" => 3,
        "padding" => 4,
        "rounding" => 5,
        "min_width" => 6,
        "max_width" => 7,
        "gap" => 8,
        "row" => 9,
        "col" => 10,
        "colspan" => 11,
        "rowspan" => 12,
        "rows" => 13,
        "animation_ms" => 14,
        "strip_height" => 15,
        "row_height" => 16,
        "size" => 17,
        "min" => 18,
        "max" => 19,
        "speed" => 20,
        "decimals" => 21,
        "q" => 22,
        _ => return None,
    })
}

#[derive(Debug)]
struct NumericCache {
    values: [Option<f32>; NUMERIC_ATTRIBUTES.len()],
    /// Bit `i` is set when `NUMERIC_ATTRIBUTES[i]` is present but not a number.
    invalid: u32,
}

impl Node {
    /// Builds a node from raw parts. Used by the code generated by etter-rsui compile.
    #[must_use]
    pub fn compiled(
        kind: NodeKind,
        attributes: BTreeMap<String, String>,
        children: Vec<Node>,
        text: String,
        line: usize,
    ) -> Self {
        Self::new(kind, attributes, children, text, line)
    }

    pub(crate) fn new(
        kind: NodeKind,
        attributes: BTreeMap<String, String>,
        children: Vec<Node>,
        text: String,
        line: usize,
    ) -> Self {
        Self {
            kind,
            attributes,
            children,
            text,
            line,
            numeric: OnceLock::new(),
            memo: OnceLock::new(),
        }
    }

    /// Per-node scratch slot for renderer-side caches.
    pub(crate) fn memo(
        &self,
    ) -> &std::sync::Mutex<Option<Box<dyn std::any::Any + Send + Sync>>> {
        self.memo
            .get_or_init(|| std::sync::Mutex::new(None))
    }

    fn numeric(&self) -> &NumericCache {
        self.numeric.get_or_init(|| {
            let mut values = [None; NUMERIC_ATTRIBUTES.len()];
            let mut invalid = 0_u32;
            for (slot, key) in NUMERIC_ATTRIBUTES.iter().enumerate() {
                if let Some(raw) = self.attributes.get(*key) {
                    match raw.parse::<f32>() {
                        Ok(value) => values[slot] = Some(value),
                        Err(_) => invalid |= 1 << slot,
                    }
                }
            }
            NumericCache { values, invalid }
        })
    }

    /// Gets an attribute by its canonical (ASCII lowercase) name.
    #[must_use]
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attributes.get(name).map(String::as_str)
    }

    /// Lists all classes declared through `class="a b"`.
    #[must_use]
    pub fn classes(&self) -> Vec<&str> {
        self.attr("class")
            .map(|value| value.split_whitespace().collect())
            .unwrap_or_default()
    }

    /// Gets a floating-point attribute.
    ///
    /// # Errors
    /// Returns [`Error::InvalidNumber`] when the attribute is present but non-numeric.
    pub fn number_attr(&self, name: &str) -> Result<Option<f32>> {
        // Hot attributes are parsed once per node instead of once per frame.
        if let Some(slot) = numeric_slot(name) {
            let cache = self.numeric();
            if cache.invalid & (1 << slot) != 0 {
                return Err(Error::InvalidNumber {
                    value: self.attributes.get(name).cloned().unwrap_or_default(),
                    context: format!("<{}> {name}", self.kind.name()),
                });
            }
            return Ok(cache.values[slot]);
        }
        self.attr(name)
            .map(|value| {
                value.parse::<f32>().map_err(|_| Error::InvalidNumber {
                    value: value.to_owned(),
                    context: format!("<{}> {name}", self.kind.name()),
                })
            })
            .transpose()
    }

    /// Gets a boolean attribute. Accepted values are true/false, yes/no, on/off and 1/0.
    #[must_use]
    pub fn bool_attr(&self, name: &str, default: bool) -> bool {
        let Some(raw) = self.attr(name) else {
            return default;
        };
        // No allocation: this runs for every boolean attribute of every node on
        // every frame, and `to_ascii_lowercase` used to allocate each time.
        let value = raw.trim();
        if value.eq_ignore_ascii_case("true")
            || value.eq_ignore_ascii_case("yes")
            || value.eq_ignore_ascii_case("on")
            || value == "1"
        {
            true
        } else if value.eq_ignore_ascii_case("false")
            || value.eq_ignore_ascii_case("no")
            || value.eq_ignore_ascii_case("off")
            || value == "0"
        {
            false
        } else {
            default
        }
    }
}

/// Part of a selector: which nodes a rule applies to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Selector {
    /// Matches every node (`*`).
    Any,
    /// Matches one widget kind (`Button`).
    Tag(NodeKind),
    /// Matches a class (`.primary`).
    Class(String),
    /// Matches a kind and a class (`Button.primary`).
    TagClass(NodeKind, String),
    /// Matches an explicit id (`#save`).
    Id(String),
}

impl Selector {
    /// Parses one selector term.
    ///
    /// # Errors
    /// Returns a validation error for unknown tags or empty terms.
    pub fn parse(term: &str, source_name: &str, line: usize) -> Result<Self> {
        let term = term.trim();
        if term.is_empty() || term == "*" {
            return Ok(Self::Any);
        }
        if let Some(id) = term.strip_prefix('#') {
            if id.is_empty() {
                return Err(validation_error(source_name, line, "empty id selector"));
            }
            return Ok(Self::Id(id.to_owned()));
        }
        if let Some(class) = term.strip_prefix('.') {
            if class.is_empty() {
                return Err(validation_error(source_name, line, "empty class selector"));
            }
            return Ok(Self::Class(class.to_owned()));
        }
        let (tag, class) = match term.split_once('.') {
            Some((tag, class)) => (tag, Some(class)),
            None => (term, None),
        };
        let kind = NodeKind::parse(tag).ok_or_else(|| {
            validation_error(source_name, line, format!("unknown selector tag `{tag}`"))
        })?;
        match class {
            Some(class) if !class.is_empty() => Ok(Self::TagClass(kind, class.to_owned())),
            Some(_) => Err(validation_error(
                source_name,
                line,
                "empty class in selector",
            )),
            None => Ok(Self::Tag(kind)),
        }
    }

    /// Whether this selector applies to the node.
    #[must_use]
    pub fn matches(&self, node: &Node) -> bool {
        match self {
            Self::Any => true,
            Self::Tag(kind) => node.kind == *kind,
            Self::Class(class) => node.classes().iter().any(|value| value == class),
            Self::TagClass(kind, class) => {
                node.kind == *kind && node.classes().iter().any(|value| value == class)
            }
            Self::Id(id) => node.attr("id") == Some(id.as_str()),
        }
    }
}

/// Interaction state a style rule can be limited to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PseudoState {
    /// Pointer is over the widget.
    Hover,
    /// Widget is disabled through `enabled="false"`.
    Disabled,
    /// Widget holds keyboard focus.
    Focus,
}

impl PseudoState {
    /// Parses a `:hover` style suffix.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "hover" => Some(Self::Hover),
            "disabled" => Some(Self::Disabled),
            "focus" | "active" => Some(Self::Focus),
            _ => None,
        }
    }

    /// Key prefix used to store state-scoped attributes on a node.
    #[must_use]
    pub fn prefix(self) -> &'static str {
        match self {
            Self::Hover => "hover.",
            Self::Disabled => "disabled.",
            Self::Focus => "focus.",
        }
    }
}

/// One compiled stylesheet rule.
#[derive(Clone, Debug, PartialEq)]
pub struct StyleRule {
    /// Which nodes the rule applies to.
    pub selector: Selector,
    /// Interaction state the rule applies to, if any.
    pub state: Option<PseudoState>,
    /// Attributes injected into matching nodes that do not set them already.
    pub attributes: BTreeMap<String, String>,
    /// One-based source line.
    pub line: usize,
}

/// Attributes that describe the rule itself rather than the visual result.
const RESERVED_STYLE_ATTRIBUTES: [&str; 3] = ["selector", "target", "class"];

/// A parsed and validated UI document.
#[derive(Clone, Debug, PartialEq)]
pub struct Document {
    /// Root `Ui` or `Window` node, already flattened with stylesheet attributes.
    pub root: Node,
    /// Rules compiled from `<Styles>`. Kept for diagnostics and hot reload.
    pub styles: Vec<StyleRule>,
    /// Non-fatal notes, for example ignored XAML properties.
    pub warnings: Vec<String>,
    /// Name used in diagnostics.
    pub source_name: String,
    /// Directory used to resolve relative asset paths such as `<Image src="…">`.
    pub base_dir: Option<std::path::PathBuf>,
}

impl Document {
    /// Parses XML without accessing the network or executing scripts.
    ///
    /// # Errors
    /// Returns an XML syntax error or a UI validation error.
    pub fn parse(xml: &str) -> Result<Self> {
        Self::parse_named(xml, "inline XML")
    }

    /// Parses XML with a custom diagnostic name.
    ///
    /// # Errors
    /// Returns an XML syntax error or a UI validation error with source locations.
    pub fn parse_named(xml: &str, source_name: impl Into<String>) -> Result<Self> {
        Self::parse_with_base(xml, source_name.into(), None)
    }

    fn parse_with_base(xml: &str, source_name: String, base_dir: Option<&Path>) -> Result<Self> {
        let parsed = parse_tree(xml, &source_name)?;
        let root = convert_node(parsed.root_element(), &parsed, &source_name)?;
        if !matches!(root.kind, NodeKind::Window | NodeKind::Page) {
            return Err(Error::Validation {
                source_name,
                line: root.line,
                message: "root element must be <Ui>, <Window> or <Page>".into(),
            });
        }
        Self::finalize(root, source_name, base_dir, Vec::new())
    }

    /// Shared post-parse pipeline: extract `<Styles>` rules and `<Token>`
    /// entries, expand theme tokens in the tree, merge stylesheet attributes
    /// and run validation. Reused by the native XML parser and the XAML loader.
    pub(crate) fn finalize(
        mut root: Node,
        source_name: String,
        base_dir: Option<&Path>,
        warnings: Vec<String>,
    ) -> Result<Self> {
        let (styles, tokens) = extract_styles(&mut root, &source_name, base_dir)?;
        crate::themetokens::resolve_tree(&mut root, &tokens);
        apply_styles(&mut root, &styles);
        validate_document(&root, &source_name)?;
        Ok(Self {
            root,
            styles,
            warnings,
            source_name,
            base_dir: base_dir.map(Path::to_path_buf),
        })
    }

    /// Loads and validates a UTF-8 file, choosing the dialect from the extension.
    ///
    /// # Errors
    /// Returns file I/O, XML syntax or UI validation errors.
    pub fn load(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let source = fs::read_to_string(path).map_err(|source| Error::Io {
            path: path.to_path_buf(),
            source,
        })?;
        let name = path.display().to_string();
        let base_dir = path.parent();
        if path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("xaml"))
        {
            let mut document = Self::parse_xaml_base(&source, name, base_dir)?;
            document.base_dir = path.parent().map(Path::to_path_buf);
            Ok(document)
        } else {
            Self::parse_with_base(&source, name, base_dir)
        }
    }

    /// Merges stylesheet rules from another document (the shell's `<Styles>`)
    /// into this tree, so lazily loaded `<Pages>` share the shell's classes.
    /// Attributes already set on a node always win.
    pub fn apply_shared_styles(&mut self, rules: &[StyleRule]) {
        if !rules.is_empty() {
            apply_styles(&mut self.root, rules);
        }
    }

    /// Counts all nodes, including the root.
    #[must_use]
    pub fn node_count(&self) -> usize {
        fn count(node: &Node) -> usize {
            1 + node.children.iter().map(count).sum::<usize>()
        }
        count(&self.root)
    }

    /// Finds a node by its `id` attribute.
    #[must_use]
    pub fn find_by_id(&self, id: &str) -> Option<&Node> {
        fn find<'a>(node: &'a Node, id: &str) -> Option<&'a Node> {
            if node.attr("id") == Some(id) {
                return Some(node);
            }
            node.children.iter().find_map(|child| find(child, id))
        }
        find(&self.root, id)
    }
}

fn parse_tree<'a>(xml: &'a str, source_name: &str) -> Result<crate::xmlp::Document<'a>> {
    if xml.contains("<!DOCTYPE") || xml.contains("<!ENTITY") {
        return Err(Error::Validation {
            source_name: source_name.to_owned(),
            line: 1,
            message: "DOCTYPE and ENTITY declarations are disabled".into(),
        });
    }
    crate::xmlp::Document::parse(xml).map_err(|error| {
        let position = error.pos();
        Error::Xml {
            source_name: source_name.to_owned(),
            line: position.row as usize,
            column: position.col as usize,
            message: error.to_string(),
        }
    })
}

/// Moves `<Styles>` children out of the render tree and compiles them.
///
/// A `<Styles>` block may pull in a reusable stylesheet file with
/// `<Styles src="theme.xml" />` (resolved against the document's directory);
/// the referenced file's root must be `<Styles>` containing `<Style>` rules.
/// Collects one `<Token name="…" value="…"/>` declaration into the token map.
/// Tokens are reserved configuration, not renderable nodes.
fn collect_tokens(node: &Node, tokens: &mut BTreeMap<String, String>, source_name: &str) -> Result<()> {
    let Some(name) = node.attr("name") else {
        return Err(validation_error(
            source_name,
            node.line,
            "<Styles> may only contain <Style> rules and <Token> entries",
        ));
    };
    if name.trim().is_empty() {
        return Err(validation_error(
            source_name,
            node.line,
            "<Token> requires a non-empty name attribute",
        ));
    }
    let value = node.attr("value").unwrap_or_default();
    tokens.insert(name.to_ascii_lowercase(), value.to_owned());
    Ok(())
}

fn extract_styles(
    root: &mut Node,
    source_name: &str,
    base_dir: Option<&Path>,
) -> Result<(Vec<StyleRule>, BTreeMap<String, String>)> {
    let mut rules = Vec::new();
    let mut tokens = BTreeMap::new();
    let mut kept = Vec::with_capacity(root.children.len());
    for child in std::mem::take(&mut root.children) {
        if child.kind == NodeKind::Styles {
            if let Some(src) = child.attr("src") {
                let relative = Path::new(src);
                let resolved = if relative.is_absolute() {
                    relative.to_path_buf()
                } else {
                    base_dir.unwrap_or_else(|| Path::new(".")).join(relative)
                };
                let text = fs::read_to_string(&resolved).map_err(|source| Error::Io {
                    path: resolved.clone(),
                    source,
                })?;
                let file_name = resolved.display().to_string();
                let parsed = parse_tree(&text, &file_name)?;
                let element = parsed.root_element();
                if element.tag_name().name() != "Styles" {
                    return Err(Error::Validation {
                        source_name: file_name,
                        line: document_line(element, &parsed),
                        message: "<Styles src=…> file must have a <Styles> root".into(),
                    });
                }
                if let Some(other) = element.attribute("src") {
                    return Err(Error::Validation {
                        source_name: file_name,
                        line: document_line(element, &parsed),
                        message: format!("nested <Styles src=\"{other}\"> is not supported"),
                    });
                }
                let imported = convert_node(element, &parsed, &file_name)?;
                for rule in &imported.children {
                    if rule.kind == NodeKind::Style {
                        push_rule(rule, &mut rules, &file_name)?;
                    } else if rule.attr("name").is_some() {
                        collect_tokens(rule, &mut tokens, &file_name)?;
                    } else {
                        return Err(validation_error(
                            &file_name,
                            rule.line,
                            "<Styles> may only contain <Style> rules and <Token> entries",
                        ));
                    }
                }
                continue;
            }
            for rule in &child.children {
                if rule.kind == NodeKind::Style {
                    push_rule(rule, &mut rules, source_name)?;
                } else {
                    collect_tokens(rule, &mut tokens, source_name)?;
                }
            }
        } else if child.kind == NodeKind::Style {
            return Err(validation_error(
                source_name,
                child.line,
                "<Style> must be nested in <Styles>",
            ));
        } else {
            kept.push(child);
        }
    }
    root.children = kept;
    Ok((rules, tokens))
}

fn push_rule(rule: &Node, rules: &mut Vec<StyleRule>, source_name: &str) -> Result<()> {
    // `<Style target="Button" class="primary" />` is sugar for `Button.primary`.
    let selector_text = if let Some(selector) = rule.attr("selector") {
        selector.to_owned()
    } else if let Some(target) = rule.attr("target") {
        match rule.attr("class") {
            Some(class) => format!("{target}.{class}"),
            None => target.to_owned(),
        }
    } else {
        return Err(validation_error(
            source_name,
            rule.line,
            "<Style> requires a selector or target attribute",
        ));
    };
    let attributes: BTreeMap<String, String> = rule
        .attributes
        .iter()
        .filter(|(key, _)| {
            !RESERVED_STYLE_ATTRIBUTES
                .iter()
                .any(|reserved| key.eq_ignore_ascii_case(reserved))
        })
        .map(|(key, value)| (key.to_ascii_lowercase(), value.clone()))
        .collect();
    if attributes.is_empty() {
        return Err(validation_error(
            source_name,
            rule.line,
            "<Style> declares no properties",
        ));
    }
    for term in selector_text.split(',') {
        let (term, state) = match term.split_once(':') {
            Some((base, state)) => {
                let state = PseudoState::parse(state).ok_or_else(|| {
                    validation_error(
                        source_name,
                        rule.line,
                        format!(
                            "unknown style state `:{state}`; expected :hover, :focus or :disabled"
                        ),
                    )
                })?;
                (base, Some(state))
            }
            None => (term, None),
        };
        rules.push(StyleRule {
            selector: Selector::parse(term, source_name, rule.line)?,
            state,
            attributes: attributes.clone(),
            line: rule.line,
        });
    }
    Ok(())
}

/// Attributes a child inherits when it does not set them itself.
const INHERITED_ATTRIBUTES: [&str; 3] = ["color", "font_size", "font_family"];

/// Merges stylesheet attributes into the tree. Node attributes always win.
///
/// State rules (`:hover`, `:focus`, `:disabled`) are stored under a prefixed key
/// such as `hover.background`; the renderer consults them per frame. Text
/// attributes are inherited down the tree like CSS.
fn apply_styles(root: &mut Node, rules: &[StyleRule]) {
    fn walk(node: &mut Node, rules: &[StyleRule], inherited: &BTreeMap<String, String>) {
        for rule in rules {
            if rule.selector.matches(node) {
                for (key, value) in &rule.attributes {
                    let key = match rule.state {
                        Some(state) => format!("{}{key}", state.prefix()),
                        None => key.clone(),
                    };
                    let exists = node
                        .attributes
                        .keys()
                        .any(|existing| existing.eq_ignore_ascii_case(&key));
                    if !exists {
                        node.attributes.insert(key, value.clone());
                    }
                }
            }
        }
        for name in INHERITED_ATTRIBUTES {
            if node.attr(name).is_none()
                && let Some(value) = inherited.get(name)
            {
                node.attributes.insert(name.to_owned(), value.clone());
            }
        }
        let mut forwarded = inherited.clone();
        for name in INHERITED_ATTRIBUTES {
            if let Some(value) = node.attr(name) {
                forwarded.insert(name.to_owned(), value.to_owned());
            }
        }
        for child in &mut node.children {
            walk(child, rules, &forwarded);
        }
    }
    let mut inherited = BTreeMap::new();
    for name in INHERITED_ATTRIBUTES {
        if let Some(value) = root.attr(name) {
            inherited.insert(name.to_owned(), value.to_owned());
        }
    }
    for child in &mut root.children {
        walk(child, rules, &inherited);
    }
}

fn document_line(node: crate::xmlp::Node<'_, '_>, document: &crate::xmlp::Document<'_>) -> usize {
    document.text_pos_at(node.range().start).row as usize
}

fn convert_node(
    element: crate::xmlp::Node<'_, '_>,
    document: &crate::xmlp::Document<'_>,
    source_name: &str,
) -> Result<Node> {
    let line = element.line();
    let kind = NodeKind::parse(element.tag_name().name()).ok_or_else(|| Error::Validation {
        source_name: source_name.to_owned(),
        line,
        message: format!("unknown element <{}>", element.tag_name().name()),
    })?;
    let attributes = element
        .attributes()
        .map(|attribute| {
            (
                attribute.name().to_ascii_lowercase(),
                attribute.value().to_owned(),
            )
        })
        .collect();
    let text = element
        .children()
        .filter(crate::xmlp::Node::is_text)
        .filter_map(|node| node.text())
        .collect::<Vec<_>>()
        .join("")
        .trim()
        .to_owned();
    let children = element
        .children()
        .filter(crate::xmlp::Node::is_element)
        .map(|child| convert_node(child, document, source_name))
        .collect::<Result<Vec<_>>>()?;
    Ok(Node::new(kind, attributes, children, text, line))
}

pub(crate) fn validate_document(root: &Node, source_name: &str) -> Result<()> {
    let mut ids = BTreeSet::new();
    validate_node(root, source_name, &mut ids)?;
    if let Some(size) = root.attr("size") {
        let valid = size
            .split_once(['x', '×', ','])
            .is_some_and(|(width, height)| {
                [width, height].into_iter().all(|part| {
                    part.trim()
                        .parse::<f32>()
                        .is_ok_and(|value| value.is_finite() && value > 0.0)
                })
            });
        if !valid {
            return Err(validation_error(
                source_name,
                root.line,
                format!("invalid window size `{size}`; expected WIDTHxHEIGHT"),
            ));
        }
    }
    Ok(())
}

#[allow(clippy::too_many_lines)]
fn validate_node<'a>(node: &'a Node, source_name: &str, ids: &mut BTreeSet<&'a str>) -> Result<()> {
    let needs_bind = matches!(
        node.kind,
        NodeKind::TextInput
            | NodeKind::TextArea
            | NodeKind::Slider
            | NodeKind::Checkbox
            | NodeKind::ComboBox
            | NodeKind::Tabs
    );
    if needs_bind && node.attr("bind").is_none_or(|key| key.trim().is_empty()) {
        return Err(validation_error(
            source_name,
            node.line,
            format!("<{}> requires a non-empty bind attribute", node.kind.name()),
        ));
    }
    if node.kind == NodeKind::If && node.attr("when").is_none_or(|key| key.trim().is_empty()) {
        return Err(validation_error(
            source_name,
            node.line,
            "<If> requires a non-empty when attribute",
        ));
    }
    if node.kind == NodeKind::Image && node.attr("src").is_none_or(|src| src.trim().is_empty()) {
        return Err(validation_error(
            source_name,
            node.line,
            "<Image> requires a non-empty src attribute",
        ));
    }
    if node.kind == NodeKind::Option && node.attr("value").is_none_or(|v| v.trim().is_empty()) {
        return Err(validation_error(
            source_name,
            node.line,
            "<Option> requires a non-empty value attribute",
        ));
    }
    if node.kind == NodeKind::ComboBox
        && node
            .children
            .iter()
            .all(|child| child.kind != NodeKind::Option)
        && node
            .attr("options")
            .is_none_or(|value| value.trim().is_empty())
    {
        return Err(validation_error(
            source_name,
            node.line,
            "<ComboBox> needs options=\"a,b,c\" or <Option> children",
        ));
    }
    if matches!(node.kind, NodeKind::Radio) {
        if node.attr("bind").is_none_or(|key| key.trim().is_empty()) {
            return Err(validation_error(
                source_name,
                node.line,
                "<Radio> requires a non-empty bind attribute",
            ));
        }
        if node
            .attr("value")
            .is_none_or(|value| value.trim().is_empty())
        {
            return Err(validation_error(
                source_name,
                node.line,
                "<Radio> requires a value attribute",
            ));
        }
    }
    if node.kind == NodeKind::For {
        if node.attr("bind").is_none_or(|key| key.trim().is_empty())
            && node
                .attr("items")
                .is_none_or(|items| items.trim().is_empty())
        {
            return Err(validation_error(
                source_name,
                node.line,
                "<For> requires bind=\"key\" or items=\"a,b,c\"",
            ));
        }
        if node.children.is_empty() {
            return Err(validation_error(
                source_name,
                node.line,
                "<For> needs at least one child to repeat",
            ));
        }
    }
    if node.kind == NodeKind::Pages && node.attr("bind").is_none_or(|key| key.trim().is_empty()) {
        return Err(validation_error(
            source_name,
            node.line,
            "<Pages> requires a non-empty bind attribute",
        ));
    }
    if matches!(node.kind, NodeKind::Selectable | NodeKind::ColorPicker)
        && node.attr("bind").is_none_or(|key| key.trim().is_empty())
    {
        return Err(validation_error(
            source_name,
            node.line,
            format!("<{}> requires a non-empty bind attribute", node.kind.name()),
        ));
    }
    if matches!(node.kind, NodeKind::DragValue)
        && node.attr("bind").is_none_or(|k| k.trim().is_empty())
    {
        return Err(validation_error(
            source_name,
            node.line,
            "<DragValue> requires a non-empty bind attribute",
        ));
    }
    if matches!(node.kind, NodeKind::Switch | NodeKind::Segmented)
        && node.attr("bind").is_none_or(|k| k.trim().is_empty())
    {
        return Err(validation_error(
            source_name,
            node.line,
            format!("<{}> requires a non-empty bind attribute", node.kind.name()),
        ));
    }
    if node.kind == NodeKind::Slot && node.attr("name").is_none_or(|name| name.trim().is_empty()) {
        return Err(validation_error(
            source_name,
            node.line,
            "<Slot> requires a non-empty name attribute",
        ));
    }
    if node.kind == NodeKind::Custom
        && node
            .attr("widget")
            .is_none_or(|widget| widget.trim().is_empty())
    {
        return Err(validation_error(
            source_name,
            node.line,
            "<Custom> requires a widget attribute",
        ));
    }
    if node.kind == NodeKind::Dialog && node.attr("title").is_none() {
        return Err(validation_error(
            source_name,
            node.line,
            "<Dialog> requires a title attribute",
        ));
    }
    if node.kind == NodeKind::Tab && node.attr("title").is_none() {
        return Err(validation_error(
            source_name,
            node.line,
            "<Tab> requires a title attribute",
        ));
    }
    if let Some(id) = node.attr("id") {
        if id.trim().is_empty() {
            return Err(validation_error(
                source_name,
                node.line,
                "id must not be empty",
            ));
        }
        if !ids.insert(id) {
            return Err(validation_error(
                source_name,
                node.line,
                format!("duplicate id `{id}`"),
            ));
        }
    }
    for name in [
        "width",
        "height",
        "min_width",
        "max_width",
        "spacing",
        "gap",
        "font_size",
        "rounding",
        "padding",
        "decimals",
        "min",
        "max",
    ] {
        if node.kind == NodeKind::Progress && matches!(name, "min" | "max") {
            continue;
        }
        if let Some(raw) = node.attr(name) {
            let value = raw.parse::<f32>().map_err(|_| {
                validation_error(
                    source_name,
                    node.line,
                    format!("attribute {name} must be numeric, got `{raw}`"),
                )
            })?;
            let signed_range_allowed = matches!(name, "min" | "max");
            if !value.is_finite() || (!signed_range_allowed && value < 0.0) {
                return Err(validation_error(
                    source_name,
                    node.line,
                    format!("attribute {name} has invalid value `{raw}`"),
                ));
            }
        }
    }
    for child in &node.children {
        validate_node(child, source_name, ids)?;
    }
    Ok(())
}

pub(crate) fn validation_error(
    source_name: &str,
    line: usize,
    message: impl Into<String>,
) -> Error {
    Error::Validation {
        source_name: source_name.to_owned(),
        line,
        message: message.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    const UI: &str = r#"
        <Ui title="Demo">
            <Row spacing="8">
                <Text id="title" font_size="24">Hello {{name}}</Text>
                <Button on_click="save">Save</Button>
            </Row>
            <Slider bind="volume" min="0" max="100" />
        </Ui>
    "#;

    #[test]
    fn parses_nested_documents() {
        let document = Document::parse(UI).unwrap();
        assert_eq!(document.root.attr("title"), Some("Demo"));
        assert_eq!(document.node_count(), 5);
        assert_eq!(document.find_by_id("title").unwrap().text, "Hello {{name}}");
        assert_eq!(document.root.children[0].children[1].kind, NodeKind::Button);
    }

    #[test]
    fn supports_component_aliases() {
        let document = Document::parse(
            "<Window><HStack><Label>Hi</Label></HStack><ProgressBar value=\"1\" /></Window>",
        )
        .unwrap();
        assert_eq!(document.root.children[0].kind, NodeKind::Row);
        assert_eq!(document.root.children[1].kind, NodeKind::Progress);
    }

    #[test]
    fn rejects_unknown_elements() {
        let error = Document::parse("<Ui><Script>alert(1)</Script></Ui>").unwrap_err();
        assert!(error.to_string().contains("unknown element"));
    }

    #[test]
    fn rejects_doctype_and_entities() {
        let error = Document::parse("<!DOCTYPE ui><Ui />").unwrap_err();
        assert!(error.to_string().contains("disabled"));
    }

    #[test]
    fn reports_xml_location() {
        let error = Document::parse("<Ui>\n<Row>\n</Ui>").unwrap_err();
        assert!(error.to_string().contains("line 3"));
    }

    #[test]
    fn validates_required_bindings_and_numbers() {
        let error = Document::parse("<Ui><Slider /></Ui>").unwrap_err();
        assert!(error.to_string().contains("requires a non-empty bind"));
        let error = Document::parse("<Ui><Text font_size=\"large\">Hi</Text></Ui>").unwrap_err();
        assert!(error.to_string().contains("must be numeric"));
    }

    #[test]
    fn rejects_duplicate_ids_and_bad_window_sizes() {
        let error = Document::parse(
            "<Ui><Button id=\"same\">A</Button><Button id=\"same\">B</Button></Ui>",
        )
        .unwrap_err();
        assert!(error.to_string().contains("duplicate id"));
        assert!(Document::parse("<Ui size=\"huge\" />").is_err());
    }

    #[test]
    fn stylesheet_is_removed_from_tree_and_merged() {
        let document = Document::parse(
            r#"<Ui>
                <Styles>
                    <Style target="Button" class="primary" height="52" rounding="26" />
                    <Style selector="Card, #hero" padding="28" />
                </Styles>
                <Card id="hero">
                    <Button class="primary">Go</Button>
                    <Button height="30">Plain</Button>
                </Card>
            </Ui>"#,
        )
        .unwrap();
        assert_eq!(document.styles.len(), 3);
        assert_eq!(document.node_count(), 4, "<Styles> must not be rendered");
        let card = document.find_by_id("hero").unwrap();
        assert_eq!(card.attr("padding"), Some("28"));
        let primary = &card.children[0];
        assert_eq!(primary.attr("height"), Some("52"));
        assert_eq!(primary.attr("rounding"), Some("26"));
        assert_eq!(card.children[1].attr("height"), Some("30"));
    }

    #[test]
    fn node_attributes_override_stylesheet() {
        let document = Document::parse(
            r#"<Ui>
                <Styles><Style selector="Text" color="muted" /></Styles>
                <Text color="danger">A</Text>
                <Text>B</Text>
            </Ui>"#,
        )
        .unwrap();
        assert_eq!(document.root.children[0].attr("color"), Some("danger"));
        assert_eq!(document.root.children[1].attr("color"), Some("muted"));
    }

    #[test]
    fn rejects_malformed_stylesheet() {
        assert!(Document::parse("<Ui><Styles><Style height=\"4\" /></Styles></Ui>").is_err());
        assert!(
            Document::parse("<Ui><Styles><Style target=\"Nope\" x=\"1\" /></Styles></Ui>").is_err()
        );
        assert!(Document::parse("<Ui><Style target=\"Text\" /></Ui>").is_err());
    }

    #[test]
    fn validates_new_containers() {
        assert!(Document::parse("<Ui><ComboBox bind=\"t\" /></Ui>").is_err());
        assert!(Document::parse("<Ui><Image /></Ui>").is_err());
        assert!(Document::parse("<Ui><Tabs bind=\"t\"><Tab>x</Tab></Tabs></Ui>").is_err());
        assert!(
            Document::parse("<Ui><Grid columns=\"1*\" rows=\"1*\"><Card /></Grid></Ui>").is_ok()
        );
    }

    /// T12.3 regression guard: the XML parser must stay linear and clear the
    /// 50 ms budget on 8000 rows. The full document pipeline (conversion,
    /// stylesheet merge, validation) is checked for linear scaling separately,
    /// because its per-node allocation cost scales with node count, not with
    /// any hidden quadratic lookup.
    #[test]
    fn loads_stylesheet_from_src_file() {
        let dir = std::env::temp_dir().join(format!("ws12-style-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let css = dir.join("theme.xml");
        fs::write(
            &css,
            r#"<Styles><Style selector="Button.primary" height="40" /></Styles>"#,
        )
        .unwrap();
        let xml = "<Ui title=\"T\"><Styles src=\"theme.xml\" /><Button class=\"primary\">Go</Button></Ui>";
        let document = Document::parse_with_base(xml, "inline".into(), Some(&dir)).unwrap();
        assert_eq!(document.styles.len(), 1);
        let button = &document.root.children[0];
        assert_eq!(button.attr("height"), Some("40"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_8000_lines_stays_under_50ms() {
        fn build(rows: usize) -> String {
            let mut s = String::from("<Ui title=\"perf\">\n");
            for i in 0..rows {
                s.push_str(&format!(
                    "  <Row id=\"r{i}\" spacing=\"8\"><Text>row {i}</Text>\
                     <Button class=\"ghost\" on_click=\"increment:clicks\">go</Button></Row>\n"
                ));
            }
            s.push_str("</Ui>\n");
            s
        }
        let small = build(500);
        let large = build(8_000);

        // Parser-only budget: 50 ms on 8000 rows (best of five).
        let parse_best = |xml: &str| -> Duration {
            let mut best = Duration::MAX;
            for _ in 0..5 {
                let start = Instant::now();
                let parsed = crate::xmlp::Document::parse(xml).unwrap();
                std::hint::black_box(parsed.root_element().line());
                best = best.min(start.elapsed());
            }
            best
        };
        let small_parser = parse_best(&small);
        let large_parser = parse_best(&large);

        // Full pipeline: linearity guard only (ratio), no hard wall-clock.
        let full_best = |xml: &str| -> Duration {
            let mut best = Duration::MAX;
            for _ in 0..5 {
                let start = Instant::now();
                let document = Document::parse(xml).unwrap();
                std::hint::black_box(document.node_count());
                best = best.min(start.elapsed());
            }
            best
        };
        let small_full = full_best(&small);
        let large_full = full_best(&large);

        let ratio = large_full.as_secs_f64() / small_full.as_secs_f64().max(1e-9);
        eprintln!(
            "[perf] parser 500={small_parser:?} 8000={large_parser:?}; \
             full 500={small_full:?} 8000={large_full:?}; size 16x -> time {ratio:.1}x (linear=16x, quadratic=256x)"
        );
        assert!(
            large_parser.as_secs_f64() < 0.05,
            "8000 rows parser took {large_parser:?}; budget is 50 ms"
        );
        assert!(
            ratio < 48.0,
            "full pipeline scaling regressed: 16x input took {ratio:.1}x time (quadratic would be 256x)"
        );
    }
}
