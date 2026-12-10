//! The Android launch as the guest sees it: the mounts, the engine settings and
//! the Ruby tree's cache.
//!
//! The native engine is handed host paths and enters the game's folder itself
//! (`crate::engine::run`: `--mkxpz-game-folder=<host>`, `--mkxpz-config=<host>`,
//! then `set_current_dir`). A WASI guest has none of that: it sees only the
//! directories its host preopens, so the launch has to be translated once, here,
//! and both backends must mean the same game:
//!
//! * `/game` — the game's folder, **read-only always** (`wasm_host::Mounts`
//!   refuses a writable game mount): a game never writes into its own folder,
//!   whatever the host allows elsewhere;
//! * `/data` — the application's run directory for this game
//!   (`<data>/runs/<id>`, the one `prepare_launch` already wrote), writable:
//!   the engine's own caches and the settings file below;
//! * `/save` — the game's own save directory, `engine::game_data_dir`, which is
//!   the directory the native engine and the launcher already use: a save
//!   written by one backend is found by the other;
//! * `/usr` — the pinned Ruby tree, which the shared layer extracts (never the
//!   game's folder, [`Plan::cache`] is the application's own data root).
//!
//! The settings file is a second file beside the native run's
//! `susanoo-engine.json`, because its keys are the guest's paths (`/save`) and
//! not the host's: writing the host paths into it would point the engine at a
//! directory its sandbox does not have.

use std::fs;
use std::path::{Path, PathBuf};

use susanoo_core::engine::GameLaunch;
use susanoo_core::settings::Settings;

use crate::wasm_host::{EngineConfig, Options, Stdlib};

/// The engine settings file this backend writes into the run directory.
const CONFIG_NAME: &str = "susanoo-wasm-engine.json";
/// The guest path of the game's own saves.
const SAVE_MOUNT: &str = "/save";
/// The file the guest reads as its settings: `/data` is the run directory.
const CONFIG_GUEST_PATH: &str = "/data/susanoo-wasm-engine.json";

/// One game as the guest will see it.
#[derive(Debug)]
pub(super) struct Plan {
    game: PathBuf,
    data: PathBuf,
    saves: PathBuf,
    config: PathBuf,
    /// The engine argument naming [`Plan::config`] inside the guest.
    flag: String,
    /// The host directory the pinned Ruby tree is extracted into (and reused
    /// from, one extraction per archive).
    cache: PathBuf,
}

impl Plan {
    /// The plan for a prepared launch, with the Ruby tree cached under the
    /// application's own data root.
    pub(super) fn prepare(launch: &GameLaunch, settings: &Settings) -> Result<Self, String> {
        let cache = susanoo_core::settings::data_dir().join("wasm");
        Self::prepare_in(launch, settings, &cache)
    }

    /// The plan with an explicit cache root (tests, and anything that owns its
    /// own directories).
    pub(super) fn prepare_in(
        launch: &GameLaunch,
        settings: &Settings,
        cache: &Path,
    ) -> Result<Self, String> {
        let game = canonical_dir(&launch.game_dir, "the game folder")?;
        let run_dir = launch.config_path.parent().ok_or_else(|| {
            format!(
                "the launch names no run directory: {}",
                launch.config_path.display()
            )
        })?;
        create_dir(run_dir, "the run directory")?;
        let data = canonical_dir(run_dir, "the run directory")?;
        let saves = susanoo_core::engine::game_data_dir(&game);
        create_dir(&saves, "the saves directory")?;
        let saves = canonical_dir(&saves, "the saves directory")?;
        // The guest mounts them side by side; one inside another would expose
        // the same files twice, the game's folder among them.
        separate(&game, "the game folder", &data, "the run directory")?;
        separate(&game, "the game folder", &saves, "the saves directory")?;
        separate(&data, "the run directory", &saves, "the saves directory")?;

        let config = data.join(CONFIG_NAME);
        engine_settings(launch, settings)
            .write(&config)
            .map_err(|error| format!("cannot write {}: {error}", config.display()))?;
        create_dir(cache, "the Ruby cache")?;

        Ok(Self {
            game,
            data,
            saves,
            config,
            flag: format!("--mkxpz-config={CONFIG_GUEST_PATH}"),
            cache: cache.to_path_buf(),
        })
    }

