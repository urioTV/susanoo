//! Platform logging and private storage setup.
//!
//! The Android host gives the engine the app's private storage (`$HOME`,
//! `$XDG_DATA_HOME`) before the session starts, using the `Context` passed to
//! the JNI entry point.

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
