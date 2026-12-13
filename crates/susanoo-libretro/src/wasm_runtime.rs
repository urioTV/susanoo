//! The optional WASM runtime: the game as a WASI module, stepped by this core.
//!
//! Unsupported and off by default (`RUNTIME=wasm` in
//! `build-android.sh`). It is kept buildable so the save-state path, the
//! guest's own engine and the shared session layer keep a second consumer;
//! nothing in the native runtime depends on it.
//!
//! Only immutable build artifacts may supply the native AOT image, never the
//! frontend or the game directory ([`susanoo::wasm_host::Artifact::load`]). The
//! boot itself, the mounts, the engine settings and the game identity are the
//! shared layer's (`susanoo::wasm_host::Session`), so the same game boot path
//! serves this core and the Android application.
//!
//! What stays here is what is libretro's: the state envelope
//! (`crate::state`), the audio it owes the frontend, the pad it remembers and
//! the picture it converts. The identity is the session's; a state is written
//! and read against it.

use std::path::{Path, PathBuf};

use susanoo::wasm_host::{Artifact, EngineConfig, Options, Session};
use wasmtime::Result;

use crate::abi::log_level;

const AOT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/SUSANOO_GUEST_AOT"));
const STDLIB: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/SUSANOO_GUEST_STDLIB"));

/// The guest path of the frontend's save directory: the game's own saves and
/// the engine settings file live there.
const SAVE_MOUNT: &str = "/save";

/// The engine's command line: the settings the frontend's save directory
/// holds.
const CONFIG_FLAG: &str = "--mkxpz-config=/save/susanoo-libretro.json";

/// How the core names this runtime in its log and its refusals.
pub(crate) const NAME: &str = "the WASI guest";

/// Save states are the guest's linear memory.
pub(crate) const STATES: bool = true;

/// A guest can boot again after one is unloaded: this runtime owns its VM.
pub(crate) const REUSABLE: bool = true;

/// The save directory is the guest's writable `/save` mount, so it must not
/// contain the game: the guest could then write the game's own folder.
pub(crate) const SAVE_IS_A_MOUNT: bool = true;

/// Whether this core carries the embedded module at all.
pub(crate) fn available() -> bool {
    Artifact::available(AOT, STDLIB)
}

/// Whether this build carries a WASM runtime (the state tests ask first).
pub(crate) fn wasm_available() -> bool {
    available()
}

/// The largest blob `retro_unserialize` accepts, when a game is loaded.
pub(crate) fn state_load_limit(loaded: bool) -> usize {
    if loaded { crate::state::MAX_BYTES } else { 0 }
}

/// Writes the engine's host configuration into the frontend's save directory.
/// The guest reads it from its own mount (`/save`), not from a host path.
pub(crate) fn write_config(save: &Path) -> Result<PathBuf, String> {
    let path = save.join(crate::CONFIG_NAME);
    EngineConfig::libretro(SAVE_MOUNT)
        .write(&path)
        .map_err(|err| format!("{}: {err}", path.display()))?;
    Ok(path)
}

/// One loaded game: the shared session plus what a libretro frontend is shown.
pub(crate) struct Game {
    session: Session,
    rgba: Vec<u8>,
    snapshot: Option<Vec<u8>>,
    /// The picture size and frame rate the game started with, and the last
    /// size it drew (a frame the renderer could not read back keeps it).
    base: (u32, u32),
    fps: f64,
}

impl Game {
    pub(crate) fn boot(game: &Path, save: &Path) -> std::result::Result<Self, String> {
        let started = std::time::Instant::now();
        let data = crate::data_dir::resolve(game, save);
        std::fs::create_dir_all(&data).map_err(|err| format!("{}: {err}", data.display()))?;
        // The trusted, app-owned preload (the companion's channel user), named
        // by the host before this call; the guest's own companion installs it.
        let preload = if cfg!(feature = "pokedaisy-companion") {
            crate::preload::source()
        } else {
            None
        };
        boot_guest(game, save, &data, preload.as_deref())
            .map(|(session, base, fps)| {
                crate::log(
                    log_level::WARN,
                    &format!("boot: guest {} ms", started.elapsed().as_millis()),
                );
                Self {
                    session,
                    rgba: Vec::new(),
                    snapshot: None,
                    base,
                    fps,
                }
            })
            .map_err(|error| format!("WASM boot: {error:#}"))
    }

    /// The picture size the game started with.
    pub(crate) fn base(&self) -> (u32, u32) {
        self.base
    }

    /// The frame rate the game started with.
    pub(crate) fn fps(&self) -> f64 {
        self.fps
    }

