//! The engine's share of the application settings file.
//!
//! The file (`settings.json` in the app's config directory) is the host
//! application's: it keeps the library, the view and the pad there. This
//! module reads the part the engine needs — [`LaunchSettings`], the parameters
//! a game is started with — and nothing else; unknown fields are ignored, so
//! the host may add, rename and drop its own without ever breaking the engine.
//!
//! The engine never writes the file. A missing file means the default launch
//! settings, which is what a fresh install has.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::engine::LaunchSettings;

/// Settings file name.
pub const SETTINGS_FILE: &str = "settings.json";

/// Settings format version. A file from a newer application is refused rather
/// than half-read.
pub const SETTINGS_VERSION: u32 = 1;

/// The engine's settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    /// Format version.
    #[serde(default = "default_version")]
    pub version: u32,
    /// Engine launch parameters.
    #[serde(default)]
    pub launch: LaunchSettings,
}

fn default_version() -> u32 {
    SETTINGS_VERSION
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: SETTINGS_VERSION,
            launch: LaunchSettings::default(),
        }
    }
}

impl Settings {
    /// Loads the settings; a missing file yields the defaults.
    pub fn load(path: &Path) -> Result<Self, SettingsError> {
        if !path.is_file() {
            return Ok(Self::default());
        }

        let text = fs::read_to_string(path)?;
        let settings: Self = serde_json::from_str(&text)?;

        if settings.version > SETTINGS_VERSION {
            return Err(SettingsError::UnsupportedVersion(settings.version));
        }

        Ok(settings)
    }

    /// Saves the settings atomically (the tests use it; the host application
    /// owns the file in a real run).
    pub fn save(&self, path: &Path) -> Result<(), SettingsError> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }

        let text = serde_json::to_string_pretty(self)?;
        let temporary = path.with_extension("json.tmp");

        fs::write(&temporary, text)?;
        fs::rename(&temporary, path)?;

        Ok(())
    }
}

/// Errors from settings operations.
#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    /// File system problem.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// The file is not valid JSON.
    #[error("settings parse error: {0}")]
    Json(#[from] serde_json::Error),
    /// The file comes from a newer version of the application.
    #[error("unsupported settings version: {0}")]
    UnsupportedVersion(u32),
}

/// The user's home directory, when the environment names one.
fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

/// A data directory the embedding host chose, instead of the environment's.
///
/// The Android application sets `HOME` and `XDG_DATA_HOME` from its `Context`
/// before the engine starts (`susanoo-app`'s `host::prepare_android_storage_in`).
/// A libretro core has no `Context` and must not write into the game's folder,
/// so its frontend names the directory here instead (`susanoo_libretro_set_data_dir`,
/// `docs/libretro.md`). `None` — the default — leaves the environment's answer
/// exactly as it was.
static OVERRIDE: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

fn override_dir() -> Option<PathBuf> {
    OVERRIDE
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .clone()
}

/// Names the directory Susanoo keeps its own files in, or (`None`) goes back to
/// the environment. The directory *is* the data directory: the path cache is
/// `<dir>/cache/paths`, the game save identities are `<dir>/saves/<game>-<id>`
/// and the settings file is `<dir>/settings.json`. Everything else about the
/// layout is unchanged.
///
/// Called by an embedding host before the engine starts (the libretro core);
/// the application uses the environment and never sets this.
pub fn set_data_dir_override(dir: Option<PathBuf>) {
    *OVERRIDE.lock().unwrap_or_else(|poison| poison.into_inner()) = dir;
}

/// Default settings file path.
pub fn default_path() -> PathBuf {
    if let Some(dir) = override_dir() {
        return dir.join(SETTINGS_FILE);
    }
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| home_dir().map(|home| home.join(".config")))
        .unwrap_or_else(|| PathBuf::from("."));

    base.join("susanoo").join(SETTINGS_FILE)
}

