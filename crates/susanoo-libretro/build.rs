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
    if std::env::var_os("CARGO_FEATURE_WASM_RUNTIME").is_some() {
        wasm_bundle();
    }
}

/// These files are build inputs, not frontend configuration. In particular a
/// Wasmtime AOT artifact contains native code and must never come from a game
/// or a writable frontend directory at runtime.
fn wasm_bundle() {
    use std::{env, fs, path::PathBuf};

    let inputs = ["SUSANOO_GUEST_AOT", "SUSANOO_GUEST_STDLIB"];
    for input in inputs {
        println!("cargo:rerun-if-env-changed={input}");
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("cargo OUT_DIR"));
    let [aot, lib] = inputs.map(env::var_os);
    assert_eq!(
        aot.is_some(),
        lib.is_some(),
        "set both WASM bundle inputs or neither"
    );
    for (input, path) in inputs.into_iter().zip([aot, lib]) {
        let destination = out.join(input);
        if let Some(path) = path {
            let path = PathBuf::from(path)
                .canonicalize()
                .expect("WASM bundle input");
            println!("cargo:rerun-if-changed={}", path.display());
            fs::copy(path, destination).expect("stage WASM bundle input");
        } else {
            // Feature-only Clippy and tests (a `wasm-runtime` build without the
            // artifacts) still compile: `available()` answers false and
            // `retro_load_game` refuses the game.
            fs::write(destination, []).expect("empty optional WASM bundle");
        }
    }
}
