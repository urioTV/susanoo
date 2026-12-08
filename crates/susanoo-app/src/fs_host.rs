//! Paths and the working directory for the engine (the old host ABI).
//!
//! The engine's C++ used the vendored `ghc/filesystem.hpp` for five things:
//! whether a path names a file, the working directory, switching into it,
//! lexically normalising a path, and the folder the executable sits in. They
//! live here, on `std::path` and `std::env`.
//!
//! Normalising is lexical: `.` and `..` are resolved without asking the
//! filesystem, exactly as the standard's `lexically_normal` does on POSIX,
//! and `\` becomes `/` afterwards because some games write Windows paths.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::{Component, Path, PathBuf};

/// A string handed to the engine, freed through [`free_string`].
fn into_c(text: String) -> *mut c_char {
    CString::new(text)
        .map(CString::into_raw)
        .unwrap_or(std::ptr::null_mut())
}

/// # Safety
/// `text` comes from [`into_c`] and is freed once.
unsafe extern "C" fn free_string(_user: *mut c_void, text: *mut c_char) {
    if !text.is_null() {
        // SAFETY: the caller promises a string from into_c.
        drop(unsafe { CString::from_raw(text) });
    }
}

/// # Safety
/// `path` is a NUL-terminated string for the duration of the call.
unsafe fn str_of<'a>(path: *const c_char) -> Option<&'a str> {
    if path.is_null() {
        return None;
    }
    // SAFETY: the caller promises a NUL-terminated string.
    unsafe { CStr::from_ptr(path) }.to_str().ok()
}

/// # Safety
/// `path` is a NUL-terminated string for the duration of the call.
unsafe extern "C" fn file_exists(_user: *mut c_void, path: *const c_char) -> c_int {
    let Some(path) = (unsafe { str_of(path) }) else {
        return 0;
    };
    match std::fs::metadata(path) {
        // A directory is not a file, and neither is a broken symlink.
        Ok(meta) => c_int::from(!meta.is_dir()),
        Err(_) => 0,
    }
}

/// # Safety
/// `path` is a NUL-terminated string for the duration of the call.
unsafe extern "C" fn set_current_directory(_user: *mut c_void, path: *const c_char) -> c_int {
    let Some(path) = (unsafe { str_of(path) }) else {
        return 0;
    };
    if std::env::set_current_dir(path).is_err() {
        return 0;
    }
    // The engine must know it landed where it asked: compare the two
    // directories as files, as the C++ library's `equivalent` did.
    let landed = std::env::current_dir().and_then(std::fs::canonicalize);
    let wanted = std::fs::canonicalize(path);
    c_int::from(matches!((landed, wanted), (Ok(a), Ok(b)) if a == b))
}

unsafe extern "C" fn current_directory(_user: *mut c_void) -> *mut c_char {
    match std::env::current_dir() {
        Ok(dir) => into_c(dir.to_string_lossy().into_owned()),
        Err(_) => std::ptr::null_mut(),
    }
}

/// Resolves `.` and `..` without touching the filesystem, keeping a root and
/// a trailing separator, as `std::filesystem::path::lexically_normal` does.
fn lexical_normal(path: &Path) -> PathBuf {
    let trailing = path
        .to_string_lossy()
        .chars()
        .last()
        .is_some_and(|last| last == '/' || last == '.');
    let mut out: Vec<Component> = Vec::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                // `..` above a root stays at the root; anywhere else it
                // removes the name before it when there is one.
                match out.last() {
                    Some(Component::Normal(_)) => {
                        out.pop();
                    }
                    Some(Component::RootDir) | Some(Component::Prefix(_)) => {}
                    _ => out.push(component),
                }
            }
            other => out.push(other),
        }
    }
    let mut joined = PathBuf::new();
    for component in out {
        joined.push(component.as_os_str());
    }
    if trailing && !joined.as_os_str().is_empty() {
        joined.push("");
    }
    joined
}

/// # Safety
/// `path` is a NUL-terminated string for the duration of the call.
unsafe extern "C" fn normalize_path(
    _user: *mut c_void,
    path: *const c_char,
    _preferred: c_int,
    absolute: c_int,
) -> *mut c_char {
    let Some(path) = (unsafe { str_of(path) }) else {
        return std::ptr::null_mut();
    };
    match normalized(path, absolute != 0) {
        Some(text) => into_c(text),
        None => std::ptr::null_mut(),
    }
}

/// `normalizePath` for the host's own lookups (audio resolves a name before it
/// asks the path cache which files the name can mean, as the engine's
/// `FileSystem::normalize` did).
pub(crate) fn normalized(path: &str, absolute: bool) -> Option<String> {
    let mut path = PathBuf::from(path);
    if !path.is_absolute() && absolute {
        path = std::env::current_dir().ok()?.join(path);
    }
    let text = lexical_normal(&path).to_string_lossy().into_owned();
    // Games and the engine's own settings mix both separators.
    Some(text.replace('\\', "/"))
}

