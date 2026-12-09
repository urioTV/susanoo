//! The optional in-process WASM engine. Only immutable build artifacts may
//! supply its native AOT image, never the frontend or the game directory.

use std::io;
use std::path::{Path, PathBuf};

use flate2::read::GzDecoder;
use susanoo::wasm_host::{Game, Mounts, engine};
use wasmtime::{Module, Result};

const AOT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/SUSANOO_GUEST_AOT"));
const STDLIB: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/SUSANOO_GUEST_STDLIB"));

pub fn available() -> bool {
    !AOT.is_empty() && !STDLIB.is_empty()
}

pub struct Guest {
    pub game: Game,
    pub rgba: Vec<u8>,
    pub snapshot: Option<Vec<u8>>,
    module: Module,
    game_path: PathBuf,
    save_path: PathBuf,
    data_path: PathBuf,
    preload: Option<String>,
    /// The build, stdlib, configuration and game files this guest was loaded
    /// from. Computed once: a game's own folder does not change under a run.
    pub identity: [u8; 32],
    // The preopened directory must outlive the WASI store.
    stdlib: tempfile::TempDir,
}

fn unpack_stdlib(destination: &Path) -> io::Result<()> {
    let mut archive = tar::Archive::new(GzDecoder::new(STDLIB));
    archive.set_preserve_mtime(false);
    for entry in archive.entries()? {
        let mut entry = entry?;
        let kind = entry.header().entry_type();
        if (!kind.is_file() && !kind.is_dir()) || !entry.unpack_in(destination)? {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid embedded Ruby standard library entry",
            ));
        }
    }
    Ok(())
}

impl Guest {
    pub fn boot(game: &Path, save: &Path, data: &Path, preload: Option<&str>) -> Result<Self> {
        let stdlib = tempfile::Builder::new()
            .prefix("ruby-wasi-")
            .tempdir_in(data)?;
        unpack_stdlib(stdlib.path())?;
        let runtime = engine(None)?;
        // SAFETY: this immutable library section was embedded at build time
        // from our pinned Wasmtime compiler, not supplied by the frontend.
        let module = unsafe { Module::deserialize(&runtime, AOT)? };
        let mounts = Mounts {
            game,
            data,
            saves: Some(save),
            ruby_usr: Some(stdlib.path()),
        };
        let arguments = ["--mkxpz-config=/save/susanoo-libretro.json".to_string()];
        let mounts_game = game.to_path_buf();
        let game = Game::boot(&module, mounts, &arguments, preload)?;
        let identity = crate::state::identity(
            AOT,
            STDLIB,
            &mounts_game,
            &save.join("susanoo-libretro.json"),
            preload,
        )?;
        Ok(Self {
            identity,
            game,
            rgba: Vec::new(),
            snapshot: None,
            module,
            game_path: mounts_game,
            save_path: save.to_path_buf(),
            data_path: data.to_path_buf(),
            preload: preload.map(str::to_owned),
            stdlib,
        })
    }

    pub fn restore(&mut self, envelope: &[u8]) -> Result<(f64, u32)> {
        let saved = crate::state::load(envelope)?;
        let identity = self.identity;
        let mounts = Mounts {
            game: &self.game_path,
            data: &self.data_path,
            saves: Some(&self.save_path),
            ruby_usr: Some(self.stdlib.path()),
        };
        let arguments = ["--mkxpz-config=/save/susanoo-libretro.json".to_string()];
        let mut game = Game::boot(&self.module, mounts, &arguments, self.preload.as_deref())?;
        game.restore_state(&identity, &saved.bytes)?;
        self.game = game;
        self.snapshot = None;
        Ok((saved.audio_owed, saved.pad))
    }
}
