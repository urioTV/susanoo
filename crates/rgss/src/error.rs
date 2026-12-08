//! Errors of the `rgss` crate.

use std::fmt;
use std::io;

/// Result of an RGSS archive operation.
pub type Result<T> = std::result::Result<T, Error>;

/// Error from reading or extracting an RGSS archive.
///
/// `thiserror` is not a dependency of this crate, so `Display` and
/// [`std::error::Error`] are implemented by hand.
#[derive(Debug)]
pub enum Error {
    /// File system I/O error.
    Io(io::Error),
    /// The file does not start with the `RGSSAD` header.
    NotAnArchive,
    /// The header carries a version this crate does not support.
    UnsupportedVersion(u8),
    /// The file is shorter than the 8-byte header.
    TruncatedHeader {
        /// Number of bytes that could be read.
        available: usize,
    },
    /// The entry table ends in the middle of a field.
    TruncatedIndex {
        /// Position in the file where the data ran out.
        position: u64,
    },
    /// The name length field is outside the allowed range `0..=4096`.
    InvalidNameLength {
        /// The name length that was read (after decryption).
        length: u32,
    },
    /// The archive declares more entries than the crate is willing to accept.
    TooManyEntries {
        /// Upper entry limit.
        limit: usize,
    },
    /// Entry index out of range.
    EntryOutOfBounds {
        /// Requested index.
        index: usize,
        /// Number of available entries.
        count: usize,
    },
    /// The entry's data range extends past the end of the file.
    EntryOutOfRange {
        /// Entry name.
        name: String,
        /// Offset of the entry data.
        offset: u64,
        /// Size of the entry data.
        size: u32,
        /// Actual file size.
        file_len: u64,
    },
    /// The entry name is not safe to write to disk.
    UnsafeName {
        /// The rejected name.
        name: String,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(f, "I/O error: {err}"),
            Self::NotAnArchive => f.write_str("not an RGSS archive (missing RGSSAD header)"),
            Self::UnsupportedVersion(version) => {
                write!(f, "unsupported RGSS archive version: {version}")
            }
            Self::TruncatedHeader { available } => {
                write!(f, "archive header is truncated: {available} of 8 bytes")
            }
            Self::TruncatedIndex { position } => {
                write!(f, "entry table is truncated at position {position}")
            }
            Self::InvalidNameLength { length } => {
                write!(f, "invalid entry name length: {length}")
            }
            Self::TooManyEntries { limit } => {
                write!(f, "archive exceeds the limit of {limit} entries")
            }
            Self::EntryOutOfBounds { index, count } => {
                write!(f, "entry {index} does not exist (available: {count})")
            }
            Self::EntryOutOfRange {
                name,
                offset,
                size,
                file_len,
            } => write!(
                f,
                "data of entry {name} (offset {offset}, size {size}) extends past the file of size {file_len}"
            ),
            Self::UnsafeName { name } => {
                write!(f, "entry name is not safe to write: {name}")
            }
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(err) => Some(err),
            _ => None,
        }
    }
}

impl From<io::Error> for Error {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}
