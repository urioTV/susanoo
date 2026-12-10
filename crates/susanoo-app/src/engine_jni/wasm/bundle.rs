//! The guest bundle this build embedded: the pinned AOT image and the pinned
//! Ruby archive `build.rs` staged in `OUT_DIR` (`wasm-host` only).
//!
//! This module is the one consumer of `OUT_DIR/susanoo_wasm_bundle.rs`. The
//! generated file only holds `include_bytes!` constants, and rustc drops a
//! constant nothing reads — which is exactly what happened before this module
//! existed: the application staged a 90 MB bundle in the build script and
//! shipped a `libsusanoo.so` without a byte of it
//! (`android/compose/build-apk.sh` checks for it and refuses such an APK).
//! [`load`] is what a boot calls, so the bytes are in the library.
//!
//! Only immutable build artifacts may supply the AOT image, never the
//! application, the frontend or a game's folder ([`Artifact::load`] documents
//! why the deserialization is sound).

use crate::wasm_host::Artifact;

include!(concat!(env!("OUT_DIR"), "/susanoo_wasm_bundle.rs"));

/// Whether this build embeds a guest at all.
///
/// A `wasm-host` build without `SUSANOO_GUEST_AOT`/`SUSANOO_GUEST_STDLIB` (a
/// plain feature check, the desktop gates) embeds two empty files; such a build
/// starts no game at all on Android (`engine_jni/backend.rs`).
pub(super) fn available() -> bool {
    SUSANOO_GUEST_BUNDLED && Artifact::available(SUSANOO_GUEST_AOT, SUSANOO_GUEST_STDLIB)
}

/// Where the embedded guest came from, for the start-up log: the two build
/// inputs, or two empty names when this build embedded nothing.
pub(super) fn describe() -> String {
    format!(
        "{} and {}",
        if SUSANOO_GUEST_AOT_PATH.is_empty() {
            "no AOT image"
        } else {
            SUSANOO_GUEST_AOT_PATH
        },
        if SUSANOO_GUEST_STDLIB_PATH.is_empty() {
            "no Ruby archive"
        } else {
            SUSANOO_GUEST_STDLIB_PATH
        }
    )
}

/// The guest this build embeds: the module every session instantiates.
pub(super) fn load() -> wasmtime::Result<Artifact> {
    Artifact::load(SUSANOO_GUEST_AOT, SUSANOO_GUEST_STDLIB)
}
