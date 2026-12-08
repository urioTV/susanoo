//! The error type returned by the parser.

use std::error::Error as StdError;
use std::fmt;

/// Error from reading or parsing a Marshal 4.8 stream.
///
/// The variants are deliberately narrow: each describes a specific format
/// violation, so the caller can tell corrupted data from data that exceeds the
/// safety limits.
#[derive(Debug)]
pub enum Error {
    /// I/O error — for example a missing file or missing permissions.
    Io(std::io::Error),
    /// The input is larger than [`MAX_INPUT_SIZE`](crate::MAX_INPUT_SIZE).
    InputTooLarge {
        /// Actual size of the data in bytes.
        size: u64,
        /// The limit in force, in bytes.
        limit: usize,
    },
    /// Invalid header — the parser only supports version 4.8.
    BadHeader {
        /// The major version byte that was read.
        major: u8,
        /// The minor version byte that was read.
        minor: u8,
    },
    /// The stream ends earlier than the format requires.
    UnexpectedEof {
        /// Position in the data where the bytes ran out.
        offset: usize,
        /// Number of bytes that were missing.
        needed: usize,
    },
    /// A type byte the parser does not support.
    UnknownType {
        /// The type byte.
        tag: u8,
        /// Position of the type byte in the data.
        offset: usize,
    },
    /// A negative length or a negative element count.
    NegativeLength {
        /// Position where the counter was read.
        offset: usize,
    },
    /// An element count larger than the number of remaining bytes — the data
    /// claims more content than it actually holds.
    LengthExceedsInput {
        /// Position where the counter was read.
        offset: usize,
        /// The declared length.
        length: u64,
    },
    /// The nesting depth limit was exceeded
    /// ([`MAX_DEPTH`](crate::MAX_DEPTH)).
    DepthLimit {
        /// The limit in force.
        limit: usize,
    },
    /// The limit on the number of values read was exceeded
    /// ([`MAX_NODES`](crate::MAX_NODES)).
    NodeLimit {
        /// The limit in force.
        limit: usize,
    },
    /// A reference to a non-existent entry in the symbol table.
    BadSymbolIndex {
        /// The index the stream referred to.
        index: i64,
    },
    /// A reference to a non-existent entry in the object table.
    BadObjectIndex {
        /// The index the stream referred to.
        index: i64,
    },
    /// Invalid floating-point representation.
    InvalidFloat(String),
    /// The integer value does not fit in `i64`.
    IntegerOutOfRange,
    /// Another format violation; the payload describes what was expected.
    Malformed(&'static str),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(err) => write!(f, "I/O error: {err}"),
            Error::InputTooLarge { size, limit } => {
                write!(f, "data is {size} B, but the limit is {limit} B")
            }
            Error::BadHeader { major, minor } => write!(
                f,
                "unsupported Marshal version {major}.{minor} (expected 4.8)"
            ),
            Error::UnexpectedEof { offset, needed } => write!(
                f,
                "unexpected end of data at position {offset}: {needed} B missing"
            ),
            Error::UnknownType { tag, offset } => write!(
                f,
                "unknown type byte 0x{tag:02x} ('{}') at position {offset}",
                char::from(*tag)
            ),
            Error::NegativeLength { offset } => {
                write!(f, "negative length at position {offset}")
            }
            Error::LengthExceedsInput { offset, length } => write!(
                f,
                "declared length {length} at position {offset} exceeds the remaining data"
            ),
            Error::DepthLimit { limit } => {
                write!(f, "nesting depth limit exceeded ({limit})")
            }
            Error::NodeLimit { limit } => {
                write!(f, "value count limit exceeded ({limit})")
            }
            Error::BadSymbolIndex { index } => {
                write!(f, "reference to a non-existent symbol at index {index}")
            }
            Error::BadObjectIndex { index } => {
                write!(f, "reference to a non-existent object at index {index}")
            }
            Error::InvalidFloat(text) => {
                write!(f, "invalid floating-point number: {text:?}")
            }
            Error::IntegerOutOfRange => {
                write!(f, "integer value out of i64 range")
            }
            Error::Malformed(what) => write!(f, "malformed data: {what}"),
        }
    }
}

impl StdError for Error {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        match self {
            Error::Io(err) => Some(err),
            _ => None,
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(err: std::io::Error) -> Self {
        Error::Io(err)
    }
}