    /// The engine's command line after `--mkxpz-game-folder=/game`: the guest
    /// path of the settings file.
    pub(super) fn arguments(&self) -> Vec<String> {
        vec![self.flag.clone()]
    }

    /// What the shared layer boots from: the mounts, the settings file and the
    /// engine's command line.
    pub(super) fn options<'a>(&'a self, stdlib: Stdlib) -> Options<'a> {
        Options {
            game: &self.game,
            data: &self.data,
            saves: Some(&self.saves),
            stdlib,
            config: &self.config,
            // The Android application ships no Ruby preload of its own; the
            // companion channel is the guest's (`wasm_host::companion`).
            preload: None,
            arguments: self.arguments(),
        }
    }

    /// The game's folder, mounted read-only at `/game`.
    pub(super) fn game(&self) -> &Path {
        &self.game
    }

    /// The application's run directory, mounted writable at `/data`.
    pub(super) fn data(&self) -> &Path {
        &self.data
    }

    /// The game's own saves directory, mounted writable at `/save`.
    pub(super) fn saves(&self) -> &Path {
        &self.saves
    }

    /// The Ruby tree's cache root, the application's own directory.
    pub(super) fn cache(&self) -> &Path {
        &self.cache
    }
}

/// The engine settings a standalone Android host gives the guest: the same
/// file the native backend writes (`susanoo_core::engine::build_config`), with
/// the guest's own paths.
///
/// The host paces and presents the picture, so the engine neither presents nor
/// syncs to a refresh rate; the scaling options are the player's, and the
/// game's own F12-style reset stays reachable.
fn engine_settings(launch: &GameLaunch, settings: &Settings) -> EngineConfig {
    EngineConfig {
        data_path: SAVE_MOUNT.to_string(),
        window_title: Some(launch.title.clone()).filter(|title| !title.trim().is_empty()),
        vsync: Some(false),
        sync_to_refresh_rate: Some(false),
        fixed_aspect_ratio: Some(settings.launch.fixed_aspect_ratio),
        integer_scaling: Some(settings.launch.pixel_perfect),
        smooth_scaling: Some(u8::from(settings.launch.smooth_scaling)),
        display_fps: Some(settings.launch.display_fps),
        debug_mode: Some(settings.launch.debug),
        enable_reset: Some(true),
        ..EngineConfig::default()
    }
}

fn create_dir(path: &Path, what: &str) -> Result<(), String> {
    fs::create_dir_all(path)
        .map_err(|error| format!("cannot make {what} {}: {error}", path.display()))
}

fn canonical_dir(path: &Path, what: &str) -> Result<PathBuf, String> {
    let canonical =
        fs::canonicalize(path).map_err(|error| format!("{what} {}: {error}", path.display()))?;
    if !canonical.is_dir() {
        return Err(format!(
            "{what} is not a directory: {}",
            canonical.display()
        ));
    }
    Ok(canonical)
}

