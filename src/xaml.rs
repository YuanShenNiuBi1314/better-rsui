//! XAML subset loader.
//!
//! The goal is honest coverage: a documented subset of WPF XAML is translated
//! into the native document tree, and everything outside the subset produces a
//! warning with a line number instead of a silently wrong layout.

use crate::xml::{Document, Node, NodeKind, validation_error};
use crate::{Error, Result};
use std::collections::BTreeMap;

const XAML_NS: &str = "http://schemas.microsoft.com/winfx/2006/xaml/presentation";
const XAML_LANG_NS: &str = "http://schemas.microsoft.com/winfx/2006/xaml";
const XMLNS_NS: &str = "http://www.w3.org/2000/xmlns/";

impl Document {
    /// Parses a XAML subset document.
    ///
    /// # Errors
    /// Returns an XML syntax error, or a validation error naming the first
    /// unsupported construct.
    pub fn parse_xaml(xaml: &str) -> Result<Self> {
        Self::parse_xaml_named(xaml, "inline XAML")
    }

    /// Parses a XAML subset document with a custom diagnostic name.
    ///
    /// # Errors
    /// Returns an XML syntax error, or a validation error naming the first
    /// unsupported construct.
    pub fn parse_xaml_named(xaml: &str, source_name: impl Into<String>) -> Result<Self> {
        let source_name = source_name.into();
        if xaml.contains("<!DOCTYPE") || xaml.contains("<!ENTITY") {
            return Err(validation_error(
                &source_name,
                1,
                "DOCTYPE and ENTITY declarations are disabled",
            ));
        }
        let parsed = crate::xmlp::Document::parse(xaml).map_err(|error| {
            let position = error.pos();
            Error::Xml {
                source_name: source_name.clone(),
                line: position.row as usize,
                column: position.col as usize,
                message: error.to_string(),
            }
        })?;
        let mut warnings = Vec::new();
        let mut root = translate(
            parsed.root_element(),
            &parsed,
            &source_name,
            &mut warnings,
            true,
        )?;
        root.kind = NodeKind::Window;
        // WPF sizes windows with Width/Height; the native dialect uses `size`.
        let width = root.attributes.remove("width");
        let height = root.attributes.remove("height");
        if let (Some(width), Some(height)) = (width, height) {
            root.attributes
                .insert("size".into(), format!("{width}x{height}"));
        }
        crate::xml::validate_document(&root, &source_name)?;
        Ok(Self {
            root,
            styles: Vec::new(),
            warnings,
            source_name,
            base_dir: None,
        })
    }
}

fn line_of(element: crate::xmlp::Node<'_, '_>, document: &crate::xmlp::Document<'_>) -> usize {
    document.text_pos_at(element.range().start).row as usize
}

