//! The engine's shared foundations: files, regions, the engine plan and the
//! settings the engine reads. UI-free and fully testable on the host.
//!
//! This crate knows nothing about the platform, the window or any interface.
//! It answers questions like "is this directory an RPG Maker game?", "which
//! RGSS archive is this?", "where does this game keep its saves?" — and the
//! engines of both crates above it (the scene records and the application)
//! build on that.
//!
//! Layers:
//!
//! - [`detect`] — identify a single path (game directory, RGSS archive),
//! - [`engine`] — plan for launching a game and the per-game data directory,
//! - [`entry`] — the game's identity, the stable id its saves use,
//! - [`key_latch`] — the key state the engine reads, one frame's worth at a time,
//! - [`pathcache`] — the game's file list for the engine's path cache,
//! - [`region`] — bitmap regions,
//! - [`rgss_data`] — the Marshal forms RGSS keeps in `Data/`,
//! - [`settings`] — the engine's share of the settings file,
//! - [`soundfont`] — which General MIDI bank renders MIDI files,
//! - [`vfs`] — the engine's file system (folders, archives, case folding).

pub mod detect;
pub mod engine;
pub mod entry;
pub mod key_latch;
// The native host owns directory scans and its on-disk listing cache.
#[cfg(not(target_os = "wasi"))]
pub mod pathcache;
pub mod region;
pub mod rgss_data;
pub mod settings;
pub mod soundfont;
pub mod vfs;

pub use detect::{GameLayout, RgssArchiveKind};
pub use engine::{GameLaunch, LaunchError, LaunchSettings};
pub use entry::{GameEntry, stable_id};
