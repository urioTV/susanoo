//! The core's own library name in its dynamic section.
//!
//! The frontend loads `libsusanoo_libretro.so` from its APK's native libraries;
//! Android's linker and the host's `dlopen` both read the SONAME, and a library
//! without one is named by whatever file it was loaded from. Naming it here
//! makes the artifact's `DT_SONAME` the file name a frontend expects (and the
//! one `android/compose/build-apk.sh` packs for the application is untouched:
//! this crate is a separate cdylib).
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rustc-cdylib-link-arg=-Wl,-soname,libsusanoo_libretro.so");
}
