//! Detecting the on-disk layout of an RPG Maker game.
//!
//! The scope is deliberately narrow: only what can be determined from file
//! names and a single `read_dir` level. No PE or `.rxdata` parsing — those are
//! separate modules.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// RGSS archive variant, recognised by extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RgssArchiveKind {
    /// `.rgssad` — RGSS1, RPG Maker XP.
    Rgss1,
    /// `.rgss2a` — RGSS2, RPG Maker VX.
    Rgss2,
    /// `.rgss3a` — RGSS3, RPG Maker VX Ace.
    Rgss3,
}

impl RgssArchiveKind {
    /// Maps an extension (without the dot) to an archive variant.
    ///
    /// The comparison is case-insensitive.
    pub fn from_extension(ext: &OsStr) -> Option<Self> {
        let ext = ext.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "rgssad" => Some(Self::Rgss1),
            "rgss2a" => Some(Self::Rgss2),
            "rgss3a" => Some(Self::Rgss3),
            _ => None,
        }
    }

    /// The RGSS version this archive requires.
    pub fn rgss_version(self) -> u8 {
        match self {
            Self::Rgss1 => 1,
            Self::Rgss2 => 2,
            Self::Rgss3 => 3,
        }
    }

    /// The file extension, including the leading dot.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Rgss1 => ".rgssad",
            Self::Rgss2 => ".rgss2a",
            Self::Rgss3 => ".rgss3a",
        }
    }
}

/// Recognises an RGSS archive from a file path.
pub fn rgss_archive_kind(path: &Path) -> Option<RgssArchiveKind> {
    RgssArchiveKind::from_extension(path.extension()?)
}

/// What was found at the given path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GameLayout {
    /// An unpacked game directory.
    Directory {
        /// `Game.exe` or another executable, if present.
        executable: Option<PathBuf>,
        /// `Game.ini`, if present.
        ini: Option<PathBuf>,
    },
}

/// Probes a path and returns the recognised game layout.
///
/// Returns `Ok(None)` when the path does not look like a game. An I/O error is
/// propagated only when the directory cannot be read.
///
/// The directory is read in a **single** `read_dir` pass — the library scan
/// calls this function for every directory, so the number of syscalls matters.
pub fn probe(path: &Path) -> io::Result<Option<GameLayout>> {
    if !path.is_dir() {
        return Ok(None);
    }

    let mut executable: Option<PathBuf> = None;
    let mut ini: Option<PathBuf> = None;

    for entry in fs::read_dir(path)? {
        let Ok(entry) = entry else { continue };
        if !entry.file_type().is_ok_and(|t| t.is_file()) {
            continue;
        }

        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            continue;
        };

        if name.eq_ignore_ascii_case("Game.exe") {
            executable.get_or_insert_with(|| entry.path());
        } else if name.eq_ignore_ascii_case("Game.ini") {
            ini.get_or_insert_with(|| entry.path());
        }

        if executable.is_some() && ini.is_some() {
            break;
        }
    }

    if executable.is_none() && ini.is_none() {
        return Ok(None);
    }

    Ok(Some(GameLayout::Directory { executable, ini }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(tag: &str) -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("susanoo-{}-{}-{}", std::process::id(), tag, n));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temporary directory");
        dir
    }

    #[test]
    fn recognises_archive_variants() {
        assert_eq!(
            rgss_archive_kind(Path::new("Data/Game.rgssad")),
            Some(RgssArchiveKind::Rgss1)
        );
        assert_eq!(
            rgss_archive_kind(Path::new("Data/Game.RGSS3A")),
            Some(RgssArchiveKind::Rgss3)
        );
        assert_eq!(
            rgss_archive_kind(Path::new("Game.rgss2a")),
            Some(RgssArchiveKind::Rgss2)
        );
        assert_eq!(rgss_archive_kind(Path::new("Game.exe")), None);
        assert_eq!(rgss_archive_kind(Path::new("bez-rozszerzenia")), None);
    }

    #[test]
    fn versions_and_extensions_are_consistent() {
        for kind in [
            RgssArchiveKind::Rgss1,
            RgssArchiveKind::Rgss2,
            RgssArchiveKind::Rgss3,
        ] {
            let ext = kind.extension().trim_start_matches('.');
            assert_eq!(RgssArchiveKind::from_extension(OsStr::new(ext)), Some(kind));
        }
        assert_eq!(RgssArchiveKind::Rgss1.rgss_version(), 1);
        assert_eq!(RgssArchiveKind::Rgss2.rgss_version(), 2);
        assert_eq!(RgssArchiveKind::Rgss3.rgss_version(), 3);
    }

    #[test]
    fn empty_directory_is_not_a_game() {
        let dir = temp_dir("pusty");
        assert_eq!(probe(&dir).unwrap(), None);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn directory_with_game_exe_is_a_game() {
        let dir = temp_dir("gra");
        fs::write(dir.join("Game.exe"), b"MZ").unwrap();
        fs::write(dir.join("Game.ini"), b"[Game]\n").unwrap();

        let GameLayout::Directory { executable, ini } =
            probe(&dir).unwrap().expect("should recognise a game");
        assert!(executable.is_some());
        assert!(ini.is_some());

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn directory_without_ini_is_still_a_game() {
        let dir = temp_dir("bezini");
        fs::write(dir.join("Game.exe"), b"MZ").unwrap();

        let GameLayout::Directory { executable, ini } =
            probe(&dir).unwrap().expect("should recognise a game");
        assert!(executable.is_some());
        assert!(ini.is_none());

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn case_does_not_matter() {
        let dir = temp_dir("case");
        fs::write(dir.join("game.exe"), b"MZ").unwrap();
        fs::write(dir.join("game.INI"), b"[Game]\n").unwrap();

        let GameLayout::Directory { executable, ini } =
            probe(&dir).unwrap().expect("should recognise a game");
        assert!(executable.is_some());
        assert!(ini.is_some());

        fs::remove_dir_all(&dir).unwrap();
    }
}
