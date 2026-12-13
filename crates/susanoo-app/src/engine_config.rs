//! The engine settings file a host writes, named by the engine's
//! `--mkxpz-config=` argument.
//!
//! The keys are the ones the engine reads (`susanoo-app`'s `config_host.rs`,
//! upstream mkxp-z's option names). A field left `None` is not written at all,
//! so the engine keeps its own default for it — which is what makes one type
//! serve a libretro core (five keys) and an application (the player's
//! settings) without changing either's file.
//!
//! It is not behind the `wasm-host` feature: the libretro core's **native**
//! runtime writes the same file for `startup_host::run`, and the WASI host
//! writes it for the guest. Only the `susanooDataPath` differs — the host's
//! save directory natively, the guest's writable mount (`/save`) in WASI.
//!
//! The file's content is part of a save state's identity, so a host writes it
//! before it boots a session, and a change to the options invalidates old
//! states deliberately.

use std::fs;
use std::io;
use std::path::Path;

/// The engine options of one game.
#[derive(Clone, Debug, Default)]
pub struct EngineConfig {
    /// The guest path the game's own saves go to (`susanooDataPath`): inside
    /// the writable data mount, never inside the game's folder.
    pub data_path: String,
    pub window_title: Option<String>,
    /// The engine's executable name (`Game`, `Game.exe` without its suffix).
    pub exec_name: Option<String>,
    pub debug_mode: Option<bool>,
    pub display_fps: Option<bool>,
    pub fullscreen: Option<bool>,
    pub vsync: Option<bool>,
    pub sync_to_refresh_rate: Option<bool>,
    pub fixed_aspect_ratio: Option<bool>,
    /// Integer scaling of the picture.
    pub integer_scaling: Option<bool>,
    /// 0 = nearest neighbour, 1 = bilinear.
    pub smooth_scaling: Option<u8>,
    /// The game's own F12-style reset, which a frontend may ask for.
    pub enable_reset: Option<bool>,
}

impl EngineConfig {
    /// A libretro core's settings: the frontend paces, presents and scales the
    /// picture, and the game's own saves land in the writable mount at
    /// `data_path`.
    pub fn libretro(data_path: impl Into<String>) -> Self {
        Self {
            data_path: data_path.into(),
            vsync: Some(false),
            sync_to_refresh_rate: Some(false),
            fixed_aspect_ratio: Some(true),
            enable_reset: Some(true),
            ..Self::default()
        }
    }

    /// Writes the file `--mkxpz-config=` names, making its directory. The
    /// engine reads it once, at start-up.
    pub fn write(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, self.to_json()?)
    }

    /// The settings as the engine reads them: a JSON object of the options
    /// this host sets.
    pub fn to_json(&self) -> io::Result<Vec<u8>> {
        let mut map = serde_json::Map::new();
        let mut text = |key: &str, value: Option<String>| {
            if let Some(value) = value {
                map.insert(key.to_string(), serde_json::Value::String(value));
            }
        };
        text("susanooDataPath", Some(self.data_path.clone()));
        text("windowTitle", self.window_title.clone());
        text("execName", self.exec_name.clone());
        let mut flag = |key: &str, value: Option<bool>| {
            if let Some(value) = value {
                map.insert(key.to_string(), serde_json::Value::Bool(value));
            }
        };
        flag("debugMode", self.debug_mode);
        flag("displayFPS", self.display_fps);
        flag("vsync", self.vsync);
        flag("syncToRefreshrate", self.sync_to_refresh_rate);
        flag("fullscreen", self.fullscreen);
        flag("fixedAspectRatio", self.fixed_aspect_ratio);
        flag("integerScalingActive", self.integer_scaling);
        flag("enableReset", self.enable_reset);
        if let Some(scaling) = self.smooth_scaling {
            map.insert("smoothScaling".to_string(), scaling.into());
        }
        serde_json::to_vec_pretty(&serde_json::Value::Object(map)).map_err(io::Error::other)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_libretro_core_writes_exactly_the_settings_it_always_did() {
        let dir = std::env::temp_dir().join(format!("susanoo-config-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("nested").join("susanoo-libretro.json");
        EngineConfig::libretro("/save").write(&path).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        // The file is hashed into a state's identity: its bytes are a fixture.
        assert_eq!(
            text,
            "{\n  \"enableReset\": true,\n  \"fixedAspectRatio\": true,\n  \
             \"susanooDataPath\": \"/save\",\n  \"syncToRefreshrate\": false,\n  \
             \"vsync\": false\n}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_unset_option_is_left_to_the_engine() {
        let json: serde_json::Value =
            serde_json::from_slice(&EngineConfig::default().to_json().unwrap()).unwrap();
        assert_eq!(json["susanooDataPath"].as_str(), Some(""));
        for key in [
            "windowTitle",
            "execName",
            "debugMode",
            "displayFPS",
            "vsync",
            "syncToRefreshrate",
            "fullscreen",
            "fixedAspectRatio",
            "integerScalingActive",
            "smoothScaling",
            "enableReset",
        ] {
            assert!(json.get(key).is_none(), "{key} must not be written");
        }
    }

    #[test]
    fn a_players_settings_are_written_under_their_engine_names() {
        let config = EngineConfig {
            data_path: "/data".to_string(),
            window_title: Some("Infinite Fusion".to_string()),
            exec_name: Some("Game".to_string()),
            debug_mode: Some(true),
            display_fps: Some(false),
            fullscreen: Some(true),
            vsync: Some(false),
            fixed_aspect_ratio: Some(false),
            integer_scaling: Some(true),
            smooth_scaling: Some(1),
            ..EngineConfig::default()
        };
        let json: serde_json::Value = serde_json::from_slice(&config.to_json().unwrap()).unwrap();
        assert_eq!(json["susanooDataPath"], "/data");
        assert_eq!(json["windowTitle"], "Infinite Fusion");
        assert_eq!(json["execName"], "Game");
        assert_eq!(json["debugMode"], true);
        assert_eq!(json["displayFPS"], false);
        assert_eq!(json["fullscreen"], true);
        assert_eq!(json["fixedAspectRatio"], false);
        assert_eq!(json["integerScalingActive"], true);
        assert_eq!(json["smoothScaling"], 1);
        assert!(json.get("enableReset").is_none());
    }
}