unsafe extern "C" fn game_root(_user: *mut c_void) -> *mut c_char {
    let Ok(exe) = std::fs::read_link("/proc/self/exe") else {
        return into_c("./".to_string());
    };
    match exe.parent() {
        Some(dir) => into_c(format!("{}/", dir.to_string_lossy())),
        None => into_c("./".to_string()),
    }
}

/// The engine's view of this table.
pub const HOST_FS: HostFs = HostFs {
    file_exists,
    set_current_directory,
    current_directory,
    normalize_path,
    game_root,
    free_string,
    user: std::ptr::null_mut(),
};

pub use abi::HostFs;

mod abi {
    use std::ffi::{c_char, c_int, c_void};

    /// The C layout of `MkxpzHostFs` in the old host ABI.
    #[repr(C)]
    pub struct HostFs {
        pub file_exists: unsafe extern "C" fn(*mut c_void, *const c_char) -> c_int,
        pub set_current_directory: unsafe extern "C" fn(*mut c_void, *const c_char) -> c_int,
        pub current_directory: unsafe extern "C" fn(*mut c_void) -> *mut c_char,
        pub normalize_path:
            unsafe extern "C" fn(*mut c_void, *const c_char, c_int, c_int) -> *mut c_char,
        pub game_root: unsafe extern "C" fn(*mut c_void) -> *mut c_char,
        pub free_string: unsafe extern "C" fn(*mut c_void, *mut c_char),
        pub user: *mut c_void,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn normalized(path: &str, absolute: bool) -> String {
        let text = CString::new(path).unwrap();
        // SAFETY: a valid NUL-terminated path; the string is freed once.
        unsafe {
            let out = normalize_path(
                std::ptr::null_mut(),
                text.as_ptr(),
                0,
                c_int::from(absolute),
            );
            assert!(!out.is_null(), "{path} has no normal form");
            CString::from_raw(out).into_string().unwrap()
        }
    }

    #[test]
    fn dot_and_dotdot_resolve_without_the_filesystem() {
        assert_eq!(normalized("/a/b/../c", false), "/a/c");
        assert_eq!(normalized("/a/./b", false), "/a/b");
        assert_eq!(normalized("a/../../b", false), "../b");
        assert_eq!(normalized("/../a", false), "/a");
        assert_eq!(normalized("a//b", false), "a/b");
    }

    #[test]
    fn a_windows_separator_becomes_a_slash() {
        assert_eq!(
            normalized("Data\\Graphics\\a.png", false),
            "Data/Graphics/a.png"
        );
        assert_eq!(
            normalized("a\\..\\b", false),
            "a/../b",
            "a backslash is not a separator"
        );
    }

    #[test]
    fn a_trailing_separator_survives() {
        assert_eq!(normalized("/a/b/", false), "/a/b/");
        assert_eq!(normalized("/a/b/.", false), "/a/b/");
    }

    #[test]
    fn an_absolute_path_keeps_its_root() {
        let dir = std::env::current_dir().unwrap();
        assert_eq!(
            normalized("Data/a.png", true),
            format!("{}/Data/a.png", dir.to_string_lossy())
        );
    }

    #[test]
    fn only_regular_files_exist() {
        let dir = std::env::temp_dir().join(format!("susanoo-fs-host-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), b"x").unwrap();
        let file = CString::new(dir.join("a.txt").to_str().unwrap()).unwrap();
        let folder = CString::new(dir.to_str().unwrap()).unwrap();
        let missing = CString::new(dir.join("b.txt").to_str().unwrap()).unwrap();
        // SAFETY: valid NUL-terminated paths.
        unsafe {
            assert_eq!(file_exists(std::ptr::null_mut(), file.as_ptr()), 1);
            assert_eq!(
                file_exists(std::ptr::null_mut(), folder.as_ptr()),
                0,
                "a directory"
            );
            assert_eq!(file_exists(std::ptr::null_mut(), missing.as_ptr()), 0);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_game_root_ends_with_a_separator() {
        // SAFETY: the call takes no arguments.
        let root = unsafe { game_root(std::ptr::null_mut()) };
        assert!(!root.is_null());
        // SAFETY: game_root returns a string from into_c.
        let root = unsafe { CString::from_raw(root) }.into_string().unwrap();
        assert!(root.ends_with('/'), "{root}");
    }

    #[test]
    fn switching_into_a_missing_directory_fails() {
        let missing = CString::new("/nonexistent/susanoo/folder").unwrap();
        // SAFETY: a valid NUL-terminated path.
        let ok = unsafe { set_current_directory(std::ptr::null_mut(), missing.as_ptr()) };
        assert_eq!(ok, 0);
    }
}
