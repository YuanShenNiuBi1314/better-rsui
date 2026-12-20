//! Theme token resolution for XAML compatibility.
//!
//! WPF / WinUI markup references brushes through expressions such as
//! `{ThemeResource AccentBrush}`, `{StaticResource PrimaryBrush}` or
//! `{DynamicResource TextBrush}`. The native dialect names palette colours
//! directly (`accent`, `muted`, `text`, …). This module expands those
//! expressions into native token names or literal colours, using two sources:
//!
//! * well-known built-in brush names (see [`builtin_token`]);
//! * custom tokens declared inline as `<Token name="brand" value="#FF6495ED"/>`
//!   inside a `<Styles>` block.
//!
//! Resolution runs once, after parsing and before stylesheet merging, so every
//! attribute and text node carries a concrete value the renderer understands.

use crate::xml::Node;
use std::collections::BTreeMap;

/// Maps a well-known WPF/WinUI brush or colour name to the native palette token.
///
/// The trailing `Brush` / `Color` suffix is stripped before matching, so
/// `AccentBrush`, `AccentColor` and `accent` all resolve to `accent`.
#[must_use]
pub(crate) fn builtin_token(name: &str) -> Option<&'static str> {
    let trimmed = name.trim();
    let canonical = trimmed
        .trim_end_matches("Brush")
        .trim_end_matches("Color")
        .to_ascii_lowercase();
    Some(match canonical.as_str() {
        "accent" | "systemaccent" | "accentcolor" => "accent",
        "accent2" | "success" | "systemaccent2" => "accent2",
        "text" | "controltext" | "textprimary" | "foreground" | "primarytext" => "text",
        "muted" | "subtle" | "gray" | "grey" | "secondarytext" | "description" => "muted",
        "danger" | "error" | "warning" | "critical" => "danger",
        "surface" | "page" | "background" | "controlbackground" | "panel" => "surface",
        _ => return None,
    })
}

/// Splits a `{Kind Name}` expression into `(kind, name)`, if well formed.
fn resource_name(raw: &str) -> Option<(&str, &str)> {
    let inner = raw.trim().strip_prefix('{')?.strip_suffix('}')?;
    let mut parts = inner.splitn(2, ' ');
    let kind = parts.next()?.trim();
    let name = parts.next()?.trim();
    if kind.is_empty() || name.is_empty() {
        return None;
    }
    Some((kind, name))
}

/// Resolves a single token expression against custom tokens, then built-ins.
fn resolve_one(name: &str, custom: &BTreeMap<String, String>) -> Option<String> {
    if let Some(value) = custom.get(&name.to_ascii_lowercase()) {
        return Some(value.clone());
    }
    builtin_token(name).map(str::to_owned)
}

/// Resolves one attribute value: a whole-value token (`Background="{ThemeResource
/// AccentBrush}"`) or tokens embedded in a larger string.
///
/// Unknown expressions are left untouched (the renderer/warning path keeps
/// ownership of diagnostics for unsupported brushes).
#[must_use]
pub(crate) fn resolve_value(value: &str, custom: &BTreeMap<String, String>) -> String {
    if !value.contains('{') {
        return value.to_owned();
    }
    // The whole value is one resource reference: keep the native token name.
    if let Some((_, name)) = resource_name(value) {
        if let Some(resolved) = resolve_one(name, custom) {
            return resolved;
        }
        return value.to_owned();
    }
    // Otherwise substitute every `{...}` occurrence inline.
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let Some(end) = rest[start..].find('}') else {
            out.push_str(&rest[start..]);
            rest = "";
            break;
        };
        let expression = &rest[start..start + end + 1];
        if let Some((_, name)) = resource_name(expression) {
            if let Some(resolved) = resolve_one(name, custom) {
                out.push_str(&resolved);
            } else {
                out.push_str(expression);
            }
        } else {
            out.push_str(expression);
        }
        rest = &rest[start + end + 1..];
    }
    out.push_str(rest);
    out
}

/// Walks the node tree, expanding token expressions in attributes and text.
pub(crate) fn resolve_tree(node: &mut Node, custom: &BTreeMap<String, String>) {
    for value in node.attributes.values_mut() {
        *value = resolve_value(value, custom);
    }
    node.text = resolve_value(&node.text, custom);
    for child in &mut node.children {
        resolve_tree(child, custom);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_brush_names_map_to_native_tokens() {
        assert_eq!(builtin_token("AccentBrush"), Some("accent"));
        assert_eq!(builtin_token("TextColor"), Some("text"));
        assert_eq!(builtin_token("MutedBrush"), Some("muted"));
        assert_eq!(builtin_token("DangerBrush"), Some("danger"));
        assert_eq!(builtin_token("NotAToken"), None);
    }

    #[test]
    fn whole_value_and_inline_tokens_resolve() {
        let custom = BTreeMap::from([("brand".to_owned(), "#FF6495ED".to_owned())]);
        assert_eq!(
            resolve_value("{ThemeResource AccentBrush}", &custom),
            "accent"
        );
        assert_eq!(
            resolve_value("{StaticResource Brand}", &custom),
            "#FF6495ED"
        );
        assert_eq!(
            resolve_value("linear {ThemeResource muted} edge", &custom),
            "linear muted edge"
        );
        // Unknown expressions are preserved.
        assert_eq!(
            resolve_value("{DynamicResource MissingBrush}", &custom),
            "{DynamicResource MissingBrush}"
        );
    }
}
