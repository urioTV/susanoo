//! The mkxp-z engine Susanoo runs inside its own process.
//!
//! Susanoo is one application: it owns the window, the interface and input,
//! and hands the window to its own start-up when a game starts. This module
//! only describes *what* to run:
//!
//! - which folder holds the game,
//! - which settings Susanoo imposes on the engine.
//!
//! Settings travel as a JSON file passed with `--mkxpz-config=`. The engine
//! merges it over the game's own `mkxp.json` and the user's, so Susanoo never
//! writes into a game folder.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::entry::GameEntry;

/// File Susanoo writes its engine settings to, in the per-game run directory.
pub const ENGINE_CONFIG_FILE: &str = "susanoo-engine.json";

/// Engine settings shared by all games.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchSettings {
    /// Engine debug mode (`debugMode`).
    #[serde(default)]
    pub debug: bool,
    /// FPS counter in the game window (`displayFPS`).
    #[serde(default)]
    pub display_fps: bool,
    /// Vertical sync (`vsync`).
    #[serde(default = "default_true")]
    pub vsync: bool,
    /// Fullscreen (`fullscreen`); the desktop window only.
    #[serde(default)]
    pub fullscreen: bool,
    /// Keep the picture's aspect ratio (`fixedAspectRatio`).
    #[serde(default = "default_true")]
    pub fixed_aspect_ratio: bool,
    /// Scale by whole numbers so pixels stay square (`integerScalingActive`).
    /// Only useful when the window is a large multiple of the game's size.
    #[serde(default)]
    pub pixel_perfect: bool,
    /// Smooth the upscale (`smoothScaling`); off keeps pixel art crisp.
    #[serde(default)]
    pub smooth_scaling: bool,
    /// Fill the letterbox and pillarbox bars with a soft, low-frequency glow in
    /// the game's own colours ("ambilight"). Off keeps the bars black: the old
    /// picture and the cheapest one. The engine never sees this key; the
    /// host's presenter reads it from the same settings file.
    #[serde(default = "default_true")]
    pub ambilight: bool,
    /// SoundFont (`.sf2`) for MIDI music. Susanoo's own mixer reads it; the
    /// engine never sees it. Without one, MIDI files stay silent.
    #[serde(default)]
    pub soundfont: Option<PathBuf>,
    /// Music volume (BGM, BGS, ME), 0..=100.
    #[serde(default = "full_volume")]
    pub music_volume: u8,
    /// Sound effect volume, 0..=100.
    #[serde(default = "full_volume")]
    pub effects_volume: u8,
}

fn default_true() -> bool {
    true
}

fn full_volume() -> u8 {
    100
}

impl Default for LaunchSettings {
    fn default() -> Self {
        Self {
            debug: false,
            display_fps: false,
            vsync: true,
            fullscreen: false,
            fixed_aspect_ratio: true,
            pixel_perfect: false,
            smooth_scaling: false,
            ambilight: true,
            soundfont: None,
            music_volume: 100,
            effects_volume: 100,
        }
    }
}

/// Why a game cannot be started.
#[derive(Debug, thiserror::Error)]
pub enum LaunchError {
    /// The game folder is gone.
    #[error("game folder does not exist: {0}")]
    MissingGame(PathBuf),
    /// File system problem.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// The configuration could not be built.
    #[error("configuration serialisation error: {0}")]
    Json(#[from] serde_json::Error),
}

/// Everything the host needs to run one game.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameLaunch {
    /// Folder holding `Game.ini`; becomes the engine's working directory.
    pub game_dir: PathBuf,
    /// Susanoo's settings for the engine (`--mkxpz-config=`).
    pub config_path: PathBuf,
    /// Title for the window.
    pub title: String,
}

impl GameLaunch {
    /// Engine arguments, after `argv[0]`.
    pub fn engine_arguments(&self) -> Vec<String> {
        vec![
            format!("--mkxpz-game-folder={}", self.game_dir.display()),
            format!("--mkxpz-config={}", self.config_path.display()),
        ]
    }
}

/// Prepares a launch in the app's run directory, keyed by the game's stable
/// path identity rather than trusting an ID read from an imported library.
pub fn prepare_in_data_dir(
    settings: &LaunchSettings,
    game: &GameEntry,
    data_dir: &Path,
) -> Result<GameLaunch, LaunchError> {
    let identity = game_data_dir_in(data_dir, &game.path);
    let name = identity.file_name().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "invalid game identity")
    })?;
    prepare_in(settings, game, &data_dir.join("runs").join(name), &identity)
}

/// Prepares a launch: checks the game and writes the engine settings into
/// `run_dir`.
pub fn prepare(
    settings: &LaunchSettings,
    game: &GameEntry,
    run_dir: &Path,
) -> Result<GameLaunch, LaunchError> {
    prepare_in(settings, game, run_dir, &game_data_dir(&game.path))
}

