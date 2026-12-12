//! The core's guest session: `susanoo-app`'s shared WASI host with this
//! build's embedded bundle.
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

use std::path::Path;

use susanoo::wasm_host::{Artifact, EngineConfig, Options, Session};
use wasmtime::Result;

const AOT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/SUSANOO_GUEST_AOT"));
const STDLIB: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/SUSANOO_GUEST_STDLIB"));

/// The guest path of the frontend's save directory: the game's own saves and
/// the engine settings file live there.
const SAVE_MOUNT: &str = "/save";

/// The engine settings file in the frontend's save directory. Its content is
/// part of a state's identity.
pub(crate) const CONFIG_NAME: &str = "susanoo-libretro.json";

/// The engine's command line: the settings the frontend's save directory
/// holds.
const CONFIG_FLAG: &str = "--mkxpz-config=/save/susanoo-libretro.json";

pub fn available() -> bool {
    Artifact::available(AOT, STDLIB)
}

/// The engine settings a libretro core gives the guest: the frontend paces,
/// presents and scales the picture, and the game's own saves go to its save
/// directory.
pub fn config() -> EngineConfig {
    EngineConfig::libretro(SAVE_MOUNT)
}

/// One loaded game: the shared session plus what a libretro frontend is shown.
pub struct Guest {
    pub session: Session,
    pub rgba: Vec<u8>,
    pub snapshot: Option<Vec<u8>>,
}

impl Guest {
    pub fn boot(game: &Path, save: &Path, data: &Path, preload: Option<&str>) -> Result<Self> {
        let started = std::time::Instant::now();
        let artifact = Artifact::load(AOT, STDLIB)?;
        let loaded = started.elapsed();
        // A private extraction, deleted with the game: a frontend's directories
        // outlive builds, and a stale cache would be an untrusted copy of the
        // pins. `Artifact::cached_stdlib` is the application's variant.
        let stdlib = artifact.unpack_stdlib(data)?;
        let unpacked = started.elapsed();
        let config = save.join(CONFIG_NAME);
        let session = Session::boot(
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
        crate::log(
            crate::log_level::WARN,
            &format!(
                "boot: module {} ms, stdlib {} ms, guest {} ms",
                loaded.as_millis(),
                (unpacked - loaded).as_millis(),
                (started.elapsed() - unpacked).as_millis()
            ),
        );
        Ok(Self {
            session,
            rgba: Vec::new(),
            snapshot: None,
        })
    }

    /// The state envelope's payload, restored into a fresh instance of the
    /// same mounts and identity. A refused payload leaves the game running.
    pub fn restore(&mut self, envelope: &[u8]) -> Result<(f64, u32)> {
        let saved = crate::state::load(envelope)?;
        self.session.reboot(Some(&saved.bytes))?;
        self.snapshot = None;
        Ok((saved.audio_owed, saved.pad))
    }
}
