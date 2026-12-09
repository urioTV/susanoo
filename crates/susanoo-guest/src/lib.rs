//! The engine as a WebAssembly module. Everything is `susanoo-app`'s; this
//! crate only makes it a static archive for `wasm32-wasip1`, whose exports
//! (`susanoo_guest_*`, `susanoo-app/src/guest.rs`) the native core calls.

#![cfg_attr(not(target_os = "wasi"), allow(unused))]

#[cfg(target_os = "wasi")]
pub use susanoo::guest::*;
