//! A game as the engine names it: its folder, its identity and its title.
//!
//! The identity is a stable id derived from the canonical path. The engine's
//! own save directory and its per-game files are named after it
//! ([`crate::engine::game_data_dir`]), so this is the one place the name of a
//! game is decided — the host application asks the engine for it rather than
//! recomputing it.

use std::path::{Path, PathBuf};

/// Stable game identifier derived from its path.
///
/// FNV-1a 64 over the normalised path. A deliberate choice: `DefaultHasher`
/// does not guarantee stability across Rust versions, and the identifier has
/// to survive an application update or the saves would move away from the game.
pub fn stable_id(path: &Path) -> String {
    const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;

    let normalized = path.to_string_lossy().replace('\\', "/");
    let mut hash = OFFSET_BASIS;

    for byte in normalized.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(PRIME);
    }

    format!("{hash:016x}")
}

/// A game the engine is about to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameEntry {
    /// Stable identifier derived from `path`.
    pub id: String,
    /// The game's folder (`Game.ini`, `Data/` and `Graphics/` live here).
    pub path: PathBuf,
    /// Title to record; empty means the folder's name.
    pub title: String,
    /// The game's executable, when it was found (`Game.exe` and the like).
    pub executable: Option<PathBuf>,
}

impl GameEntry {
    /// A game at `path`, identified by it.
    pub fn new(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        Self {
            id: stable_id(&path),
            path,
            title: String::new(),
            executable: None,
        }
    }

    /// Title to display: `title`, or the directory name when it is empty.
    pub fn display_title(&self) -> String {
        if !self.title.trim().is_empty() {
            return self.title.clone();
        }

        self.path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.path.to_string_lossy().into_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_id_is_stable_and_path_shaped() {
        let path = Path::new("/storage/emulated/0/Games/My Game");
        let id = stable_id(path);
        assert_eq!(id.len(), 16);
        assert_eq!(
            id,
            stable_id(Path::new("/storage/emulated/0/Games/My Game"))
        );
        assert_ne!(
            id,
            stable_id(Path::new("/storage/emulated/0/Games/My Game 2"))
        );
        // A Windows-style path hashes like its slash form, so a migrated game
        // keeps its saves.
        assert_eq!(
            stable_id(Path::new(r"C:\Games\My Game")),
            stable_id(Path::new("C:/Games/My Game"))
        );
    }

    #[test]
    fn an_untitled_game_is_named_by_its_folder() {
        let entry = GameEntry::new("/gry/Łowcy");
        assert_eq!(entry.display_title(), "Łowcy");
        let titled = GameEntry {
            title: "  Moja gra ".into(),
            ..entry
        };
        assert_eq!(titled.display_title(), "  Moja gra ");
    }
}