fn prepare_in(
    settings: &LaunchSettings,
    game: &GameEntry,
    run_dir: &Path,
    data_path: &Path,
) -> Result<GameLaunch, LaunchError> {
    if !game.path.is_dir() {
        return Err(LaunchError::MissingGame(game.path.clone()));
    }

    fs::create_dir_all(run_dir)?;
    fs::create_dir_all(data_path)?;
    let config_path = run_dir.join(ENGINE_CONFIG_FILE);
    let json = serde_json::to_string_pretty(&build_config(settings, game, data_path))?;
    fs::write(&config_path, json)?;

    Ok(GameLaunch {
        game_dir: game.path.clone(),
        // The engine changes directory before reading it: keep it absolute.
        config_path: fs::canonicalize(&config_path).unwrap_or(config_path),
        title: game.display_title(),
    })
}

/// Returns the stable app-owned save directory for the game at `game_path`.
///
/// The name is the sanitised folder name plus a short hash of the canonical
/// path. The folder name is used rather than the displayed title: the title
/// can be read from the game's files or renamed by the player, and a name that
/// changed with it would move the saves away from the game.
pub fn game_data_dir(game_path: &Path) -> PathBuf {
    game_data_dir_in(&crate::settings::data_dir(), game_path)
}

fn game_data_dir_in(data_dir: &Path, game_path: &Path) -> PathBuf {
    let canonical = fs::canonicalize(game_path).unwrap_or_else(|_| game_path.to_path_buf());
    let folder = game_path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let safe_name: String = folder
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                ch
            } else {
                '-'
            }
        })
        .take(48)
        .collect();
    let safe_name = safe_name.trim_matches('-');
    let safe_name = if safe_name.is_empty() {
        "game"
    } else {
        safe_name
    };
    let hash = crate::entry::stable_id(&canonical);
    data_dir
        .join("saves")
        .join(format!("{}-{}", safe_name, &hash[..8]))
}