#[allow(clippy::too_many_lines)]
fn translate(
    element: crate::xmlp::Node<'_, '_>,
    document: &crate::xmlp::Document<'_>,
    source_name: &str,
    warnings: &mut Vec<String>,
    is_root: bool,
) -> Result<Node> {
    let line = line_of(element, document);
    let tag = element.tag_name().name();
    if let Some(namespace) = element.tag_name().namespace()
        && namespace != XAML_NS
        && !namespace.is_empty()
    {
        return Err(validation_error(
            source_name,
            line,
            format!(
                "custom XAML namespace `{namespace}` on <{tag}> is not supported; \
                 register a Rust widget instead"
            ),
        ));
    }
    let kind = kind_for(tag).ok_or_else(|| {
        validation_error(
            source_name,
            line,
            format!("unsupported XAML element <{tag}>"),
        )
    })?;

    let mut attributes: BTreeMap<String, String> = BTreeMap::new();
    let mut pending_visibility: Option<String> = None;
    let mut orientation = None;
    for attribute in element.attributes() {
        if attribute.namespace() == Some(XMLNS_NS) || attribute.name() == "xmlns" {
            continue;
        }
        let name = attribute.name();
        let value = attribute.value();
        if name == "Orientation" {
            orientation = Some(value.trim().to_owned());
            continue;
        }
        if name == "Name" && attribute.namespace() == Some(XAML_LANG_NS) {
            attributes.insert("id".into(), value.trim().to_owned());
            continue;
        }
        match map_attribute(kind, name, value, line, warnings, is_root) {
            Mapped::Set(key, mapped) => {
                attributes.insert(key.to_owned(), mapped);
            }
            Mapped::Visibility(expression) => pending_visibility = Some(expression),
            Mapped::Ignored => {}
        }
    }
    // `StackPanel`/`DockPanel` change axis with `Orientation`.
    let kind = match orientation.as_deref() {
        Some(value) if value.eq_ignore_ascii_case("horizontal") => match kind {
            NodeKind::Column => NodeKind::Row,
            other => other,
        },
        _ => kind,
    };

    let text = element
        .children()
        .filter(crate::xmlp::Node::is_text)
        .filter_map(|node| node.text())
        .collect::<Vec<_>>()
        .join("")
        .trim()
        .to_owned();

    let mut children = Vec::new();
    for child in element.children().filter(crate::xmlp::Node::is_element) {
        let child_tag = child.tag_name().name();
        // Property elements such as Grid.RowDefinitions configure the parent.
        if child_tag.contains('.') {
            apply_property_element(
                &mut attributes,
                child_tag,
                child,
                document,
                source_name,
                warnings,
            )?;
            continue;
        }
        children.push(translate(child, document, source_name, warnings, false)?);
    }

    // Content properties that XAML allows as a child element.
    if text.is_empty()
        && let Some(content) = attributes.remove("__content")
    {
        attributes.insert("text".into(), content);
    }
    // XAML writes the caption of items and tabs in `Content`/`Header`.
    let caption = attributes.get("text").cloned().or_else(|| {
        if text.is_empty() {
            None
        } else {
            Some(text.clone())
        }
    });
    if let Some(caption) = caption {
        match kind {
            NodeKind::Option => {
                attributes.entry("value".into()).or_insert(caption);
            }
            NodeKind::Tab => {
                attributes.entry("title".into()).or_insert(caption);
            }
            _ => {}
        }
    }

    if kind == NodeKind::Button && !attributes.contains_key("variant") {
        attributes.insert("variant".to_owned(), "secondary".to_owned());
    }

    let body = Node::new(kind, attributes, children, text, line);
    let Some(expression) = pending_visibility else {
        return Ok(body);
    };
    Ok(Node::new(
        NodeKind::If,
        BTreeMap::from([("when".to_owned(), normalize_binding(&expression))]),
        vec![body],
        String::new(),
        line,
    ))
}

/// Maps a length attribute, silently dropping `Auto` and other non-pixels.
fn length(key: &'static str, raw: &str) -> Mapped {
    parse_length(raw).map_or(Mapped::Ignored, |number| {
        Mapped::Set(key, format!("{number}"))
    })
}

/// Maps a length attribute and records a warning when the value is unusable.
fn length_or_warn(
    key: &'static str,
    raw: &str,
    name: &str,
    line: usize,
    warnings: &mut Vec<String>,
) -> Mapped {
    parse_length(raw).map_or_else(
        || {
            warn(warnings, line, name, raw);
            Mapped::Ignored
        },
        |number| Mapped::Set(key, format!("{number}")),
    )
}

fn color_or_warn(
    key: &'static str,
    raw: &str,
    name: &str,
    line: usize,
    warnings: &mut Vec<String>,
) -> Mapped {
    convert_color(raw).map_or_else(
        || {
            warn(warnings, line, name, raw);
            Mapped::Ignored
        },
        |value| Mapped::Set(key, value),
    )
}

