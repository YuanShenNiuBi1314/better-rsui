use std::collections::BTreeMap;
use std::fmt;

/// A dynamically typed value used by XML bindings.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    /// UTF-8 text.
    Text(String),
    /// A numeric value. Sliders and numeric text bindings use this variant.
    Number(f64),
    /// A boolean value.
    Bool(bool),
    /// An ordered list, consumed by `<For>`.
    List(Vec<Self>),
    /// A record with named fields, consumed by `<For>` item templates.
    Map(BTreeMap<String, Self>),
}

impl Value {
    /// Returns the contained text, or a display representation of another value.
    #[must_use]
    pub fn as_text(&self) -> String {
        match self {
            Self::Text(value) => value.clone(),
            Self::Number(value) => format_number(*value),
            Self::Bool(value) => value.to_string(),
            Self::List(items) => format!("{} items", items.len()),
            Self::Map(map) => map
                .get("name")
                .or_else(|| map.get("title"))
                .map_or_else(String::new, Self::as_text),
        }
    }

    /// Returns a number when this value is numeric.
    #[must_use]
    pub fn as_number(&self) -> Option<f64> {
        match self {
            Self::Number(value) => Some(*value),
            Self::Text(value) => value.parse().ok(),
            Self::Bool(_) | Self::List(_) | Self::Map(_) => None,
        }
    }

    /// Returns a boolean when this value is boolean.
    #[must_use]
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(value) => Some(*value),
            Self::Text(value) => match value.as_str() {
                "true" | "1" | "yes" | "on" => Some(true),
                "false" | "0" | "no" | "off" => Some(false),
                _ => None,
            },
            Self::Number(value) => Some(*value != 0.0),
            Self::List(_) | Self::Map(_) => None,
        }
    }

    /// Returns the list when this value is a list.
    #[must_use]
    pub fn as_list(&self) -> Option<&[Self]> {
        match self {
            Self::List(items) => Some(items),
            _ => None,
        }
    }

    /// Returns the record when this value is a map.
    #[must_use]
    pub fn as_map(&self) -> Option<&BTreeMap<String, Self>> {
        match self {
            Self::Map(map) => Some(map),
            _ => None,
        }
    }

    /// Builds a list value from any iterable of convertible items.
    #[must_use]
    pub fn list<I, T>(items: I) -> Self
    where
        I: IntoIterator<Item = T>,
        T: Into<Self>,
    {
        Self::List(items.into_iter().map(Into::into).collect())
    }

    /// Builds a record value from `(field, value)` pairs.
    #[must_use]
    pub fn map<I, K, V>(fields: I) -> Self
    where
        I: IntoIterator<Item = (K, V)>,
        K: Into<String>,
        V: Into<Self>,
    {
        Self::Map(
            fields
                .into_iter()
                .map(|(key, value)| (key.into(), value.into()))
                .collect(),
        )
    }
}

impl fmt::Display for Value {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.as_text())
    }
}

impl From<&str> for Value {
    fn from(value: &str) -> Self {
        Self::Text(value.to_owned())
    }
}

impl From<String> for Value {
    fn from(value: String) -> Self {
        Self::Text(value)
    }
}

impl From<f64> for Value {
    fn from(value: f64) -> Self {
        Self::Number(value)
    }
}

impl From<f32> for Value {
    fn from(value: f32) -> Self {
        Self::Number(f64::from(value))
    }
}

impl From<i32> for Value {
    fn from(value: i32) -> Self {
        Self::Number(f64::from(value))
    }
}

impl From<u64> for Value {
    #[allow(clippy::cast_precision_loss)] // XML numeric bindings intentionally use f64.
    fn from(value: u64) -> Self {
        Self::Number(value as f64)
    }
}

impl From<bool> for Value {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

/// Reactive application state shared by XML views and Rust event handlers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    values: BTreeMap<String, Value>,
    /// Bumped whenever a value changes. The page cache compares it to know
    /// when a cached snapshot is stale.
    version: u64,
}

impl State {
    /// Creates an empty state store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Monotonic change counter. Incremented by every write.
    #[must_use]
    pub fn version(&self) -> u64 {
        self.version
    }

    /// Inserts or replaces a value.
    pub fn set(&mut self, key: impl Into<String>, value: impl Into<Value>) {
        let key = key.into();
        let value = value.into();
        if self.values.get(&key) != Some(&value) {
            self.version = self.version.wrapping_add(1);
        }
        self.values.insert(key, value);
    }

    /// Inserts a value only when the key is absent.
    pub fn set_if_absent(&mut self, key: impl Into<String>, value: impl Into<Value>) {
        let key = key.into();
        if !self.values.contains_key(&key) {
            self.version = self.version.wrapping_add(1);
            self.values.insert(key, value.into());
        }
    }

    /// Reads the `initial="clicks=0,name=Builder,enabled=false"` attribute form
    /// and fills in every key that has no value yet.
    pub fn apply_initial(&mut self, spec: &str) {
        for pair in spec.split(',') {
            if let Some((key, value)) = pair.split_once('=') {
                let key = key.trim();
                if !key.is_empty() {
                    self.set_if_absent(key, parse_literal(value.trim()));
                }
            }
        }
    }

