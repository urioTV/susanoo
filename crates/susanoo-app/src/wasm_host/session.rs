//! One running WASI game, booted through the one path every host uses.
//!
//! A host decides the paths, writes the engine settings and extracts the Ruby
//! tree ([`super::Artifact`]); a session then owns all of it together with the
//! booted guest: the mounts can no longer drift from the instance that was
//! booted from them, and a state restored into a fresh instance is restored
//! against the same identity it was saved with.
//!
//! The game's folder is mounted read-only at `/game`, always: a game never
//! writes into its own folder, whatever the host allows elsewhere.

use std::path::{Path, PathBuf};

use wasmtime::{Module, Result};

use super::artifact::{Artifact, Stdlib};
use super::{Game, Mounts};

/// What a host decides before a game boots.
pub struct Options<'a> {
    /// The game's folder (mounted read-only at `/game`).
    pub game: &'a Path,
    /// The writable data directory (mounted at `/data`), outside the game.
    pub data: &'a Path,
    /// The directory the game's own saves go to (mounted at `/save`), usually
    /// the same one the frontend or the application owns.
    pub saves: Option<&'a Path>,
    /// The pinned Ruby tree, mounted read-only at `/usr`.
    pub stdlib: Stdlib,
    /// The engine settings file, already written with
    /// [`super::EngineConfig::write`]. Its content is hashed into the state
    /// identity, so it must exist before the session boots.
    pub config: &'a Path,
    /// The one trusted Ruby preload the application ships, evaluated before
    /// the game's scripts.
    pub preload: Option<&'a str>,
    /// The engine's command line, after `--mkxpz-game-folder=/game` (for
    /// example `--mkxpz-config=/data/susanoo.json`).
    pub arguments: Vec<String>,
}

/// The guest and everything it was booted from.
pub struct Session {
    module: Module,
    stdlib: Stdlib,
    game_path: PathBuf,
    data_path: PathBuf,
    save_path: Option<PathBuf>,
    preload: Option<String>,
    arguments: Vec<String>,
    identity: [u8; 32],
    game: Game,
}

/// The file in the host's data root that remembers state identities ([`Artifact::identity_cached`]).
const IDENTITY_CACHE: &str = ".susanoo-identity";

impl Session {
    /// Boots the guest: one instance, its engine and, on the first step, the
    /// game's scripts.
    pub fn boot(artifact: &Artifact, options: Options<'_>) -> Result<Self> {
        let Options {
            game,
            data,
            saves,
            stdlib,
            config,
            preload,
            arguments,
        } = options;
        // The identity binds a state to the build and to the exact game files
        // and settings it was taken from. It is computed first: a game folder
        // with links or devices has no identity, so the game is refused before
        // any script runs.
        // Remembered in the host's data root (keyed by the files' names, sizes and times), so a big game folder is
        // read in full once rather than at every start.
        let identity =
            artifact.identity_cached(game, config, preload, &data.join(IDENTITY_CACHE))?;
        let game_path = game.canonicalize()?;
        let data_path = data.canonicalize()?;
        let save_path = saves.map(Path::canonicalize).transpose()?;
        let game = Game::boot(
            &artifact.module(),
            Mounts {
                game: &game_path,
                data: &data_path,
                saves: save_path.as_deref(),
                ruby_usr: Some(stdlib.path()),
            },
            &arguments,
            preload,
        )?;
        Ok(Self {
            module: artifact.module(),
            stdlib,
            game_path,
            data_path,
            save_path,
            preload: preload.map(str::to_owned),
            arguments,
            identity,
            game,
        })
    }

    /// Replaces the guest with a fresh instance at the same mounts, restoring
    /// `state` into it when given (the bytes of a state the host just
    /// validated; [`Game::restore_state`] checks them against the identity).
    ///
    /// The running instance is dropped only once the new one is ready, so a
    /// refused state leaves the game untouched.
    pub fn reboot(&mut self, state: Option<&[u8]>) -> Result<()> {
        let mut game = Game::boot(
            &self.module,
            Mounts {
                game: &self.game_path,
                data: &self.data_path,
                saves: self.save_path.as_deref(),
                ruby_usr: Some(self.stdlib.path()),
            },
            &self.arguments,
            self.preload.as_deref(),
        )?;
        if let Some(bytes) = state {
            game.restore_state(&self.identity, bytes)?;
        }
        self.game = game;
        Ok(())
    }

    /// The running guest: step, input, picture size, sound, reset and the
    /// state primitives.
    pub fn game(&mut self) -> &mut Game {
        &mut self.game
    }

    /// The identity a state of this session carries.
    pub fn memory_bytes(&self) -> usize {
        self.game.memory_bytes()
    }

    pub fn identity(&self) -> &[u8; 32] {
        &self.identity
    }

    pub fn game_path(&self) -> &Path {
        &self.game_path
    }

    pub fn data_path(&self) -> &Path {
        &self.data_path
    }

    pub fn save_path(&self) -> Option<&Path> {
        self.save_path.as_deref()
    }

    /// Where the Ruby tree was extracted to (the host path the guest sees as
    /// `/usr`).
    pub fn stdlib_path(&self) -> &Path {
        self.stdlib.path()
    }
}
