package dev.susanoo.app.data

import java.io.File

/**
 * Where Susanoo keeps its own files on Android, derived from the app's
 * `filesDir` exactly as the native side derives them:
 *
 * - `crates/susanoo-app/src/host.rs` (`prepare_android_storage`) sets `HOME`
 *   to `filesDir` and `XDG_DATA_HOME` to `filesDir/data`;
 * - `crates/susanoo-core/src/settings.rs` puts the settings under
 *   `$XDG_CONFIG_HOME/susanoo` or, since nothing sets that on Android, under
 *   `$HOME/.config/susanoo`;
 * - the library, the session and the per-game saves live under
 *   `$XDG_DATA_HOME/susanoo`.
 *
 * Game folders are never written to: they hold the player's games, and every
 * file Susanoo keeps is in [filesDir] instead.
 */
class SusanooPaths(val filesDir: File) {
    /** `filesDir/.config/susanoo`. */
    val configDir: File = File(filesDir, ".config/susanoo")

    /** `filesDir/.config/susanoo/settings.json`. */
    val settingsFile: File = File(configDir, SETTINGS_FILE_NAME)

    /** `filesDir/data/susanoo`. */
    val dataDir: File = File(File(filesDir, "data"), "susanoo")

    /** `filesDir/data/susanoo/game-library.json`. */
    val libraryFile: File = File(dataDir, LIBRARY_FILE_NAME)

    /** `filesDir/data/susanoo/library-session.json`. */
    val sessionFile: File = File(dataDir, SESSION_FILE_NAME)

    /** `filesDir/data/susanoo/pad-presets.json`: the on-screen pad's settings (`dev.susanoo.app.controls`). */
    val padPresetsFile: File = File(dataDir, PAD_PRESETS_FILE_NAME)

    /** `filesDir/data/susanoo/saves`: one folder per game, see [GameScanner]. */
    val savesDir: File = File(dataDir, "saves")

    /** `filesDir/data/susanoo/covers`: one cached cover per game, `<id>.png`. */
    val coversDir: File = File(dataDir, "covers")
}

/** Settings file name, as `settings.rs` names it. */
const val SETTINGS_FILE_NAME = "settings.json"

/** Library file name, as `library.rs` names it. */
const val LIBRARY_FILE_NAME = "game-library.json"

/** Pad settings file name, as `pad_presets::default_path` names it. */
const val PAD_PRESETS_FILE_NAME = "pad-presets.json"

/** Session file name, as `session.rs` names it. */
const val SESSION_FILE_NAME = "library-session.json"
