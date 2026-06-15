//! Error types shared across the crate.

use std::fmt;

/// All errors the tool can surface to the user.
#[derive(Debug)]
pub enum Error {
    /// Wraps any underlying I/O failure (filesystem, stdin/stdout, ...).
    Io(std::io::Error),
    /// The user invoked the tool incorrectly. Carries a help-style message.
    Usage(String),
    /// A requested entry / path does not exist.
    NotFound(String),
    /// A stored clipboard entry could not be decoded.
    Corrupt(String),
}

/// Convenience alias used throughout the crate.
pub type Result<T> = std::result::Result<T, Error>;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "{e}"),
            Error::Usage(m) => write!(f, "{m}"),
            Error::NotFound(m) => write!(f, "{m}"),
            Error::Corrupt(m) => write!(f, "corrupt clipboard entry: {m}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}