/// Refuses two mounts where one is inside the other.
fn separate(a: &Path, a_name: &str, b: &Path, b_name: &str) -> Result<(), String> {
    if a.starts_with(b) || b.starts_with(a) {
        return Err(format!(
            "{a_name} ({}) and {b_name} ({}) must be separate directories",
            a.display(),
            b.display()
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static COUNTER: AtomicU32 = AtomicU32::new(0);

    fn temp_dir(tag: &str) -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "susanoo-wasm-launch-{}-{tag}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A game folder and the launch `prepare_launch` would have made for it.
    fn fixture(dir: &Path) -> (GameLaunch, Settings) {
        let game = dir.join("Game");
        fs::create_dir_all(game.join("Data")).unwrap();
        fs::write(game.join("Game.ini"), b"[Game]\nTitle=Fixture\n").unwrap();
        let run = dir.join("runs").join("Game-1a2b3c4d");
        fs::create_dir_all(&run).unwrap();
        let config = run.join("susanoo-engine.json");
        fs::write(&config, b"{}").unwrap();
        (
            GameLaunch {
                game_dir: game,
                config_path: config,
                title: "Fixture".to_string(),
            },
            Settings::default(),
        )
    }

    #[test]
    fn the_launch_becomes_the_guests_four_mounts() {
        let dir = temp_dir("mounts");
        let (launch, settings) = fixture(&dir);
        let cache = dir.join("cache");
        let plan = Plan::prepare_in(&launch, &settings, &cache).expect("a plan");

        assert_eq!(plan.game(), fs::canonicalize(&launch.game_dir).unwrap());
        assert_eq!(
            plan.data(),
            fs::canonicalize(dir.join("runs/Game-1a2b3c4d")).unwrap()
        );
        // The saves directory is the engine's own, exactly what the native
        // backend and the launcher use, and outside the game's folder.
        assert_eq!(
            plan.saves(),
            fs::canonicalize(susanoo_core::engine::game_data_dir(plan.game())).unwrap()
        );
        assert!(!plan.saves().starts_with(plan.game()));
        assert_eq!(
            plan.saves().parent().and_then(Path::file_name),
            Some(std::ffi::OsStr::new("saves"))
        );
        assert!(plan.cache().is_dir());
        // The settings file is in the writable mount, never in the game's.
        assert_eq!(plan.config, plan.data.join(CONFIG_NAME));
        assert!(!plan.config.starts_with(plan.game()));

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_engine_reads_the_guests_paths_not_the_hosts() {
        let dir = temp_dir("config");
        let (launch, settings) = fixture(&dir);
        let plan = Plan::prepare_in(&launch, &settings, &dir.join("cache")).unwrap();
        let json: serde_json::Value =
            serde_json::from_slice(&fs::read(&plan.config).unwrap()).unwrap();

        // The game's saves go to the mount, not to a host path the sandbox
        // does not have.
        assert_eq!(json["susanooDataPath"], SAVE_MOUNT);
        assert_eq!(json["windowTitle"], "Fixture");
        // The host paces and presents; the engine neither presents nor syncs.
        assert_eq!(json["vsync"], false);
        assert_eq!(json["syncToRefreshrate"], false);
        assert_eq!(json["enableReset"], true);
        assert!(
            json.get("execName").is_none(),
            "the engine probes the folder"
        );

        // The engine's command line names the file inside the writable mount.
        assert_eq!(
            plan.arguments(),
            vec![format!("--mkxpz-config={CONFIG_GUEST_PATH}")]
        );

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_players_scaling_settings_reach_the_engine() {
        let dir = temp_dir("settings");
        let (launch, mut settings) = fixture(&dir);
        settings.launch.pixel_perfect = true;
        settings.launch.smooth_scaling = true;
        settings.launch.fixed_aspect_ratio = false;
        settings.launch.display_fps = true;
        let plan = Plan::prepare_in(&launch, &settings, &dir.join("cache")).unwrap();
        let json: serde_json::Value =
            serde_json::from_slice(&fs::read(&plan.config).unwrap()).unwrap();

        assert_eq!(json["integerScalingActive"], true);
        assert_eq!(json["smoothScaling"], 1);
        assert_eq!(json["fixedAspectRatio"], false);
        assert_eq!(json["displayFPS"], true);

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_mount_inside_another_is_refused() {
        let dir = temp_dir("overlap");
        let (mut launch, settings) = fixture(&dir);
        // A run directory inside the game's folder: the guest would see the
        // game twice, once writable.
        let inner = launch.game_dir.join("run");
        fs::create_dir_all(&inner).unwrap();
        launch.config_path = inner.join("susanoo-engine.json");
        fs::write(&launch.config_path, b"{}").unwrap();
        let error = Plan::prepare_in(&launch, &settings, &dir.join("cache"))
            .expect_err("overlapping mounts");
        assert!(error.contains("must be separate"), "{error}");

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_missing_game_folder_is_a_reason_not_a_panic() {
        let dir = temp_dir("missing");
        let (mut launch, settings) = fixture(&dir);
        launch.game_dir = dir.join("gone");
        let error =
            Plan::prepare_in(&launch, &settings, &dir.join("cache")).expect_err("no game folder");
        assert!(error.contains("the game folder"), "{error}");
        assert!(error.contains("gone"), "{error}");
        fs::remove_dir_all(&dir).unwrap();
    }
}
