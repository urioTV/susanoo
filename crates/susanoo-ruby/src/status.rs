//! The status convention of the Audio and Input tables (`susanoo-app`'s
//! `audio.rs` and `rgss_input.rs`).
//!
//! A call that can fail returns 0 when it did what it was asked, or
//! `1 + RbException` (binding-util.h) for the exception the C++ caught; its
//! message is then read from the table's `error()`. The conversion here turns
//! that into the Ruby exception of the same class and message, which the
//! Ruby method returns as an `Err`, so nothing crosses a C++ frame.

use std::ffi::{CStr, c_char, c_int};

use magnus::{Error, Ruby};

use crate::exceptions;

/// The engine's `RbException` numbers (binding-util.h), in the order the enum
/// gives them. The tables' statuses are these plus one.
pub const RB_EXC_RGSS: c_int = exceptions::RGSS;
pub const RB_EXC_MKXP: c_int = exceptions::MKXP;
pub const RB_EXC_ERRNO_ENOENT: c_int = exceptions::NO_FILE;
pub const RB_EXC_ARGUMENT_ERROR: c_int = exceptions::ARGUMENT;
pub const RB_EXC_SYSTEM_EXIT: c_int = exceptions::SYSTEM_EXIT;
pub const RB_EXC_RUNTIME_ERROR: c_int = exceptions::RUNTIME;

/// The Ruby error a status stands for, or `Ok` when the call succeeded.
///
/// `error` is the table's `error()`; it is read only when the status says the
/// call failed, and before any other engine call.
pub fn check(
    ruby: &Ruby,
    status: c_int,
    error: unsafe extern "C" fn() -> *const c_char,
) -> Result<(), Error> {
    if status == 0 {
        return Ok(());
    }
    let message = unsafe {
        let text = error();
        if text.is_null() {
            String::new()
        } else {
            CStr::from_ptr(text).to_string_lossy().into_owned()
        }
    };
    Err(raise(ruby, status - 1, message))
}

/// The Ruby exception of the engine's class `which` (an `RbException`), with
/// the message.
pub fn raise(ruby: &Ruby, which: c_int, message: String) -> Error {
    Error::new(exceptions::class(ruby, which), message)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The numbers are the engine's enum (binding-util.h); a change there must
    /// be made here too.
    #[test]
    fn the_numbers_are_the_engines_rbexception_enum() {
        assert_eq!(RB_EXC_RGSS, 0);
        assert_eq!(RB_EXC_MKXP, 4);
        assert_eq!(RB_EXC_ERRNO_ENOENT, 5);
        assert_eq!(RB_EXC_ARGUMENT_ERROR, 8);
        assert_eq!(RB_EXC_SYSTEM_EXIT, 9);
        assert_eq!(RB_EXC_RUNTIME_ERROR, 10);
    }
}
