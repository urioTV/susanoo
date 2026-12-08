package dev.susanoo.app.engine

import dev.susanoo.app.controls.ControlsSession
import dev.susanoo.app.controls.PadPresets
import dev.susanoo.app.controls.PadPresetsStore
import dev.susanoo.app.controls.ShortcutProfile
import dev.susanoo.app.controls.ShortcutsStore
import dev.susanoo.app.data.Settings
import dev.susanoo.app.data.StoreException
import dev.susanoo.app.data.SusanooPaths
import java.io.File

/**
 * What one running game's controls start from: the stored pad settings, the
 * game's own shortcut profile, and the fast-forward state. Read once per game;
 * a store that cannot be read gives its defaults and a notice, and is never
 * written over.
 */
class GameControlsSetup private constructor(
    val presets: PadPresets,
    val shortcuts: ShortcutProfile,
    /** The game's data directory the engine computed, or null: no per-game shortcuts. */
    val gameDataDir: File?,
    /** The game's shortcut file, when there is a data directory. */
    val shortcutsStore: ShortcutsStore?,
    val fastForward: FastForward,
    /** Why something was read as its default (empty when everything loaded). */
    val notices: List<String>,
) {
    /** The game's one session, started from the loaded settings and profile. */
    val session: ControlsSession = ControlsSession(presets, shortcuts)

    companion object {
        /**
         * [gameDataDir] is what `EngineHost.gameDataDir` answered for the game.
         * [explicitSpeeds] is the launcher's fast-forward list (`EXTRA_FAST_FORWARD`),
         * or null: the launcher's list is the policy and wins over the defaults.
         */
        fun load(
            paths: SusanooPaths,
            gameDataDir: File?,
            settings: Settings,
            explicitSpeeds: List<Float>?,
            log: (String) -> Unit = {},
        ): GameControlsSetup {
            val notices = mutableListOf<String>()
            val presets =
                try {
                    PadPresetsStore(paths.padPresetsFile).load()
                } catch (error: StoreException) {
                    notices += "pad settings: not read (${error::class.java.simpleName}); defaults in use, nothing written"
                    PadPresets.defaults()
                }
            val store = gameDataDir?.let { ShortcutsStore.inGameDataDir(it) }
            val leaf = gameDataDir?.name ?: "-"
            val shortcuts =
                if (store == null) {
                    log("shortcuts: no data directory for this game")
                    ShortcutProfile()
                } else {
                    try {
                        store.load().also { log("shortcuts: loaded ${it.shortcuts.size} for $leaf") }
                    } catch (error: StoreException) {
                        notices += "shortcuts: not read (${error::class.java.simpleName}) for $leaf; none in use, nothing written"
                        ShortcutProfile()
                    }
                }
            // Every notice is also a log line: the harness reads the same text the player's
            // device would show as a notice, and a corrupt file is never silent.
            notices.forEach(log)
            val options = SpeedPolicy.pickerOptions(explicitSpeeds)
            val start = SpeedPolicy.startingMultiplier(settings.fastForwardMultiplier, options)
            return GameControlsSetup(
                presets = presets,
                shortcuts = shortcuts,
                gameDataDir = gameDataDir,
                shortcutsStore = store,
                fastForward = FastForward(start, options),
                notices = notices,
            )
        }
    }
}
