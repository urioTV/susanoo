//! The engine's version in `System::VERSION`, and the hash beside it.
//!
//! `System::VERSION` is `MKXPZ_VERSION "/" MKXPZ_GIT_HASH`: the engine's meson
//! project version (`runtime/mkxp-z/meson.build`) and the commit the engine was
//! built from, which meson puts in `git-hash.h` with
//! `git rev-parse --short=7 HEAD`. The engine's Ruby module table is this
//! crate's now (`ruby_host.rs`), so the two halves are baked in here, with the
//! same command meson runs and its own `unknown` fallback.

/// `project(..., version: ...)` of `runtime/mkxp-z/meson.build`.
const ENGINE_VERSION: &str = "2.4.2";

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rustc-env=SUSANOO_ENGINE_VERSION={ENGINE_VERSION}");
    println!("cargo:rustc-env=SUSANOO_GIT_HASH={}", git_hash());
    // Android links mkxp-z's Ruby statically, with its extensions in the archive
    // (runtime/ruby-android/build.sh `static`); the zlib extension needs the
    // system libz.so. rb-sys passes `-lz` as a bare link argument ahead of the
    // archive, where `--as-needed` drops it, so name it here as a library.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android") {
        println!("cargo:rustc-link-lib=dylib=z");
    }
}

/// `git rev-parse --short=7 HEAD`, or `unknown` (meson's `vcs_tag` fallback)
/// when there is no checkout to ask.
fn git_hash() -> String {
    let output = std::process::Command::new("git")
        .args(["rev-parse", "--short=7", "HEAD"])
        .output();
    match output {
        Ok(output) if output.status.success() => {
            let hash = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if hash.is_empty() {
                "unknown".to_string()
            } else {
                hash
            }
        }
        _ => "unknown".to_string(),
    }
}