enum Mapped {
    Set(&'static str, String),
    Visibility(String),
    Ignored,
}

#[allow(clippy::too_many_lines)]
fn map_attribute(
    kind: NodeKind,
    name: &str,
    value: &str,
    line: usize,
    warnings: &mut Vec<String>,
    is_root: bool,
) -> Mapped {
    let trimmed = value.trim();
    let flag = |key: &'static str, condition: bool| -> Mapped {
        if condition {
            Mapped::Set(key, "true".into())
        } else {
            Mapped::Ignored
        }
    };
    match name {
        "Title" if is_root => Mapped::Set("title", trimmed.to_owned()),
        "Width" => length_or_warn("width", trimmed, name, line, warnings),
        "Height" => length_or_warn("height", trimmed, name, line, warnings),
        "MinWidth" => length("min_width", trimmed),
        "MaxWidth" => length("max_width", trimmed),
        "FontSize" => length("font_size", trimmed),
        "FontWeight" if trimmed.eq_ignore_ascii_case("bold") => {
            Mapped::Set("strong", "true".into())
        }
        "Background" => color_or_warn("background", trimmed, name, line, warnings),
        "Foreground" => color_or_warn("color", trimmed, name, line, warnings),
        "CornerRadius" => length("rounding", trimmed),
        "Padding" => parse_thickness(trimmed).map_or(Mapped::Ignored, |number| {
            Mapped::Set("padding", format!("{number}"))
        }),
        "Margin" if kind == NodeKind::Card => parse_thickness(trimmed)
            .map_or(Mapped::Ignored, |number| {
                Mapped::Set("padding", format!("{number}"))
            }),
        // `Text` on an editor is data binding; on a label it is the caption.
        "Text" | "Content" | "Header"
            if matches!(kind, NodeKind::TextInput | NodeKind::TextArea) =>
        {
            binding_path(trimmed).map_or_else(
                || Mapped::Set("bind", snake_case(trimmed)),
                |path| Mapped::Set("bind", path),
            )
        }
        "Text" | "Content" | "Header" => binding_path(trimmed).map_or_else(
            || Mapped::Set("__content", decode_entities(trimmed)),
            |path| Mapped::Set("text", format!("{{{{{path}}}}}")),
        ),
        // WPF buttons are neutral by default; `IsDefault` marks the primary action.
        "IsDefault" if kind == NodeKind::Button => Mapped::Set(
            "variant",
            if trimmed.eq_ignore_ascii_case("true") {
                "primary".to_owned()
            } else {
                "secondary".to_owned()
            },
        ),
        "Click" | "Command" => Mapped::Set("on_click", trimmed.to_owned()),
        "ToolTip" => Mapped::Set("tooltip", decode_entities(trimmed)),
        "IsEnabled" => {
            if let Some(path) = binding_path(trimmed) {
                Mapped::Set("enabled", format!("{{{{{path}}}}}"))
            } else {
                flag("disabled", trimmed.eq_ignore_ascii_case("false"))
            }
        }
        "IsChecked" => match binding_path(trimmed) {
            Some(path) => Mapped::Set("bind", path),
            None => Mapped::Set("checked", trimmed.to_owned()),
        },
        "Value" | "SelectedValue" => match binding_path(trimmed) {
            Some(path) => Mapped::Set("bind", path),
            None => Mapped::Ignored,
        },
        "Minimum" => Mapped::Set("min", trimmed.to_owned()),
        "Maximum" => Mapped::Set("max", trimmed.to_owned()),
        "Source" => Mapped::Set("src", trimmed.to_owned()),
        "Orientation" => Mapped::Ignored,
        "PasswordChar" => Mapped::Set("password", "true".into()),
        "AcceptsReturn" => flag("multiline", trimmed.eq_ignore_ascii_case("true")),
        "Visibility" => {
            if let Some(path) = binding_path(trimmed) {
                Mapped::Visibility(path)
            } else {
                Mapped::Ignored
            }
        }
        "HorizontalAlignment" => match trimmed.to_ascii_lowercase().as_str() {
            "left" => Mapped::Set("align", "top".into()),
            _ => Mapped::Ignored,
        },
        "VerticalAlignment" => match trimmed.to_ascii_lowercase().as_str() {
            "top" => Mapped::Set("align", "top".into()),
            "bottom" => Mapped::Set("align", "bottom".into()),
            _ => Mapped::Ignored,
        },
        "Grid.Row" => Mapped::Set("row", trimmed.to_owned()),
        "Grid.Column" => Mapped::Set("col", trimmed.to_owned()),
        "PlaceholderText" => Mapped::Set("placeholder", trimmed.to_owned()),
        "Name" => Mapped::Set("id", trimmed.to_owned()),
        "ColumnDefinitions" => Mapped::Set("columns", track_list(trimmed)),
        "RowDefinitions" => Mapped::Set("rows", track_list(trimmed)),
        other => {
            warn(warnings, line, other, trimmed);
            Mapped::Ignored
        }
    }
}

