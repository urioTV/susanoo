//! The trusted, app-owned Ruby preload a frontend may opt into.
//!
//! A game is never written to and never gains a script from its own folder.
//! The one script a frontend may add is its own: a file the *application*
//! ships (PokeDaisy's companion binding, for example), whose path the
//! frontend names before `retro_load_game`. The core reads it once, at load,
//! and hands it to the engine before the game's scripts run.
//!
//! Two ways to name it, both set before `retro_load_game`:
//!
//! - the optional C entry point [`crate::susanoo_libretro_set_preload`], which
//!   an embedding host resolves with `dlsym` (it is not a libretro entry
//!   point);
//! - the `SUSANOO_LIBRETRO_PRELOAD` environment variable, for a host that
//!   cannot resolve extra symbols; the C entry point wins when both are set.
//!
//! The file is read at load (at most [`MAX_BYTES`]), must be regular and UTF-8,
//! and its path is never resolved against the game's folder: only the
//! application's own files are named. A failure is a warning, not a failed
//! load — a game still runs without its companion.
//!
//! The hand-over itself is the engine's opt-in
//! (`susanoo_app::companion::enable_pokedaisy_preload`, the estate the
//! `pokedaisy-companion` feature names): it replaces the launcher's own
//! companion script with the app's, and defines `SusanooCompanionChannel` for
//! it. Without the feature this module reads and reports the file but has
//! nothing to hand it to.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The environment variable a host may use instead of the C entry point.
pub const ENV: &str = "SUSANOO_LIBRETRO_PRELOAD";

/// The largest preload read (bytes). The channel's snapshots are capped at
/// 256 KiB; a script is a few kilobytes, so this is generous.
pub const MAX_BYTES: usize = 1024 * 1024;

static PATH: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Names the file (the C entry point's body). `None` or an empty path clears
/// it. Only the path is kept: the file is read at load.
pub fn set(path: Option<PathBuf>) {
    *PATH.lock().unwrap_or_else(|poison| poison.into_inner()) =
        path.filter(|path| !path.as_os_str().is_empty());
}

/// The path in force: the one the host named, else the environment's.
pub fn path() -> Option<PathBuf> {
    if let Some(path) = PATH
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .clone()
    {
        return Some(path);
    }
    std::env::var_os(ENV).map(PathBuf::from)
}

/// Reads the preload the host named, as text. `None` when none is named or the
/// file cannot be used, with the reason logged (a warning, never fatal).
pub fn source() -> Option<String> {
    let path = path()?;
    read(&path)
        .map_err(|reason| {
            crate::log(
                crate::abi::log_level::WARN,
                &format!("preload: {}: {reason}", path.display()),
            );
            reason
        })
        .ok()
}

/// Reads one preload file: regular, at most [`MAX_BYTES`], UTF-8.
pub fn read(path: &Path) -> Result<String, String> {
    let metadata = std::fs::metadata(path).map_err(|err| err.to_string())?;
    if !metadata.is_file() {
        return Err("not a file".to_string());
    }
    if metadata.len() > MAX_BYTES as u64 {
        return Err(format!("larger than {MAX_BYTES} bytes"));
    }
    let bytes = std::fs::read(path).map_err(|err| err.to_string())?;
    String::from_utf8(bytes).map_err(|_| "not UTF-8 text".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "susanoo-libretro-preload-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_preload_is_read_only_from_a_regular_utf8_file() {
        let dir = temp("read");
        let file = dir.join("app.rb");
        std::fs::write(&file, "SusanooCompanionChannel.install\n").unwrap();
        assert_eq!(read(&file).unwrap(), "SusanooCompanionChannel.install\n");

        assert!(read(&dir).unwrap_err().contains("not a file"));
        assert!(read(&dir.join("missing.rb")).is_err());

        std::fs::write(dir.join("binary.rb"), [0xff, 0xfe, 0x00]).unwrap();
        assert_eq!(read(&dir.join("binary.rb")).unwrap_err(), "not UTF-8 text");

        std::fs::write(dir.join("big.rb"), vec![b'x'; MAX_BYTES + 1]).unwrap();
        assert!(
            read(&dir.join("big.rb"))
                .unwrap_err()
                .contains("larger than")
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// One test, because the slot is process-wide.
    #[test]
    fn the_hosts_path_wins_over_the_environment() {
        set(None);
        // SAFETY: the test controls this process's environment.
        unsafe { std::env::set_var(ENV, "/from/environment.rb") };
        assert_eq!(path(), Some(PathBuf::from("/from/environment.rb")));
        set(Some(PathBuf::from("/from/the/host.rb")));
        assert_eq!(path(), Some(PathBuf::from("/from/the/host.rb")));
        set(Some(PathBuf::new()));
        assert_eq!(
            path(),
            Some(PathBuf::from("/from/environment.rb")),
            "an empty path clears the host's choice, it does not name a file"
        );
        set(None);
        // SAFETY: as above.
        unsafe { std::env::remove_var(ENV) };
        assert_eq!(path(), None);
        assert!(source().is_none());
    }
}
