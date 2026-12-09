//! RGSS classes written in Rust.
//!
//! The engine (mkxp-z, C++) starts the Ruby VM and defines its own classes;
//! then it calls the host, which calls [`define`] on the same thread. Classes
//! move here one by one as the engine's C++ is replaced.
//!
//! - `binding`: the glue every class uses (argument parsing, dispose, the
//!   exception messages of `binding-util.h`).
//! - `engine`: the engine's table for the objects Rust reaches
//!   (the old host ABI).
//! - `exceptions`: the engine's exception classes (`RbData`'s table), which the
//!   failures of every table are raised as.
//! - `engine_module`: the engine's own modules — `System`, `CFG`, the `Kernel`
//!   methods it adds, `String#to_utf8` and the globals
//!   (`susanoo-host-ruby-module.h`).
//! - `etc`: `Color`, `Tone` and `Rect`.
//! - `table`: `Table`.
//! - `audio`, `input`: the `Audio` and `Input` modules, over the engine's
//!   tables (`susanoo-app`'s `audio.rs` and `rgss_input.rs`).
//! - `status`: the status convention those tables use.
//! - `bitmap`: `Bitmap` (its pixels are the host's; the methods are here).
//! - `font`: `Font`.
//! - `graphics`: the `Graphics` module.
//! - `filesystem`: `FileInt`, `Kernel.load_data`/`save_data`, `Marshal.load`,
//!   and the save overlay that points the stock save names at the game's
//!   app-owned save directory (`docs/saves.md`).
//! - `host`: the host tables those classes use (VFS, HTTP, JSON).
//! - `http`: `HTTPLite` and `HTTPLite::JSON`.
//! - `miniffi`: `MiniFFI`, also named `Win32API`.
//! - `runner`: the script runner — `Scripts.rxdata` through zlib, the sections
//!   and their names, the preload/custom/postload scripts, the Reset loop and
//!   the backtrace (`MkxpzHostRuby::runVm`, susanoo-host.h).
//! - `vm`: the Ruby VM's lifecycle — the bring-up on the engine's game thread,
//!   the JIT command line, the encodings, `ARGV`, `$:` and the teardown.
//! - `scene`: the scene elements' engine calls, and `sprite`, `plane`,
//!   `viewport`, `window`, `window_vx`, `tilemap`, `tilemap_vx`: their classes.
//!
//! See `docs/rust-engine.md`, "Ruby bindings in Rust", for the recipe.

// The classes whose objects, files and devices the host owns. With the
// `guest` feature they are not compiled at all: the WASI guest
// (`tests/experimental/wasm-guest`) links only the value classes, whose
// objects it stores itself through [`values::ValueObjects`].
#[cfg(not(all(target_os = "wasi", feature = "guest")))]
pub mod audio;
pub mod binding;
#[cfg(not(all(target_os = "wasi", feature = "guest")))]
pub mod bitmap;
pub mod engine;
#[cfg(not(all(target_os = "wasi", feature = "guest")))]
pub mod engine_module;
pub mod etc;
pub mod exceptions;
#[cfg(not(all(target_os = "wasi", feature = "guest")))]
pub mod filesystem;
#[cfg(not(all(target_os = "wasi", feature = "guest")))]
pub mod font;
#[cfg(not(all(target_os = "wasi", feature = "guest")))]
pub mod graphics;
#[cfg(not(all(target_os = "wasi", feature = "guest")))]
pub mod host;
#[cfg(not(all(target_os = "wasi", feature = "guest")))]
pub mod http;
#[cfg(not(all(target_os = "wasi", feature = "guest")))]
pub mod input;
#[cfg(not(all(target_os = "wasi", feature = "guest")))]
pub mod miniffi;
#[cfg(not(all(target_os = "wasi", feature = "guest")))]
pub mod plane;
#[cfg(not(all(target_os = "wasi", feature = "guest")))]
pub mod runner;
#[cfg(not(all(target_os = "wasi", feature = "guest")))]
pub mod scene;
#[cfg(not(all(target_os = "wasi", feature = "guest")))]
pub mod sprite;
#[cfg(not(all(target_os = "wasi", feature = "guest")))]
pub mod status;
pub mod table;
#[cfg(not(all(target_os = "wasi", feature = "guest")))]
pub mod tilemap;
#[cfg(not(all(target_os = "wasi", feature = "guest")))]
pub mod tilemap_vx;
pub mod typed;
pub mod value_records;
pub mod values;
#[cfg(not(all(target_os = "wasi", feature = "guest")))]
pub mod viewport;
#[cfg(not(all(target_os = "wasi", feature = "guest")))]
pub mod vm;
#[cfg(not(all(target_os = "wasi", feature = "guest")))]
pub mod window;
#[cfg(not(all(target_os = "wasi", feature = "guest")))]
pub mod window_vx;

