//! The SoundFont that renders MIDI, and where it comes from.
//!
//! MIDI files carry no samples: playing them needs a General MIDI bank.
//! Susanoo ships one (GeneralUser GS, licence in
//! `crates/susanoo-app/assets/soundfonts/LICENSE-GeneralUser-GS.txt`), so MIDI
//! plays out of the box. A file chosen in Settings → Audio wins over it; when
//! neither is there, MIDI stays silent.
//!
//! The decision is a pure function of the candidates ([`choose`]), so it is
//! testable on the host; [`resolve`] only adds this platform's bundled bank.

use std::path::{Path, PathBuf};

/// Where the bundled bank lives inside the APK's assets. It is read with a
/// relative path through the NDK asset manager (`susanoo-app`'s audio.rs).
#[cfg(target_os = "android")]
const BUNDLED_ASSET: &str = "soundfonts/GeneralUser-GS.sf2";

/// The usual system locations for the bank on the desktop, tried in order
/// after the run-time and build-time `SUSANOO_SOUNDFONT` overrides.
#[cfg(not(target_os = "android"))]
const SYSTEM_SOUNDFONTS: &[&str] = &[
    "/run/current-system/sw/share/soundfonts/GeneralUser-GS.sf2",
    "/usr/local/share/soundfonts/GeneralUser-GS.sf2",
    "/usr/share/soundfonts/GeneralUser-GS.sf2",
    "/usr/share/soundfonts/default.sf2",
];

/// A SoundFont file Susanoo can load.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// The bank the player named in Settings → Audio.
    Custom(PathBuf),
    /// The bank Susanoo ships: a file on the desktop, an APK asset on Android.
    Bundled(PathBuf),
}

impl Source {
    /// What to read: a `.sf2` file, or an asset name on Android.
    pub fn path(&self) -> &Path {
        match self {
            Self::Custom(path) | Self::Bundled(path) => path,
        }
    }

    /// `custom` or `bundled`, as the log line spells it.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Custom(_) => "custom",
            Self::Bundled(_) => "bundled",
        }
    }

    /// The bank's file name, for logs and the settings screen.
    pub fn name(&self) -> String {
        let path = self.path();
        path.file_name().map_or_else(
            || path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        )
    }
}

/// The bank to load: the player's file when it exists, else the bundled one,
/// else nothing (MIDI stays silent).
///
/// A typed path that is not a file falls through rather than failing: a typo
/// should not cost the player MIDI playback.
pub fn choose(custom: Option<&Path>, bundled: Option<PathBuf>) -> Option<Source> {
    custom
        .filter(|path| path.is_file())
        .map(|path| Source::Custom(path.to_path_buf()))
        .or_else(|| bundled.map(Source::Bundled))
}

/// [`choose`] with this platform's bundled bank.
pub fn resolve(custom: Option<&Path>) -> Option<Source> {
    choose(custom, bundled())
}

/// The bundled bank, if this platform has one.
#[cfg(target_os = "android")]
pub fn bundled() -> Option<PathBuf> {
    // Always in the APK: android/build-apk.sh refuses to build without it.
    Some(PathBuf::from(BUNDLED_ASSET))
}

/// The bundled bank, if this platform has one.
#[cfg(not(target_os = "android"))]
pub fn bundled() -> Option<PathBuf> {
    candidates().into_iter().find(|path| path.is_file())
}

/// Desktop search order: the run-time override, then the path Nix baked in at
/// build time, then the usual system locations.
#[cfg(not(target_os = "android"))]
fn candidates() -> Vec<PathBuf> {
    let mut candidates: Vec<PathBuf> = std::env::var_os("SUSANOO_SOUNDFONT")
        .map(PathBuf::from)
        .into_iter()
        .collect();
    if let Some(path) = option_env!("SUSANOO_SOUNDFONT") {
        candidates.push(PathBuf::from(path));
    }
    candidates.extend(SYSTEM_SOUNDFONTS.iter().map(PathBuf::from));
    candidates
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// A unique empty directory under the system temp directory.
    fn temp_dir(tag: &str) -> PathBuf {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "susanoo-soundfont-{}-{tag}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_configured_file_wins_over_the_bundled_bank() {
        let dir = temp_dir("custom-wins");
        let custom = dir.join("mine.sf2");
        let bundled = dir.join("bundled.sf2");
        fs::write(&custom, b"x").unwrap();
        fs::write(&bundled, b"y").unwrap();

        let chosen = choose(Some(&custom), Some(bundled)).unwrap();
        assert_eq!(chosen, Source::Custom(custom.clone()));
        assert_eq!(chosen.kind(), "custom");
        assert_eq!(chosen.name(), "mine.sf2");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_missing_file_falls_back_to_the_bundled_bank() {
        let dir = temp_dir("bundled-fallback");
        let missing = dir.join("typo.sf2");
        let bundled = dir.join("bundled.sf2");
        fs::write(&bundled, b"y").unwrap();

        let chosen = choose(Some(&missing), Some(bundled.clone())).unwrap();
        assert_eq!(chosen, Source::Bundled(bundled));
        assert_eq!(chosen.kind(), "bundled");
        assert_eq!(chosen.name(), "bundled.sf2");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn without_a_file_and_a_bank_there_is_no_midi() {
        let dir = temp_dir("nothing");
        let missing = dir.join("typo.sf2");
        assert_eq!(choose(Some(&missing), None), None);
        assert_eq!(choose(None, None), None);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_bundled_bank_is_readable_or_absent() {
        // On the desktop the devshell points SUSANOO_SOUNDFONT at the packaged
        // bank; on Android the asset name is always returned.
        if let Some(path) = bundled() {
            assert!(!path.as_os_str().is_empty(), "empty bank path");
        }
    }
}
