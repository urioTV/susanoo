//! The tables the `Audio`, `Input` and `Graphics` modules are defined over
//! (susanoo-ruby), and the engine's own Ruby tables. All of them are the
//! host's: the Audio object's table is `audio::RUBY_TABLE`, the Input object's
//! is `rgss_input::RUBY_TABLE`, the `Graphics` entry is
//! `graphics_engine::RUBY_GRAPHICS`, and the engine's modules (`System`, `CFG`,
//! `module RPG`), the host's file/HTTP/JSON tables and the RGSS version are
//! `ruby_host.rs`'s. They are handed to the Rust modules once, before the
//! classes are defined.
//!
//! Every one of them was the engine's C++ until 2026-11-22
//! (`binding/ruby-bootstrap.cpp`, the last file in `binding/`), read by the app
//! through `mkxpz_engine_ruby*`; the app owns them now, so there is no symbol
//! to look up and no C table in between.

/// Hands the Audio, Input and Graphics tables and the engine's own Ruby tables
/// to the Rust modules.
pub fn install() {
    susanoo_ruby::audio::install(&crate::audio::RUBY_TABLE);
    susanoo_ruby::input::install(&crate::rgss_input::RUBY_TABLE);
    susanoo_ruby::graphics::install(&crate::graphics_engine::RUBY_GRAPHICS);
    crate::ruby_host::install();
}
