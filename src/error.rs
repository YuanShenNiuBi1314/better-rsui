use std::path::PathBuf;

/// Errors produced while loading, validating or launching a UI.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// XML could not be parsed.
    #[error("XML error in {source_name} at line {line}, column {column}: {message}")]
    Xml {
        /// Display name of the source document.
        source_name: String,
        /// One-based line number.
        line: usize,
        /// One-based column number.
        column: usize,
        /// Parser diagnostic.
        message: String,
    },

    /// The XML syntax is valid but the UI document is not.
    #[error("UI validation error in {source_name} at line {line}: {message}")]
    Validation {
        /// Display name of the source document.
        source_name: String,
        /// One-based line number.
        line: usize,
        /// Validation diagnostic.
        message: String,
    },

    /// A file operation failed.
    #[error("could not read {path}: {source}")]
    Io {
        /// File that could not be read.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: std::io::Error,
    },

    /// A numeric attribute or state value is invalid.
    #[error("invalid number `{value}` for {context}")]
    InvalidNumber {
        /// Original value.
        value: String,
        /// Attribute or field being read.
        context: String,
    },

    /// The native window could not be launched.
    #[error("native launch failed: {0}")]
    Launch(String),
}

/// Convenient result alias for this crate.
pub type Result<T, E = Error> = std::result::Result<T, E>;