    /// One presented frame, converted into `front`; `None` once the game ended.
    pub(crate) fn step(&mut self, front: &mut Vec<u8>) -> Result<Option<(u32, u32)>> {
        self.snapshot = None;
        match self.session.game().step()? {
            true => {}
            false => return Ok(None),
        }
        // A frame the renderer could not read back (no target yet) is not the
        // end of the game: the frontend keeps the last picture.
        let Some(size) = susanoo::render::capture_screen_rgba(&mut self.rgba) else {
            return Ok(Some(self.base));
        };
        front.clear();
        front.reserve(self.rgba.len());
        // RGBA rows from the renderer into XRGB8888 (B, G, R, unused).
        for [r, g, b, _] in self.rgba.as_chunks::<4>().0 {
            front.extend_from_slice(&[*b, *g, *r, 0]);
        }
        self.base = size;
        Ok(Some(size))
    }

    pub(crate) fn mix(&mut self, out: &mut [f32]) {
        for chunk in out.chunks_mut(8192 * 2) {
            if let Err(error) = self.session.game().mix(chunk) {
                crate::log(log_level::ERROR, &format!("audio: {error:#}"));
                chunk.fill(0.0);
            }
        }
    }

    pub(crate) fn key(&mut self, scancode: i32, pressed: bool) {
        if let Err(error) = self.session.game().key(scancode, pressed) {
            crate::log(log_level::ERROR, &format!("input: {error:#}"));
        }
    }

    pub(crate) fn frame_rate(&mut self) -> f64 {
        let fallback = self.fps as i32;
        f64::from(self.session.game().frame_rate().unwrap_or(fallback).max(1))
    }

    pub(crate) fn reset(&mut self) {
        self.snapshot = None;
        if let Err(error) = self.session.game().reset() {
            crate::log(log_level::ERROR, &format!("reset: {error:#}"));
        }
    }

    pub(crate) fn fast(&mut self, present_every: i32) -> std::result::Result<(), String> {
        self.session
            .game()
            .fast_forward(present_every)
            .map_err(|error| format!("{error:#}"))
    }

    pub(crate) fn memory_bytes(&self) -> usize {
        self.session.memory_bytes()
    }

    /// The exact frame snapshot, cached until the guest steps again.
    pub(crate) fn snapshot(&mut self, audio_owed: f64, pad: u32) -> Option<&[u8]> {
        if self.snapshot.is_none() {
            let identity = *self.session.identity();
            self.snapshot =
                match crate::state::save(self.session.game(), &identity, audio_owed, pad) {
                    Ok(snapshot) => Some(snapshot),
                    Err(error) => {
                        crate::log(log_level::WARN, &format!("WASM save state: {error:#}"));
                        None
                    }
                };
        }
        self.snapshot.as_deref()
    }

    /// The state envelope's payload, restored into a fresh instance of the
    /// same mounts and identity. A refused payload leaves the game running.
    pub(crate) fn restore(&mut self, envelope: &[u8]) -> std::result::Result<(f64, u32), String> {
        let saved = crate::state::load(envelope).map_err(|error| format!("{error:#}"))?;
        self.session
            .reboot(Some(&saved.bytes))
            .map_err(|error| format!("{error:#}"))?;
        self.snapshot = None;
        Ok((saved.audio_owed, saved.pad))
    }

    /// The guest goes with this core; nothing is left running.
    pub(crate) fn stop(&mut self) -> bool {
        true
    }
}

/// The session's boot: the bundle, the private standard library extraction and
/// the mounts.
fn boot_guest(
    game: &Path,
    save: &Path,
    data: &Path,
    preload: Option<&str>,
) -> Result<(Session, (u32, u32), f64)> {
    let artifact = Artifact::load(AOT, STDLIB)?;
    // A private extraction, deleted with the game: a frontend's directories
    // outlive builds, and a stale cache would be an untrusted copy of the pins.
    // `Artifact::cached_stdlib` is the application's variant.
    let stdlib = artifact.unpack_stdlib(data)?;
    let config = save.join(crate::CONFIG_NAME);
    let mut session = Session::boot(
        &artifact,
        Options {
            game,
            data,
            saves: Some(save),
            stdlib,
            config: &config,
            preload,
            arguments: vec![CONFIG_FLAG.to_string()],
        },
    )?;
    let base = session.game().size()?;
    let fps = f64::from(session.game().frame_rate()?.max(1));
    Ok((session, base, fps))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The guest's configuration names the save directory's guest mount, never
    /// a host path: the session mounts the frontend's directory at `/save`.
    #[test]
    fn the_engine_configuration_names_the_guest_mount() {
        let save =
            std::env::temp_dir().join(format!("susanoo-libretro-guest-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&save);
        std::fs::create_dir_all(&save).unwrap();
        let path = write_config(&save).unwrap();
        assert_eq!(path, save.join(crate::CONFIG_NAME));
        let text = std::fs::read_to_string(&path).unwrap();
        let json: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(json["susanooDataPath"].as_str(), Some("/save"));
        std::fs::remove_dir_all(&save).ok();
    }
}
