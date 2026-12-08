//! The directory the engine keeps its own files in, named by the frontend.
//!
//! The engine keeps a path cache, run directories, save identities and the
//! settings file under a data root (`susanoo_core::settings::data_dir`). The
//! Android application sets that root from its `Context` (HOME and
//! `XDG_DATA_HOME`, `host::prepare_android_storage_in`); a libretro core has no
//! `Context`, and without a root the engine falls back to the working
//! directory — which, on the libretro path, is the **game's folder**. That is
//! the bug this fixes: `<game>/susanoo/cache/paths/<hash>.paths` appeared next
//! to the game.
//!
//! So the frontend may name the directory, before `retro_load_game`:
//!
//! - the optional C entry point [`crate::susanoo_libretro_set_data_dir`],
//!   resolved with `dlsym` by a host that can (it is not a libretro entry
//!   point);
//! - the `SUSANOO_LIBRETRO_DATA_DIR` environment variable, for a host that
//!   cannot; the C entry point wins when both are set.
//!
//! The path must be absolute, and it *is* the data directory: the path cache
//! is `<dir>/cache/paths`, the save identities are `<dir>/saves/<game>-<id>`
//! and the settings file is `<dir>/settings.json` (a game's own **saves** are
//! separate and stay in the frontend's save directory,
//! `System.data_directory`). With neither set the engine's environment default
//! stands, exactly as on the desktop harness. Nothing is written into the
//! game's folder either way.

use std::path::PathBuf;
use std::sync::Mutex;

/// The environment variable a host may use instead of the C entry point.
pub const ENV: &str = "SUSANOO_LIBRETRO_DATA_DIR";

static DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

fn slot() -> std::sync::MutexGuard<'static, Option<PathBuf>> {
    DIR.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// Names the directory (the C entry point's body). A null or empty path clears
/// the choice; a relative one is refused (the working directory must never
/// decide where the engine writes) with the reason logged.
pub fn set(dir: Option<PathBuf>) {
    match dir.filter(|dir| !dir.as_os_str().is_empty()) {
        Some(dir) if !dir.is_absolute() => {
            crate::log(
                crate::abi::log_level::WARN,
                &format!(
                    "data: {} is not an absolute path; the engine keeps its environment's data root",
                    dir.display()
                ),
            );
            *slot() = None;
        }
        dir => *slot() = dir,
    }
}

/// The directory in force: the one the host named, else the environment's.
pub fn configured() -> Option<PathBuf> {
    if let Some(dir) = slot().clone() {
        return Some(dir);
    }
    std::env::var_os(ENV)
        .map(PathBuf::from)
        .filter(|dir| !dir.as_os_str().is_empty())
}

/// Hands the chosen directory to the engine, before it starts. Answers the
/// directory in force (the engine's own when the host named none or the
/// directory cannot be made), with the reason logged.
pub fn apply() -> Option<PathBuf> {
    let dir = configured()?;
    if !dir.is_absolute() {
        crate::log(
            crate::abi::log_level::WARN,
            &format!(
                "data: {} is not an absolute path; the engine keeps its environment's data root",
                dir.display()
            ),
        );
        return None;
    }
    if let Err(err) = std::fs::create_dir_all(&dir) {
        crate::log(
            crate::abi::log_level::WARN,
            &format!(
                "data: cannot use {} ({err}); the engine keeps its environment's data root",
                dir.display()
            ),
        );
        return None;
    }
    susanoo_core::settings::set_data_dir_override(Some(dir.clone()));
    crate::log(
        crate::abi::log_level::WARN,
        &format!("data: the engine's files go under {}", dir.display()),
    );
    Some(dir)
}

/// Back to the environment's root (the core is being let go of).
pub fn clear() {
    susanoo_core::settings::set_data_dir_override(None);
    *slot() = None;
}

/// Whether a directory is the engine's data root right now, for the tests.
#[cfg(test)]
pub fn in_force(expected: &std::path::Path) -> bool {
    susanoo_core::settings::data_dir() == expected
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "susanoo-libretro-data-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The directory the host names is the engine's data root, and clearing it
    /// gives the environment's answer back. One test: the slot is process-wide.
    #[test]
    fn a_hosts_directory_is_the_engines_data_root_until_it_is_cleared() {
        let dir = temp("root");
        let engine = dir.join("engine");
        // SAFETY: this test controls the process's environment (no other test
        // of this binary changes it).
        unsafe { std::env::remove_var(ENV) };

        clear();
        assert!(
            apply().is_none(),
            "no directory named: the environment's root"
        );
        assert!(susanoo_core::settings::data_dir().ends_with("susanoo"));

        set(Some(engine.clone()));
        assert_eq!(apply(), Some(engine.clone()));
        assert!(in_force(&engine));
        assert_eq!(
            susanoo_core::pathcache::default_cache_dir(),
            engine.join("cache").join("paths"),
            "the path cache is under the host's directory"
        );
        assert_eq!(
            susanoo_core::settings::default_path(),
            engine.join("settings.json")
        );

        clear();
        assert!(susanoo_core::settings::data_dir().ends_with("susanoo"));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A relative path is refused: the working directory is the game's folder
    /// on the libretro path, and it must never decide where the engine writes.
    #[test]
    fn a_relative_path_is_refused_and_the_environment_stays() {
        let dir = temp("relative");
        // SAFETY: as above.
        unsafe { std::env::remove_var(ENV) };
        clear();
        set(Some(PathBuf::from("susanoo-data")));
        assert!(apply().is_none());
        assert!(susanoo_core::settings::data_dir().ends_with("susanoo"));

        // The environment variable is the other way in, and gets the same
        // absolute-path rule.
        // SAFETY: as above.
        unsafe { std::env::set_var(ENV, "relative-data") };
        assert_eq!(configured(), Some(PathBuf::from("relative-data")));
        assert!(apply().is_none());
        // SAFETY: as above.
        unsafe { std::env::set_var(ENV, dir.join("from-env")) };
        assert_eq!(apply(), Some(dir.join("from-env")));
        assert!(in_force(&dir.join("from-env")));
        // The C setter wins over the environment.
        set(Some(dir.join("from-host")));
        assert_eq!(apply(), Some(dir.join("from-host")));
        clear();
        // SAFETY: as above.
        unsafe { std::env::remove_var(ENV) };
        std::fs::remove_dir_all(&dir).ok();
    }
}
