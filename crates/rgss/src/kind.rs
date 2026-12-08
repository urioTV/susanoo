//! Recognising the RGSS archive variant.

use std::ffi::OsStr;
use std::path::Path;

/// RGSS archive variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ArchiveKind {
    /// `.rgssad` — RGSS1, RPG Maker XP.
    Rgss1,
    /// `.rgss2a` — RGSS2, RPG Maker VX.
    Rgss2,
    /// `.rgss3a` — RGSS3, RPG Maker VX Ace.
    Rgss3,
}

impl ArchiveKind {
    /// Maps an extension (without the dot) to an archive variant.
    ///
    /// The comparison is case-insensitive. Returns `None` for any other
    /// extension, including non-UTF-8 ones.
    pub fn from_extension(ext: &OsStr) -> Option<Self> {
        let ext = ext.to_str()?;
        if ext.eq_ignore_ascii_case("rgssad") {
            Some(Self::Rgss1)
        } else if ext.eq_ignore_ascii_case("rgss2a") {
            Some(Self::Rgss2)
        } else if ext.eq_ignore_ascii_case("rgss3a") {
            Some(Self::Rgss3)
        } else {
            None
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

    /// Determines the variant from the header version byte and the file extension.
    ///
    /// The header only distinguishes "old" (`1`) and "new" (`3`) archives, so
    /// for version `1` the extension decides between RGSS1 and RGSS2. An
    /// unknown header version yields `None`.
    pub(crate) fn from_header_version(version: u8, extension: Option<Self>) -> Option<Self> {
        match version {
            3 => Some(Self::Rgss3),
            1 => Some(match extension {
                Some(Self::Rgss2) => Self::Rgss2,
                _ => Self::Rgss1,
            }),
            _ => None,
        }
    }
}

/// Recognises an RGSS archive from a file path.
///
/// The function is pure — it looks only at the extension and never touches the
/// disk. To settle "is this really an RGSS archive", use
/// [`crate::Archive::open`], which validates the header.
pub fn detect_kind(path: &Path) -> Option<ArchiveKind> {
    ArchiveKind::from_extension(path.extension()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_extensions() {
        assert_eq!(
            detect_kind(Path::new("Data/Game.rgssad")),
            Some(ArchiveKind::Rgss1)
        );
        assert_eq!(
            detect_kind(Path::new("Data/Game.RGSS2A")),
            Some(ArchiveKind::Rgss2)
        );
        assert_eq!(
            detect_kind(Path::new("Game.rgss3a")),
            Some(ArchiveKind::Rgss3)
        );
        assert_eq!(detect_kind(Path::new("Game.exe")), None);
        assert_eq!(detect_kind(Path::new("Game")), None);
    }

    #[test]
    fn versions_are_consistent() {
        assert_eq!(ArchiveKind::Rgss1.rgss_version(), 1);
        assert_eq!(ArchiveKind::Rgss2.rgss_version(), 2);
        assert_eq!(ArchiveKind::Rgss3.rgss_version(), 3);
    }

    #[test]
    fn header_decides_the_variant() {
        assert_eq!(
            ArchiveKind::from_header_version(3, Some(ArchiveKind::Rgss1)),
            Some(ArchiveKind::Rgss3)
        );
        assert_eq!(
            ArchiveKind::from_header_version(1, Some(ArchiveKind::Rgss2)),
            Some(ArchiveKind::Rgss2)
        );
        assert_eq!(
            ArchiveKind::from_header_version(1, None),
            Some(ArchiveKind::Rgss1)
        );
        assert_eq!(ArchiveKind::from_header_version(2, None), None);
        assert_eq!(ArchiveKind::from_header_version(0, None), None);
    }
}