use magnus::{Error, Ruby};
#[cfg(not(all(target_os = "wasi", feature = "guest")))]
use magnus::{function, prelude::*};

/// Defines `Color`, `Tone`, `Rect` and `Table`: the classes, their typed data
/// and their allocators ([`typed`]). The engine calls this before its font
/// binding, which wraps `Color` objects as ivars while it starts, so the
/// classes have to exist by then; [`define`] calls it too, so a VM that only
/// went through `define` still gets the allocators.
pub fn define_values(ruby: &Ruby) -> Result<(), Error> {
    typed::define_values(ruby)
}

/// Defines `Font`'s class, its allocator and its class-level ivars ([`font`]):
/// what the engine's `fontBindingInit` did, in the same place — after the value
/// classes (it wraps `Color` objects) and before the Bitmap binding, which
/// makes Font objects while it starts.
///
/// The engine calls this from its own bootstrap, so the engine's table is
/// installed here too: the class looks the RGSS version up while it is defined.
#[cfg(not(all(target_os = "wasi", feature = "guest")))]
pub fn define_font(ruby: &Ruby, engine: &'static engine::EngineRuby) -> Result<(), Error> {
    engine::install(engine);
    font::define_class(ruby)
}

/// Defines `Bitmap`'s class, its allocator and its methods ([`bitmap`]): what
/// the engine's `bitmapBindingInit` did, in the same place — after the value
/// classes and `Font` (a new bitmap makes Font objects while it starts) and
/// before the scene classes. The engine calls this from its own bootstrap, so
/// the engine's table is installed here too.
#[cfg(not(all(target_os = "wasi", feature = "guest")))]
pub fn define_bitmap(ruby: &Ruby, engine: &'static engine::EngineRuby) -> Result<(), Error> {
    engine::install(engine);
    bitmap::define(ruby)
}

/// Defines the engine's exception classes (`RbData`'s table) and installs the
/// engine's table: what the engine's `mriBindingExecute` did by constructing an
/// `RbData`, and what every failure of every table is raised as. `runVm`
/// (`crates/susanoo-app/src/ruby_host.rs`) calls this first, before the other
/// classes.
pub fn define_exceptions(ruby: &Ruby, engine: &'static engine::EngineRuby) -> Result<(), Error> {
    engine::install(engine);
    // SAFETY: the engine's table is static and installed above.
    exceptions::define(ruby, unsafe { (engine.rgss_version)() })
}

/// Defines every class this crate provides into the running VM.
///
/// `engine` is the engine's table (`mkxpz_engine_ruby`); it is installed first,
/// so the methods defined here can reach the engine's objects.
#[cfg(not(all(target_os = "wasi", feature = "guest")))]
pub fn define(ruby: &Ruby, engine: &'static engine::EngineRuby) -> Result<(), Error> {
    engine::install(engine);
    // SAFETY: the engine's table is static and installed above.
    exceptions::define(ruby, unsafe { (engine.rgss_version)() })?;
    typed::define_values(ruby)?;
    let susanoo = ruby.define_module("Susanoo")?;
    susanoo.define_singleton_method("engine", function!(engine_name, 0))?;
    etc::define(ruby)?;
    table::define(ruby)?;
    audio::define(ruby)?;
    input::define(ruby)?;
    font::define(ruby)?;
    graphics::define(ruby)?;
    // The scene elements before the engine's own modules: RGSS1's `module RPG`
    // subclasses `::Sprite` (`class Sprite < ::Sprite`) while it is evaluated,
    // so the class has to exist by then — it did, because the engine's
    // `mriBindingInit` defined it before `defineRubyClasses` ran.
    scene::define(ruby)?;
    filesystem::define(ruby)?;
    http::define(ruby)?;
    miniffi::define(ruby)?;
    engine_module::define(ruby)?;
    Ok(())
}

/// `Susanoo.engine`: which side answered, for scripts and tests.
#[cfg(not(all(target_os = "wasi", feature = "guest")))]
fn engine_name() -> &'static str {
    "rust"
}