/// Directory for working data (run directories, the path cache).
pub fn data_dir() -> PathBuf {
    if let Some(dir) = override_dir() {
        return dir;
    }
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| home_dir().map(|home| home.join(".local").join("share")))
        .unwrap_or_else(|| PathBuf::from("."));

    base.join("susanoo")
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
    fn missing_file_gives_defaults() {
        let dir = temp_dir("set");
        let settings = Settings::load(&dir.join("missing.json")).unwrap();
        assert_eq!(settings, Settings::default());
        assert!(settings.launch.vsync, "vsync is on by default");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn roundtrip_preserves_the_launch_settings() {
        let dir = temp_dir("setrt");
        let path = dir.join(SETTINGS_FILE);

        let mut settings = Settings::default();
        settings.launch.debug = true;
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path).unwrap(), settings);

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn newer_version_is_rejected() {
        let dir = temp_dir("setver");
        let path = dir.join(SETTINGS_FILE);
        fs::write(&path, r#"{"version": 99}"#).unwrap();

        let error = Settings::load(&path).unwrap_err();
        assert!(matches!(error, SettingsError::UnsupportedVersion(99)));

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_hosts_own_fields_are_read_around() {
        // Exactly what the host application writes: the library, the view, the
        // pad and the second screen live in the same file, and none of it may
        // cost the engine its launch settings.
        let dir = temp_dir("sethost");
        let path = dir.join(SETTINGS_FILE);
        fs::write(
            &path,
            r#"{"version":1,"scan_roots":["/gry"],"scan_depth":7,"sort":"title_asc",
                "view":"grid","display_mode":"single","fast_forward_multiplier":5,
                "launch":{"vsync":false,"debug":true}}"#,
        )
        .unwrap();
        let settings = Settings::load(&path).unwrap();
        assert!(!settings.launch.vsync);
        assert!(settings.launch.debug);

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn ambilight_defaults_to_on_and_preserves_an_explicit_off() {
        let dir = temp_dir("setambilight");
        let path = dir.join(SETTINGS_FILE);

        assert!(Settings::load(&path).unwrap().launch.ambilight);
        for legacy in [
            r#"{"version":1,"scan_depth":4}"#,
            r#"{"version":1,"scan_depth":4,"launch":{"vsync":false}}"#,
        ] {
            fs::write(&path, legacy).unwrap();
            assert!(Settings::load(&path).unwrap().launch.ambilight);
        }

        let mut settings = Settings::default();
        settings.launch.ambilight = false;
        settings.save(&path).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains(r#""ambilight": false"#), "{text}");
        assert!(!Settings::load(&path).unwrap().launch.ambilight);

        fs::remove_dir_all(&dir).unwrap();
    }

    /// The override is process-wide: the tests that read the default paths
    /// take turns, so an override another test set cannot change their answer.
    fn override_turn() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        LOCK.lock().unwrap_or_else(|poison| poison.into_inner())
    }

    #[test]
    fn default_paths_are_absolute_or_dot() {
        let _turn = override_turn();
        assert!(override_dir().is_none(), "the tests leave no override set");
        let config = default_path();
        assert!(config.ends_with(SETTINGS_FILE));
        assert!(config.to_string_lossy().contains("susanoo"));

        let data = data_dir();
        assert!(data.ends_with("susanoo"));
    }

    /// The host's directory replaces the environment's for every file Susanoo
    /// keeps, and clearing it gives the environment's answer back: a libretro
    /// core has no `Context`, and its data must never land in the game folder.
    #[test]
    fn an_override_is_the_data_directory_and_clears_back() {
        let _turn = override_turn();
        let dir = temp_dir("override");
        let game = dir.join("game");
        fs::create_dir_all(&game).unwrap();

        set_data_dir_override(Some(dir.join("engine")));
        let engine = dir.join("engine");
        assert_eq!(data_dir(), engine, "the data directory itself");
        assert_eq!(default_path(), engine.join(SETTINGS_FILE));
        assert_eq!(
            crate::pathcache::default_cache_dir(),
            engine.join("cache").join("paths")
        );
        assert!(
            crate::engine::game_data_dir(&game).starts_with(engine.join("saves")),
            "the save identity is under the host's directory"
        );

        set_data_dir_override(None);
        assert!(data_dir().ends_with("susanoo"), "the environment's answer");
        assert!(default_path().ends_with(SETTINGS_FILE));
        fs::remove_dir_all(&dir).unwrap();
    }
}