/// Builds Susanoo's engine settings for a game.
///
/// The keys are the ones upstream mkxp-z reads (`src/config.cpp`).
pub fn build_config(
    settings: &LaunchSettings,
    game: &GameEntry,
    data_path: &Path,
) -> serde_json::Value {
    let mut map = serde_json::Map::new();

    map.insert(
        "susanooDataPath".to_string(),
        serde_json::Value::String(data_path.to_string_lossy().into_owned()),
    );
    map.insert(
        "windowTitle".to_string(),
        serde_json::Value::String(game.display_title()),
    );

    if let Some(executable) = &game.executable
        && let Some(stem) = executable.file_stem()
    {
        map.insert(
            "execName".to_string(),
            serde_json::Value::String(stem.to_string_lossy().into_owned()),
        );
    }

    map.insert("debugMode".to_string(), settings.debug.into());
    map.insert("displayFPS".to_string(), settings.display_fps.into());
    map.insert("vsync".to_string(), settings.vsync.into());
    map.insert("fullscreen".to_string(), settings.fullscreen.into());
    map.insert(
        "fixedAspectRatio".to_string(),
        settings.fixed_aspect_ratio.into(),
    );
    map.insert(
        "integerScalingActive".to_string(),
        settings.pixel_perfect.into(),
    );
    // 0 = nearest neighbour, 1 = bilinear.
    map.insert(
        "smoothScaling".to_string(),
        serde_json::Value::from(u8::from(settings.smooth_scaling)),
    );

    serde_json::Value::Object(map)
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

    fn game_dir(dir: &Path) -> GameEntry {
        let game = dir.join("Gra");
        fs::create_dir_all(&game).unwrap();
        fs::write(game.join("Game.exe"), b"MZ").unwrap();

        let mut entry = GameEntry::new(&game);
        entry.title = "Testowa Gra".to_string();
        entry.executable = Some(game.join("Game.exe"));
        entry
    }

    #[test]
    fn a_vanished_game_folder_is_an_error() {
        let dir = temp_dir("gone");
        let error = prepare(
            &LaunchSettings::default(),
            &GameEntry::new(dir.join("missing")),
            &dir.join("run"),
        )
        .unwrap_err();

        assert!(matches!(error, LaunchError::MissingGame(_)));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn per_game_data_paths_are_stable_distinct_and_outside_games() {
        let dir = temp_dir("data-paths");
        let first = game_dir(&dir);
        let second = dir.join("Inna Gra");
        let same_name_elsewhere = dir.join("elsewhere").join("Gra");
        fs::create_dir_all(&second).unwrap();
        fs::create_dir_all(&same_name_elsewhere).unwrap();

        let first_path = game_data_dir(&first.path);
        assert_eq!(first_path, game_data_dir(&first.path));
        assert_ne!(first_path, game_data_dir(&second));
        assert_ne!(first_path, game_data_dir(&same_name_elsewhere));
        assert!(!first_path.starts_with(&first.path));
        assert!(first_path.ends_with(format!(
            "Gra-{}",
            &crate::entry::stable_id(&fs::canonicalize(&first.path).unwrap())[..8]
        )));

        let mut renamed = first.clone();
        renamed.title = "Zmieniony tytuł".to_owned();
        assert_eq!(game_data_dir(&renamed.path), first_path);

        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn configuration_contains_upstream_keys() {
        let dir = temp_dir("cfg");
        let game = game_dir(&dir);
        let settings = LaunchSettings {
            debug: true,
            display_fps: true,
            vsync: false,
            ..Default::default()
        };

        let data_path = temp_dir("data").join("saves/game-12345678");
        let config = build_config(&settings, &game, &data_path);

        assert_eq!(
            config["susanooDataPath"].as_str().unwrap(),
            data_path.to_str().unwrap()
        );
        assert_eq!(config["windowTitle"].as_str().unwrap(), "Testowa Gra");
        assert_eq!(config["execName"].as_str().unwrap(), "Game");
        assert!(config["debugMode"].as_bool().unwrap());
        assert!(config["displayFPS"].as_bool().unwrap());
        assert!(!config["vsync"].as_bool().unwrap());
        // The game folder is an argument, not a setting.
        assert!(config.get("gameFolder").is_none());

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn graphics_settings_reach_the_engine() {
        let dir = temp_dir("gfx");
        let game = game_dir(&dir);
        let settings = LaunchSettings {
            pixel_perfect: true,
            smooth_scaling: true,
            fixed_aspect_ratio: false,
            ..Default::default()
        };

        let config = build_config(&settings, &game, &temp_dir("data").join("game"));

        assert_eq!(config["integerScalingActive"], true);
        assert_eq!(config["smoothScaling"], 1);
        assert_eq!(config["fixedAspectRatio"], false);

        let defaults = build_config(
            &LaunchSettings::default(),
            &game,
            &temp_dir("config").join("data"),
        );
        assert_eq!(defaults["integerScalingActive"], false);
        assert_eq!(defaults["smoothScaling"], 0);
        assert_eq!(defaults["fixedAspectRatio"], true);

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn explicit_data_root_owns_new_saves_and_run_config() {
        let dir = temp_dir("app-data");
        let game_dir = dir.join("Game");
        let app_data = dir.join("files/data/susanoo");
        fs::create_dir(&game_dir).unwrap();
        let game = GameEntry::new(&game_dir);
        let launch = prepare_in_data_dir(&LaunchSettings::default(), &game, &app_data).unwrap();
        let config: serde_json::Value =
            serde_json::from_slice(&fs::read(&launch.config_path).unwrap()).unwrap();
        let save = PathBuf::from(config["susanooDataPath"].as_str().unwrap());
        assert!(save.starts_with(app_data.join("saves")) && save.is_dir());
        assert_eq!(save.file_name(), game_data_dir(&game_dir).file_name());
        assert!(launch.config_path.starts_with(app_data.join("runs")));
        assert_eq!(game_dir.read_dir().unwrap().count(), 0);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn prepare_writes_settings_outside_the_game_folder() {
        let dir = temp_dir("prep");
        let game = game_dir(&dir);
        let run_dir = dir.join("run");

        let launch = prepare(&LaunchSettings::default(), &game, &run_dir).unwrap();

        assert_eq!(launch.game_dir, game.path);
        assert!(launch.config_path.is_absolute());
        assert!(
            launch
                .config_path
                .starts_with(fs::canonicalize(&run_dir).unwrap())
        );
        assert!(!game.path.join(ENGINE_CONFIG_FILE).exists());

        let written = fs::read_to_string(&launch.config_path).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&written).unwrap();
        assert_eq!(parsed["windowTitle"].as_str().unwrap(), "Testowa Gra");
        assert_eq!(
            parsed["susanooDataPath"].as_str().unwrap(),
            game_data_dir(&game.path).to_str().unwrap()
        );

        let arguments = launch.engine_arguments();
        assert!(arguments[0].starts_with("--mkxpz-game-folder="));
        assert!(arguments[1].starts_with("--mkxpz-config="));

        // The save directory lives in the user's data dir, not under `dir`.
        fs::remove_dir_all(game_data_dir(&game.path)).unwrap();
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn old_settings_with_an_engine_path_still_load() {
        let old = r#"{"engine":"/opt/mkxp-z/mkxp-z","debug":true}"#;
        let settings: LaunchSettings = serde_json::from_str(old).unwrap();
        assert!(settings.debug);
        assert!(settings.vsync);
    }
}
