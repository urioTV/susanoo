package dev.susanoo.app.launcher

import android.content.Intent
import dev.susanoo.app.engine.GameActivity

/** A game to start: its folder and the title to show in the engine's window. */
data class GameLaunch(val gamePath: String, val title: String)

/**
 * The explicit intent to the engine activity (`:engine` process). The component
 * is named by class, so the launcher needs no compile-time dependency on it.
 * The extra names are the engine's own constants (`GameActivity`), in the same
 * module; a JVM test pins their literal values.
 */
object EngineIntent {
    const val ENGINE_ACTIVITY = "dev.susanoo.app.engine.GameActivity"
    /** The engine's own constants (same module): the launcher cannot drift from them. */
    const val EXTRA_GAME_DIR = GameActivity.EXTRA_GAME_DIR
    const val EXTRA_GAME_TITLE = GameActivity.EXTRA_GAME_TITLE

    /**
     * Opt-in debug mode of the engine (a Boolean). The launcher sends it only
     * on the debug direct path, after a debuggable build accepted a game folder;
     * the engine honours it only when it is debuggable too.
     */
    const val EXTRA_DEBUG_CONTROLS = GameActivity.EXTRA_DEBUG_CONTROLS

    /**
     * The extras of a launch, as plain values. A normal launch sends exactly
     * the game folder and title; [debugControls] adds the debug flag only when
     * it is true, so a normal launch never carries it.
     */
    fun extras(game: GameLaunch, debugControls: Boolean = false): Map<String, Any> {
        val extras = linkedMapOf<String, Any>(
            EXTRA_GAME_DIR to game.gamePath,
            EXTRA_GAME_TITLE to game.title,
        )
        if (debugControls) extras[EXTRA_DEBUG_CONTROLS] = true
        return extras
    }

    fun create(packageName: String, game: GameLaunch, debugControls: Boolean = false): Intent {
        val intent = Intent().setClassName(packageName, ENGINE_ACTIVITY)
        for ((key, value) in extras(game, debugControls)) {
            when (value) {
                is Boolean -> intent.putExtra(key, value)
                is String -> intent.putExtra(key, value)
            }
        }
        return intent
    }
}

/**
 * The checks run again just before the engine is started, so a refusal does
 * not depend on the caller having checked. Pure: the Android facts come in as
 * arguments and the JVM tests cover every branch.
 */
object EngineGuard {
    /**
     * Why the engine must not be started, or `null` when it may be. [engineExported]
     * is the manifest's answer for `GameActivity` (`null`: no such activity in
     * this build). [debuggable] is the application's `FLAG_DEBUGGABLE`, read at
     * the moment of the launch.
     */
    fun refusal(engineExported: Boolean?, debuggable: Boolean, debugControls: Boolean): String? = when {
        engineExported == null -> ENGINE_MISSING
        engineExported -> "The game engine activity is exported in this build; refusing to start it."
        debugControls && !debuggable -> "Debug controls are only honoured in a debuggable build."
        else -> null
    }

    /**
     * Whether the debug flag may be forwarded: only on the debug direct path,
     * for a game folder that was accepted, in a debuggable build, and only when
     * the intent asked for it.
     */
    fun forwardDebugControls(requested: Boolean, accepted: Boolean, debuggable: Boolean): Boolean =
        requested && accepted && debuggable

    const val ENGINE_MISSING =
        "The game engine is not in this build: no activity for dev.susanoo.app.engine.GameActivity."
}
