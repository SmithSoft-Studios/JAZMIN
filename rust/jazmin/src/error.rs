//! The errors of the library. Only the kind is part of the contract, never the wording.

use std::fmt;

/// What went wrong.
#[derive(Debug)]
pub enum Error {
    /// The file is damaged or is not a JAZMIN file.
    Format(String),
    /// No key, the wrong key or the wrong kind of key.
    Key(String),
    /// The key is an online key, which opens the file only with an unlock token from the owner's key service
    /// (spec 7.7).
    UnlockRequired(String),
    /// The key has expired, or the clock is behind the time the file was written (spec 7.7).
    AccessExpired(String),
    /// The embedded file is behind a lock that this reader has not opened (spec 6.8.1): see `Reader::unlock`.
    FileLocked(String),
    /// The request is wrong: an unknown column, table or operator, a row number out of range.
    Validation(String),
    /// The request is right, but this version of the library does not do it yet: a file shared with access keys.
    Unsupported(String),
    /// The file could not be read from where it is stored.
    Io(std::io::Error),
}

impl Error {
    /// The kind of the error, as the conformance suite names it (`spec/conformance/README.md`).
    pub fn kind(&self) -> &'static str {
        match self {
            Error::Format(_) => "format",
            Error::Key(_) => "key",
            Error::UnlockRequired(_) => "unlock-required",
            Error::AccessExpired(_) => "access-expired",
            Error::FileLocked(_) => "file-locked",
            Error::Validation(_) => "validation",
            Error::Unsupported(_) => "unsupported",
            Error::Io(_) => "io",
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Format(m)
            | Error::Key(m)
            | Error::UnlockRequired(m)
            | Error::AccessExpired(m)
            | Error::FileLocked(m)
            | Error::Validation(m)
            | Error::Unsupported(m) => f.write_str(m),
            Error::Io(e) => write!(f, "The file could not be read: {e}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

/// The result of every operation of the library.
pub type Result<T> = std::result::Result<T, Error>;

/// A format error, from a message.
pub(crate) fn bad(message: impl Into<String>) -> Error {
    Error::Format(message.into())
}
