//! Raw path bytes on every target the engine runs on.
//!
//! Unix (Android, the Linux harness) keeps arbitrary bytes; WASI paths are
//! UTF-8 by specification, so a name that is not valid UTF-8 cannot exist
//! there and is reported as such.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

/// The bytes of an OS string.
#[cfg(unix)]
pub fn bytes(value: &OsStr) -> &[u8] {
    use std::os::unix::ffi::OsStrExt;
    value.as_bytes()
}

#[cfg(not(unix))]
pub fn bytes(value: &OsStr) -> &[u8] {
    value.to_str().map_or(&[], str::as_bytes)
}

/// An OS string from raw bytes. On WASI invalid UTF-8 is replaced, which
/// names no existing file.
#[cfg(unix)]
pub fn from_bytes(bytes: &[u8]) -> OsString {
    use std::os::unix::ffi::OsStrExt;
    OsStr::from_bytes(bytes).to_owned()
}

#[cfg(not(unix))]
pub fn from_bytes(bytes: &[u8]) -> OsString {
    OsString::from(String::from_utf8_lossy(bytes).into_owned())
}

/// A path from raw bytes.
pub fn path(bytes: &[u8]) -> PathBuf {
    PathBuf::from(from_bytes(bytes))
}

/// The bytes of a path.
pub fn path_bytes(path: &Path) -> &[u8] {
    bytes(path.as_os_str())
}
