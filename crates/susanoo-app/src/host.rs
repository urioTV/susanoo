//! Logging and the two things only the platform can set up.
//!
//! The engine runs in the host application's process. The host gives it the
//! app's private storage (`$HOME`, `$XDG_DATA_HOME`) and `libruby.so` before
//! the session starts; the JNI entry (`engine_jni::nativeCreate`) is what calls
//! [`prepare_android_storage_in`] and [`prepare_android_libraries_in`] with the
//! paths it read from the `Context`.

use std::path::Path;

/// Writes to logcat on Android and stderr elsewhere.
pub fn log(message: &str) {
    #[cfg(target_os = "android")]
    {
        unsafe extern "C" {
            fn __android_log_write(
                priority: i32,
                tag: *const std::ffi::c_char,
                text: *const std::ffi::c_char,
            ) -> i32;
        }
        const INFO: i32 = 4;
        let tag = c"susanoo";
        if let Ok(text) = std::ffi::CString::new(message) {
            // SAFETY: both strings are valid C strings for the call.
            unsafe { __android_log_write(INFO, tag.as_ptr(), text.as_ptr()) };
        }
    }
    #[cfg(not(target_os = "android"))]
    eprintln!("susanoo: {message}");
}

/// Points the process's environment at `internal`, the app's private storage.
///
/// The settings file (`$HOME/.config/susanoo`) and the data root
/// (`$XDG_DATA_HOME/susanoo`, the runs and every game's saves) live there.
///
/// # Note
/// Run this before any other thread reads the environment: `set_var` is only
/// safe while no other thread is looking.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn prepare_android_storage_in(internal: &Path) {
    // SAFETY: set before any other thread starts (the start-up's own threads
    // are spawned after it), as the JNI entry does.
    unsafe {
        std::env::set_var("HOME", internal);
        std::env::set_var("XDG_DATA_HOME", internal.join("data"));
    }
}

/// `dlopen`s `libruby.so` from `dir`, globally, before the VM starts.
///
/// Only `libsusanoo.so` is loaded by the system on Android, and Ruby has to be
/// in place before the engine's symbols resolve.
#[cfg(target_os = "android")]
pub(crate) fn prepare_android_libraries_in(dir: &Path) {
    for name in ["libruby.so"] {
        let path = dir.join(name);
        let Ok(path) = std::ffi::CString::new(path.to_string_lossy().as_bytes()) else {
            continue;
        };
        unsafe extern "C" {
            fn dlopen(filename: *const std::ffi::c_char, flag: i32) -> *mut std::ffi::c_void;
        }
        const RTLD_NOW: i32 = 2;
        const RTLD_GLOBAL: i32 = 0x00100;
        // SAFETY: the path is a valid C string; a failure returns null and the
        // VM reports its own link failure.
        let handle = unsafe { dlopen(path.as_ptr(), RTLD_NOW | RTLD_GLOBAL) };
        if handle.is_null() {
            log(&format!("ruby: cannot load {}", path.to_string_lossy()));
        }
    }
}
