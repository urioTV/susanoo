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
//! `System.data_directory`).
//!
//! A load resolves the root with [`resolve`]: the host's directory, else the
//! environment's, else `<frontend's save directory>/.susanoo` — and never a
//! directory inside the game's folder, which is refused (with the fallback
//! standing) even when the host named it. The native runtime hands the resolved
//! directory to the engine with [`apply`] before the start-up reads it; the
//! WASI guest gets it as its `/data` mount. Nothing is written into the game's
//! folder either way.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The environment variable a host may use instead of the C entry point.
pub const ENV: &str = "SUSANOO_LIBRETRO_DATA_DIR";

/// The directory a load falls back to inside the frontend's save directory
/// when the host named none.
const FALLBACK: &str = ".susanoo";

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
///
/// The environment variable gets the same rule as the C setter: a relative
/// path is refused with a warning, because the engine changes the process's
/// working directory to the game's folder and the working directory must never
/// decide where the engine writes.
pub fn configured() -> Option<PathBuf> {
    if let Some(dir) = slot().clone() {
        return Some(dir);
    }
    let dir = std::env::var_os(ENV)
        .map(PathBuf::from)
        .filter(|dir| !dir.as_os_str().is_empty())?;
    if !dir.is_absolute() {
        crate::log(
            crate::abi::log_level::WARN,
            &format!(
                "data: {ENV}={} is not an absolute path; the engine's files go under the \
                 frontend's save directory instead",
                dir.display()
            ),
        );
        return None;
    }
    Some(dir)
}

/// The data root one load uses: the host's (or the environment's) directory,
/// else `<save>/.susanoo`. A directory inside the game's folder is refused with
/// a warning — nothing may be written into a game — and the fallback stands.
///
/// The directory is not created here: the runtime that owns the engine makes
/// it (and hands it over) before the start-up reads it. Both ways of naming it
/// are absolute by the time this sees them.
pub fn resolve(game: &Path, save: &Path) -> PathBuf {
    let fallback = save.join(FALLBACK);
    let Some(dir) = configured() else {
        return fallback;
    };
    if inside(&dir, game) {
        crate::log(
            crate::abi::log_level::WARN,
            &format!(
                "data: {} is inside the game's folder; the engine's files go under {}",
                dir.display(),
                fallback.display()
            ),
        );
        return fallback;
    }
    dir
}

/// Whether `dir` is (or would be made) inside the game's folder. A directory
/// that does not exist yet is judged by its nearest existing ancestor.
fn inside(dir: &Path, game: &Path) -> bool {
    let Ok(game) = game.canonicalize() else {
        return false;
    };
    dir.ancestors()
        .find_map(|ancestor| ancestor.canonicalize().ok())
        .is_some_and(|ancestor| ancestor.starts_with(&game))
}

/// Hands the resolved directory to the engine (`set_data_dir_override`), or
/// gives the environment's root back. Called before the engine's start-up
/// reads the path cache, the save identities or the settings file: only the
/// native runtime reaches the engine, the WASI guest gets the mount instead.
#[cfg(feature = "native-runtime")]
pub fn apply(dir: Option<PathBuf>) {
    susanoo_core::settings::set_data_dir_override(dir);
}

/// Gives the engine's data root back to its environment default, once the
/// engine's thread is gone (the core is being let go of).
///
/// The directory the **frontend named stays**: a runtime that can boot again
/// (`wasm-runtime`) would otherwise silently fall back to `<save>/.susanoo`
/// for its second game, although the host named its directory once, before the
/// first `retro_load_game`. Only [`crate::susanoo_libretro_set_data_dir`] with
/// a null path forgets the host's choice.
pub fn release_engine() {
    #[cfg(feature = "native-runtime")]
    apply(None);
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
        std::fs::canonicalize(&dir).unwrap()
    }

    /// A relative directory is refused with a warning: the working directory
    /// must never decide where the engine writes. The C entry point and the
    /// environment variable get the same rule.
    #[test]
    fn a_relative_path_is_refused() {
        // SAFETY: this test controls the process's environment (the other data
        // directory tests run in their own processes under nextest).
        unsafe { std::env::remove_var(ENV) };
        set(Some(PathBuf::from("susanoo-data")));
        assert_eq!(configured(), None);
        // SAFETY: as above.
        unsafe { std::env::set_var(ENV, "relative-data") };
        assert_eq!(
            configured(),
            None,
            "a relative environment value is refused too"
        );
        // SAFETY: as above.
        unsafe { std::env::remove_var(ENV) };
        set(None);
    }

    /// The directory the host names is the engine's data root, and clearing it
    /// gives the environment's answer back. One test: the slot is process-wide.
    #[cfg(feature = "native-runtime")]
    #[test]
    fn a_hosts_directory_is_the_engines_data_root_until_it_is_cleared() {
        let dir = temp("root");
        let engine = dir.join("engine");
        let game = dir.join("game");
        let save = dir.join("save");
        std::fs::create_dir_all(&game).unwrap();
        std::fs::create_dir_all(&save).unwrap();
        // SAFETY: this test controls the process's environment (no other test
        // of this binary changes it).
        unsafe { std::env::remove_var(ENV) };

        set(None);
        assert_eq!(
            resolve(&game, &save),
            save.join(FALLBACK),
            "no directory named: the frontend's save directory"
        );
        assert!(susanoo_core::settings::data_dir().ends_with("susanoo"));

        set(Some(engine.clone()));
        assert_eq!(resolve(&game, &save), engine.clone());
        apply(Some(resolve(&game, &save)));
        assert_eq!(susanoo_core::settings::data_dir(), engine);
        assert_eq!(
            susanoo_core::pathcache::default_cache_dir(),
            engine.join("cache").join("paths"),
            "the path cache is under the host's directory"
        );
        assert_eq!(
            susanoo_core::settings::default_path(),
            engine.join("settings.json")
        );

        // A directory inside the game is refused: a game is never written to.
        set(Some(game.join("susanoo")));
        assert_eq!(resolve(&game, &save), save.join(FALLBACK));

        // Letting the engine's root go gives the environment's back, and the
        // frontend's named directory stays: a reusable runtime boots a second
        // game in this process and the host named it once.
        set(Some(engine.clone()));
        apply(Some(engine.clone()));
        assert_eq!(susanoo_core::settings::data_dir(), engine);
        release_engine();
        assert!(susanoo_core::settings::data_dir().ends_with("susanoo"));
        assert_eq!(
            configured(),
            Some(engine),
            "the frontend's directory outlives the engine's root"
        );

        set(None);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The environment is the other way in, and gets the same absolute-path
    /// rule; the C entry point wins when both are set.
    #[test]
    fn the_environment_is_used_when_the_host_names_nothing() {
        let dir = temp("env");
        // SAFETY: as above.
        unsafe { std::env::set_var(ENV, "relative-data") };
        set(None);
        assert_eq!(configured(), None, "a relative value names nothing");
        // SAFETY: as above.
        unsafe { std::env::set_var(ENV, dir.join("from-env")) };
        assert_eq!(configured(), Some(dir.join("from-env")));
        set(Some(dir.join("from-host")));
        assert_eq!(configured(), Some(dir.join("from-host")));
        set(None);
        // SAFETY: as above.
        unsafe { std::env::remove_var(ENV) };
        assert_eq!(configured(), None);
        std::fs::remove_dir_all(&dir).ok();
    }
}