    /// Applies a declarative action written in XML, returning `false` when the
    /// action is not declarative and should be left to the Rust handler.
    ///
    /// Supported forms:
    /// - `increment:key` or `increment:key=2.5`
    /// - `decrement:key` or `decrement:key=1`
    /// - `toggle:key`
    /// - `set:key=value`
    /// - `reset:key=value` (alias of `set`)
    ///
    /// Whitespace around the verb, key and value is ignored.
    pub fn apply_action(&mut self, action: &str) -> bool {
        let Some((verb, rest)) = action.split_once(':') else {
            return false;
        };
        let verb = verb.trim().to_ascii_lowercase();
        let (key, argument) = match rest.split_once('=') {
            Some((key, argument)) => (key.trim(), Some(argument.trim())),
            None => (rest.trim(), None),
        };
        if key.is_empty() {
            return false;
        }
        match verb.as_str() {
            "increment" | "decrement" => {
                let step = argument
                    .and_then(|value| value.parse::<f64>().ok())
                    .unwrap_or(1.0)
                    .abs();
                let current = self.number_or(key, 0.0);
                let delta = if verb == "increment" { step } else { -step };
                self.set(key, current + delta);
                true
            }
            "toggle" => {
                let current = self.boolean_or(key, false);
                self.set(key, !current);
                true
            }
            "set" | "reset" => {
                let Some(argument) = argument else {
                    return false;
                };
                self.set(key, parse_literal(argument));
                true
            }
            _ => false,
        }
    }

    /// Builder-style insertion.
    #[must_use]
    pub fn with(mut self, key: impl Into<String>, value: impl Into<Value>) -> Self {
        self.set(key, value);
        self
    }

    /// Inserts a list built from any iterable of convertible items.
    pub fn set_list<I, T>(&mut self, key: impl Into<String>, items: I)
    where
        I: IntoIterator<Item = T>,
        T: Into<Value>,
    {
        self.set(key, Value::list(items));
    }

    /// Iterates the entries of a list value, if the key holds one.
    pub fn list(&self, key: &str) -> Option<&[Value]> {
        self.get(key).and_then(Value::as_list)
    }

    /// Number of entries in a list value; `0` for other types.
    #[must_use]
    pub fn len_of(&self, key: &str) -> usize {
        self.list(key).map_or(0, <[Value]>::len)
    }

    /// Writes `key` and returns the previous value, used to build scoped
    /// `<For>` bindings that are restored after each row.
    pub fn swap_value(&mut self, key: &str, value: Option<Value>) -> Option<Value> {
        self.version = self.version.wrapping_add(1);
        match value {
            Some(value) => self.values.insert(key.to_owned(), value),
            None => self.values.remove(key),
        }
    }

    /// Removes a value, returning it when present.
    pub fn take(&mut self, key: &str) -> Option<Value> {
        self.version = self.version.wrapping_add(1);
        self.values.remove(key)
    }

    /// Gets a value by key.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.values.get(key)
    }

    /// Gets text by key.
    #[must_use]
    pub fn text(&self, key: &str) -> Option<String> {
        self.get(key).map(Value::as_text)
    }

    /// Gets a number by key.
    #[must_use]
    pub fn number(&self, key: &str) -> Option<f64> {
        self.get(key).and_then(Value::as_number)
    }

    /// Gets a number, returning `default` when absent or non-numeric.
    #[must_use]
    pub fn number_or(&self, key: &str, default: f64) -> f64 {
        self.number(key).unwrap_or(default)
    }

    /// Gets a boolean by key.
    #[must_use]
    pub fn boolean(&self, key: &str) -> Option<bool> {
        self.get(key).and_then(Value::as_bool)
    }

    /// Gets a boolean, returning `default` when absent.
    #[must_use]
    pub fn boolean_or(&self, key: &str, default: bool) -> bool {
        self.boolean(key).unwrap_or(default)
    }

    /// Iterates over all values in deterministic key order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Value)> {
        self.values.iter().map(|(key, value)| (key.as_str(), value))
    }

    /// Replaces `{{ key }}` placeholders with current state values.
    #[must_use]
    pub fn interpolate(&self, template: &str) -> String {
        // Most labels carry no placeholder at all. Returning a straight copy
        // skips the scanner and is a single `memcpy` instead of a per-character
        // push loop.
        if !template.contains("{{") {
            return template.to_owned();
        }
        let mut output = String::with_capacity(template.len());
        let mut remaining = template;
        while let Some(start) = remaining.find("{{") {
            output.push_str(&remaining[..start]);
            let after_start = &remaining[start + 2..];
            if let Some(end) = after_start.find("}}") {
                let key = after_start[..end].trim();
                if let Some(value) = self.get(key) {
                    output.push_str(&value.as_text());
                } else {
                    output.push_str(&remaining[start..start + end + 4]);
                }
                remaining = &after_start[end + 2..];
            } else {
                output.push_str(&remaining[start..]);
                return output;
            }
        }
        output.push_str(remaining);
        output
    }

    /// Like [`Self::interpolate`], but borrows `template` when it has no
    /// placeholder, so attribute values such as `color="muted"` cost no
    /// allocation per frame.
    #[must_use]
    pub fn expand_cow<'a>(&'a self, template: &'a str) -> std::borrow::Cow<'a, str> {
        if template.contains("{{") {
            std::borrow::Cow::Owned(self.interpolate(template))
        } else {
            std::borrow::Cow::Borrowed(template)
        }
    }

    /// Resolves a literal number, a state key, or a single `{{ key }}` expression.
    #[must_use]
    pub fn resolve_number(&self, expression: &str) -> Option<f64> {
        let expression = expression.trim();
        expression.parse().ok().or_else(|| {
            let key = binding_key(expression).unwrap_or(expression);
            self.number(key)
        })
    }

    /// Resolves a literal boolean, a state key, or a single `{{ key }}` expression.
    #[must_use]
    pub fn resolve_bool(&self, expression: &str) -> Option<bool> {
        let expression = expression.trim();
        if let Some(key) = binding_key(expression) {
            self.boolean(key)
        } else {
            Value::Text(expression.to_owned())
                .as_bool()
                .or_else(|| self.boolean(expression))
        }
    }
}

