//! A parser for the Ruby Marshal 4.8 format — the format RPG Maker XP/VX/Ace
//! uses to store `Data/*.rxdata` and `Data/*.rvdata` files.
//!
//! This lets the crate read `Data/System.rxdata` and pull the game title
//! (`@game_title`) and the engine version id (`@version_id`) out of it without
//! running Ruby.
//!
//! # Scope
//!
//! The whole Marshal 4.8 type vocabulary is supported, except for constructs
//! that have no counterpart in [`Value`] anyway — those are mapped to
//! [`Value::Object`] (details in the [`parse`] documentation).
//!
//! # Safety
//!
//! Input is treated as untrusted: the parser never panics on any input, it
//! honours hard limits on size ([`MAX_INPUT_SIZE`]), nesting depth
//! ([`MAX_DEPTH`]) and value count ([`MAX_NODES`]), and every element counter is
//! checked against the number of remaining bytes before anything is allocated.
//!
//! # Example
//!
//! ```
//! # use std::path::Path;
//! // Bytes produced by `Marshal.dump` for:
//! //   o = Object.new; o.instance_variable_set(:@game_title, "Gra")
//! let bytes = b"\x04\x08o:\x06O\x06:\x10@game_titleI\"\x08Gra\x06:\x06ET";
//! let value = rmarshal::parse(bytes).expect("valid Marshal data");
//! assert_eq!(value.class_name(), Some("O"));
//! assert_eq!(
//!     value.ivar("@game_title").and_then(rmarshal::Value::as_str),
//!     Some("Gra")
//! );
//! assert_eq!(rmarshal::game_title(bytes).expect("valid data"), Some("Gra".to_string()));
//! ```

#![deny(missing_docs)]

mod error;
mod reader;
mod value;

#[cfg(test)]
mod tests;

pub use error::Error;
pub use value::Value;

use std::path::Path;

/// Crate name — a helper diagnostic constant.
pub const CRATE_NAME: &str = "rmarshal";

/// Maximum input size: 64 MiB.
///
/// The limit guards against parsing a huge or crafted file.
pub const MAX_INPUT_SIZE: usize = 64 * 1024 * 1024;

/// Maximum nesting depth of a value.
///
/// The limit keeps the call stack from overflowing on data deliberately shaped
/// as deep recursion.
pub const MAX_DEPTH: usize = 128;

/// Maximum number of values read in a single stream.
///
/// The limit bounds the memory taken by the symbol and object tables (needed
/// to resolve `';'` and `'@'` references).
pub const MAX_NODES: usize = 1 << 20;