fn apply_property_element(
    attributes: &mut BTreeMap<String, String>,
    tag: &str,
    element: crate::xmlp::Node<'_, '_>,
    document: &crate::xmlp::Document<'_>,
    source_name: &str,
    warnings: &mut Vec<String>,
) -> Result<()> {
    let line = line_of(element, document);
    match tag {
        "Grid.ColumnDefinitions" | "Grid.RowDefinitions" => {
            let key = if tag.contains("Column") {
                "columns"
            } else {
                "rows"
            };
            let mut tracks = Vec::new();
            for definition in element.children().filter(crate::xmlp::Node::is_element) {
                let name = definition.tag_name().name();
                if !matches!(name, "ColumnDefinition" | "RowDefinition") {
                    continue;
                }
                let width = definition
                    .attribute("Width")
                    .or_else(|| definition.attribute("Height"))
                    .unwrap_or("*");
                tracks.push(track_token(width));
            }
            if tracks.is_empty() {
                return Err(validation_error(
                    source_name,
                    line,
                    format!("<{tag}> declares no tracks"),
                ));
            }
            attributes.insert(key.to_owned(), tracks.join(","));
            Ok(())
        }
        other => {
            warn(warnings, line, other, "property element");
            Ok(())
        }
    }
}

fn track_list(raw: &str) -> String {
    raw.split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(track_token)
        .collect::<Vec<_>>()
        .join(",")
}

fn track_token(raw: &str) -> String {
    let raw = raw.trim();
    if raw.eq_ignore_ascii_case("auto") {
        return "auto".into();
    }
    if let Some(star) = raw.strip_suffix('*') {
        let weight = star.trim();
        if weight.is_empty() {
            return "*".into();
        }
        return format!("{weight}*");
    }
    parse_length(raw).map_or_else(|| "*".into(), |number| format!("{number}"))
}

fn kind_for(tag: &str) -> Option<NodeKind> {
    match tag {
        "Window" | "Page" | "UserControl" | "Application" | "StackPanel" | "WrapPanel"
        | "DockPanel" | "Canvas" => Some(NodeKind::Column),
        "Grid" => Some(NodeKind::Grid),
        "Border" => Some(NodeKind::Card),
        "TextBlock" | "Label" => Some(NodeKind::Text),
        "Button" | "RepeatButton" | "HyperlinkButton" => Some(NodeKind::Button),
        "TextBox" | "PasswordBox" => Some(NodeKind::TextInput),
        "CheckBox" | "RadioButton" | "ToggleButton" => Some(NodeKind::Checkbox),
        "Slider" => Some(NodeKind::Slider),
        "ProgressBar" => Some(NodeKind::Progress),
        "ScrollViewer" => Some(NodeKind::Scroll),
        "Separator" | "Line" => Some(NodeKind::Separator),
        "Image" => Some(NodeKind::Image),
        "ComboBox" => Some(NodeKind::ComboBox),
        "ComboBoxItem" | "ListBoxItem" => Some(NodeKind::Option),
        "TabControl" => Some(NodeKind::Tabs),
        "TabItem" => Some(NodeKind::Tab),
        other => {
            // Fall back to native tag names so mixed documents stay usable.
            let lower = other.to_ascii_lowercase();
            match lower.as_str() {
                "ui" | "row" | "column" | "card" | "text" | "chip" => {
                    crate::xml::kind_by_tag(&lower)
                }
                _ => None,
            }
        }
    }
}