/// An interaction emitted by an XML widget.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    /// Value of the event attribute, such as `on_click="save"`.
    pub action: String,
    /// Event payload.
    pub kind: EventKind,
}

impl Event {
    /// Creates a click event.
    #[must_use]
    pub fn click(action: impl Into<String>) -> Self {
        Self {
            action: action.into(),
            kind: EventKind::Click,
        }
    }

    /// Creates a value-change event.
    #[must_use]
    pub fn changed(action: impl Into<String>, key: impl Into<String>, value: Value) -> Self {
        Self {
            action: action.into(),
            kind: EventKind::Changed {
                key: key.into(),
                value,
            },
        }
    }
}

/// Payload associated with an [`Event`].
#[derive(Clone, Debug, PartialEq)]
pub enum EventKind {
    /// A button was activated.
    Click,
    /// A bound widget changed.
    Changed {
        /// Key from the widget's `bind` attribute.
        key: String,
        /// New value, already written to [`State`].
        value: Value,
    },
}

fn binding_key(expression: &str) -> Option<&str> {
    expression
        .strip_prefix("{{")
        .and_then(|value| value.strip_suffix("}}"))
        .map(str::trim)
}

fn parse_literal(input: &str) -> Value {
    match input {
        "true" => Value::Bool(true),
        "false" => Value::Bool(false),
        _ => match input.parse::<f64>() {
            Ok(number) => Value::Number(number),
            Err(_) => Value::Text(input.to_owned()),
        },
    }
}

fn format_number(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{value:.0}")
    } else {
        value.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interpolation_preserves_unknown_keys() {
        let state = State::new()
            .with("name", "Ada")
            .with("count", 3)
            .with("enabled", true);
        assert_eq!(
            state.interpolate("{{name}}: {{count}}/{{missing}} {{enabled}}"),
            "Ada: 3/{{missing}} true"
        );
    }

    #[test]
    fn resolves_literals_and_bindings() {
        let state = State::new().with("volume", 42.5).with("ready", true);
        assert_eq!(state.resolve_number("{{ volume }}"), Some(42.5));
        assert_eq!(state.resolve_number("volume"), Some(42.5));
        assert_eq!(state.resolve_number("7"), Some(7.0));
        assert_eq!(state.resolve_bool("{{ready}}"), Some(true));
        assert_eq!(state.resolve_bool("ready"), Some(true));
        assert_eq!(state.resolve_bool("off"), Some(false));
    }

    #[test]
    fn malformed_interpolation_is_lossless() {
        let state = State::new().with("name", "Ada");
        assert_eq!(state.interpolate("hello {{name"), "hello {{name");
    }

    #[test]
    fn declarative_actions_update_state() {
        let mut state = State::new().with("clicks", 2).with("enabled", false);
        assert!(state.apply_action("increment:clicks"));
        assert_eq!(state.number("clicks"), Some(3.0));
        assert!(state.apply_action("increment: clicks = 2.5"));
        assert_eq!(state.number("clicks"), Some(5.5));
        assert!(state.apply_action("decrement:clicks=1.5"));
        assert_eq!(state.number("clicks"), Some(4.0));
        assert!(state.apply_action("toggle:enabled"));
        assert_eq!(state.boolean("enabled"), Some(true));
        assert!(state.apply_action("set:status=ready"));
        assert_eq!(state.text("status").as_deref(), Some("ready"));
        assert!(state.apply_action("reset:enabled=false"));
        assert_eq!(state.boolean("enabled"), Some(false));
        assert!(state.apply_action("set:limit=12"));
        assert_eq!(state.number("limit"), Some(12.0));
    }

    #[test]
    fn unknown_actions_fall_through_to_rust() {
        let mut state = State::new();
        assert!(!state.apply_action("increment"));
        assert!(!state.apply_action("simulate"));
        assert!(!state.apply_action("increment:"));
        assert!(!state.apply_action("set:status"));
        assert_eq!(state.number("increment"), None);
    }
}