/// Parses data in the Marshal 4.8 format.
///
/// The function expects the full file contents: the `0x04 0x08` header and one
/// value. Bytes after that value are ignored.
///
/// # Mapping Marshal types to [`Value`]
///
/// | byte | Ruby type | result |
/// |------|----------|-------|
/// | `'0'` | `nil` | [`Value::Nil`] |
/// | `'T'`, `'F'` | `true`, `false` | [`Value::Bool`] |
/// | `'i'` | `Fixnum` | [`Value::Integer`] |
/// | `'l'` | `Bignum` | [`Value::Integer`] (error if it does not fit in `i64`) |
/// | `'f'` | `Float` | [`Value::Float`] |
/// | `':'`, `';'` | `Symbol`, symbol reference | [`Value::Symbol`] |
/// | `'"'` | `String` | [`Value::String`] |
/// | `'['` | `Array` | [`Value::Array`] |
/// | `'{'`, `'}'` | `Hash`, `Hash` with a default value | [`Value::Hash`] |
/// | `'o'` | object | [`Value::Object`] |
/// | `'S'` | `Struct` | [`Value::Object`] (fields as `ivars` without the `@`) |
/// | `'U'` | `marshal_dump` | [`Value::Object`] with a `data` ivar |
/// | `'u'` | `_dump` | [`Value::Object`] with a `_dump` ivar (text) |
/// | `'d'` | `T_DATA` | [`Value::Object`] with a `data` ivar |
/// | `'/'` | `Regexp` | [`Value::Object`] of class `Regexp` (`source`, `options`) |
/// | `'c'` | `Class` | [`Value::Object`] of class `Class` with a `name` ivar |
/// | `'m'`, `'M'` | `Module` | [`Value::Object`] of class `Module` with a `name` ivar |
/// | `'C'` | `UClass` | inner value; the object's class is replaced |
/// | `'e'` | `extend` | inner value (the module name is skipped) |
/// | `'I'` | object with ivars | ivars appended to [`Value::Object`] |
/// | `'@'` | object reference | a copy of a previously read value |
///
/// # Limitations imposed by [`Value`]
///
/// * Ivars from an `'I'` wrapper are kept only for [`Value::Object`]; for
///   strings (for example the `:E` encoding ivar) and other types they are
///   dropped, because [`Value`] has nowhere to store them.
/// * A hash default value (`'}'`) is read but discarded.
/// * String bytes that are not valid UTF-8 are replaced with `U+FFFD`
///   (RPG Maker XP/VX can store text in the system code page).
/// * Cycles (an `'@'` reference to an object that has not been fully read yet)
///   are not supported — [`Value`] is a tree, so the reference returns the
///   value registered at that moment.
///
/// # Errors
///
/// Returns [`Error`] when the data is truncated, does not match the format,
/// contains an unsupported type byte, or exceeds [`MAX_INPUT_SIZE`],
/// [`MAX_DEPTH`] or [`MAX_NODES`].
pub fn parse(bytes: &[u8]) -> Result<Value, Error> {
    if bytes.len() > MAX_INPUT_SIZE {
        return Err(Error::InputTooLarge {
            size: u64::try_from(bytes.len()).unwrap_or(u64::MAX),
            limit: MAX_INPUT_SIZE,
        });
    }
    let [major, minor, ..] = *bytes else {
        return Err(Error::UnexpectedEof {
            offset: bytes.len(),
            needed: 2,
        });
    };
    if major != 4 || minor != 8 {
        return Err(Error::BadHeader { major, minor });
    }
    reader::Reader::new(bytes).read()
}

/// Reads and parses a file in the Marshal 4.8 format.
///
/// The file size is checked before the contents are loaded, so a file larger
/// than [`MAX_INPUT_SIZE`] is never pulled into memory.
///
/// # Errors
///
/// Returns [`Error::Io`] for file problems, and the same errors as [`parse`]
/// for content problems.
pub fn read_file(path: &Path) -> Result<Value, Error> {
    let size = std::fs::metadata(path)?.len();
    if size > u64::try_from(MAX_INPUT_SIZE).unwrap_or(u64::MAX) {
        return Err(Error::InputTooLarge {
            size,
            limit: MAX_INPUT_SIZE,
        });
    }
    let bytes = std::fs::read(path)?;
    parse(&bytes)
}

/// Returns the game title stored in `Data/System.rxdata` / `Data/System.rvdata`.
///
/// The function parses the data and reads the `@game_title` instance variable
/// from the top-level object. Returns `Ok(None)` when the data is valid but
/// contains no title (no object, no ivar, or the ivar is not text).
///
/// # Example
///
/// ```
/// let bytes = b"\x04\x08o:\x06S\x06:\x10@game_titleI\"\x08Gra\x06:\x06ET";
/// assert_eq!(rmarshal::game_title(bytes).unwrap(), Some("Gra".to_string()));
/// // Valid data, but without a title:
/// assert_eq!(rmarshal::game_title(b"\x04\x08i\x00").unwrap(), None);
/// ```
pub fn game_title(bytes: &[u8]) -> Result<Option<String>, Error> {
    let value = parse(bytes)?;
    Ok(value
        .ivar("@game_title")
        .and_then(Value::as_str)
        .map(str::to_owned))
}