fn parse_length(raw: &str) -> Option<f32> {
    let raw = raw.trim();
    if raw.is_empty() || raw.eq_ignore_ascii_case("auto") || raw.eq_ignore_ascii_case("nan") {
        return None;
    }
    raw.parse::<f32>()
        .ok()
        .filter(|value| value.is_finite() && *value >= 0.0)
}

fn parse_thickness(raw: &str) -> Option<f32> {
    let parts: Vec<f32> = raw.split(',').filter_map(parse_length).collect();
    if parts.is_empty() {
        return None;
    }
    // Approximate the four-sided thickness by its largest side.
    parts.into_iter().fold(None, |acc: Option<f32>, value| {
        Some(acc.map_or(value, |current| current.max(value)))
    })
}

fn binding_path(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let inner = trimmed.strip_prefix("{Binding")?.strip_suffix('}')?;
    let first = inner.split(',').next()?.trim();
    let first = first.strip_prefix("Path=").unwrap_or(first).trim();
    if first.is_empty() {
        return None;
    }
    Some(snake_case(first))
}

fn normalize_binding(raw: &str) -> String {
    binding_path(raw).unwrap_or_else(|| snake_case(raw))
}

fn snake_case(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 4);
    for (index, ch) in raw.chars().enumerate() {
        if ch.is_ascii_uppercase() {
            if index > 0 {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

fn decode_entities(raw: &str) -> String {
    raw.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

fn warn(warnings: &mut Vec<String>, line: usize, name: &str, value: &str) {
    let value: String = value.chars().take(40).collect();
    warnings.push(format!("line {line}: ignored `{name}=\"{value}\"`"));
}

/// Converts a XAML brush to a color the theme understands.
///
/// XAML uses `#AARRGGBB`; the native format is `#RRGGBBAA`.
fn convert_color(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if let Some(hex) = raw.strip_prefix('#') {
        let digits: Vec<char> = hex.chars().collect();
        if !digits.iter().all(char::is_ascii_hexdigit) {
            return None;
        }
        return match digits.len() {
            3 | 4 | 6 => Some(format!("#{hex}")),
            8 => {
                let alpha: String = hex.chars().take(2).collect();
                let rgb: String = hex.chars().skip(2).collect();
                Some(format!("#{rgb}{alpha}"))
            }
            _ => None,
        };
    }
    let named = match raw.to_ascii_lowercase().as_str() {
        "white" => "#FFFFFFFF",
        "black" => "#FF000000",
        "transparent" => "#00000000",
        "gray" | "grey" => "#FF808080",
        "lightgray" | "lightgrey" => "#FFD3D3D3",
        "darkgray" | "darkgrey" => "#FFA9A9A9",
        "red" => "#FFFF0000",
        "green" => "#FF008000",
        "blue" => "#FF0000FF",
        "orange" => "#FFFFA500",
        "cornflowerblue" => "#FF6495ED",
        "whitesmoke" => "#FFF5F5F5",
        "ghostwhite" => "#FFF8F8FF",
        "steelblue" => "#FF4682B4",
        "slategray" => "#FF708090",
        other => match other {
            "accent" | "muted" | "success" | "warning" | "danger" | "text" => {
                return Some(other.to_owned());
            }
            _ => return None,
        },
    };
    convert_color(named)
}

#[cfg(test)]
mod tests {
    use super::*;

    const XAML: &str = r##"
<Window xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"
        xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml"
        Title="Settings" Width="900" Height="640">
  <StackPanel Orientation="Vertical">
    <TextBlock Text="Appearance" FontSize="22" FontWeight="Bold" />
    <Grid ColumnDefinitions="220,*">
      <Border Grid.Column="0" Background="#FF1E1E1E" CornerRadius="18" Padding="18">
        <TextBlock Text="Sidebar" Foreground="Gray" />
      </Border>
      <StackPanel Grid.Column="1">
        <TextBox Text="{Binding UserName}" />
        <CheckBox Content="Enabled" IsChecked="{Binding Enabled}" />
        <Button Content="Save" Click="save" />
      </StackPanel>
    </Grid>
  </StackPanel>
</Window>
"##;

    #[test]
    fn translates_a_settings_page() {
        let document = Document::parse_xaml(XAML).unwrap();
        assert_eq!(document.root.kind, NodeKind::Window);
        assert_eq!(document.root.attr("title"), Some("Settings"));
        assert_eq!(document.root.attr("size"), Some("900x640"));
        let column = &document.root.children[0];
        assert_eq!(column.kind, NodeKind::Column);
        assert_eq!(column.children[0].kind, NodeKind::Text);
        assert_eq!(column.children[0].attr("font_size"), Some("22"));
        assert_eq!(column.children[0].attr("strong"), Some("true"));
        let grid = &column.children[1];
        assert_eq!(grid.kind, NodeKind::Grid);
        assert_eq!(grid.attr("columns"), Some("220,*"));
        let card = &grid.children[0];
        assert_eq!(card.kind, NodeKind::Card);
        assert_eq!(card.attr("col"), Some("0"));
        assert_eq!(card.attr("background"), Some("#1E1E1EFF"));
        assert_eq!(card.attr("rounding"), Some("18"));
        let panel = &grid.children[1];
        assert_eq!(panel.children[0].kind, NodeKind::TextInput);
        assert_eq!(panel.children[0].attr("bind"), Some("user_name"));
        assert_eq!(panel.children[1].attr("bind"), Some("enabled"));
        assert_eq!(panel.children[2].attr("on_click"), Some("save"));
        assert_eq!(panel.children[2].attr("text"), Some("Save"));
    }

    #[test]
    fn reorders_argb_and_accepts_named_colors() {
        assert_eq!(convert_color("#FF1E90FF").as_deref(), Some("#1E90FFFF"));
        assert_eq!(convert_color("#1E90FF").as_deref(), Some("#1E90FF"));
        assert_eq!(convert_color("White").as_deref(), Some("#FFFFFFFF"));
        assert_eq!(convert_color("accent").as_deref(), Some("accent"));
        assert!(convert_color("#GGGGGG").is_none());
    }

    #[test]
    fn rejects_unsupported_elements_with_a_line() {
        let error = Document::parse_xaml(
            "<Window xmlns=\"http://schemas.microsoft.com/winfx/2006/xaml/presentation\">\n<DataGrid />\n</Window>",
        )
        .unwrap_err();
        assert!(error.to_string().contains("unsupported XAML element"));
        assert!(error.to_string().contains("line 2"));
    }

    #[test]
    fn reports_ignored_properties_as_warnings() {
        let document = Document::parse_xaml(
            "<Window xmlns=\"http://schemas.microsoft.com/winfx/2006/xaml/presentation\">\n<Button Content=\"A\" Opacity=\"0.4\" />\n</Window>",
        )
        .unwrap();
        assert_eq!(document.warnings.len(), 1);
        assert!(document.warnings[0].contains("Opacity"));
    }

    #[test]
    fn visibility_binding_becomes_a_conditional() {
        let document = Document::parse_xaml(
            "<Window xmlns=\"http://schemas.microsoft.com/winfx/2006/xaml/presentation\" xmlns:x=\"http://schemas.microsoft.com/winfx/2006/xaml\">\n<TextBlock x:Name=\"hint\" Text=\"Hi\" Visibility=\"{Binding ShowHint}\" />\n</Window>",
        )
        .unwrap();
        let node = &document.root.children[0];
        assert_eq!(node.kind, NodeKind::If);
        assert_eq!(node.attr("when"), Some("show_hint"));
        assert_eq!(node.children[0].kind, NodeKind::Text);
        assert_eq!(node.children[0].attr("id"), Some("hint"));
    }
}
