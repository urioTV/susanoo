// A snapshot of `GameControlsTags` in
// engine/kotlin/dev/susanoo/app/engine/GameControlsOverlay.kt at
// agent/game-controls 3ba8513 (the controls are wired into the game activity:
// pad, Extra Keys bar, picker, panel, shortcut editor). tests/android-ui does
// not change the engine screen; it reads this list to know the handles, and
// selftest.sh checks the suites against it (and against the real file when it
// is in the tree).
package dev.susanoo.app.engine

object GameControlsTags {
    /** The overlay's root: no pointer input, so the picture under it is never blocked. */
    const val ROOT = "game-controls-root"

    /** The on-screen pad's area. */
    const val PAD = "game-controls-pad"

    /** The Extra Keys bar's area. */
    const val EXTRA_KEYS = "game-controls-extra-keys"

    /** The fast-forward picker (modal) and its parts. */
    const val PICKER = "game-controls-speed-picker"
    const val PICKER_CANCEL = "game-controls-speed-picker-cancel"

    /** One picker choice: `game-controls-speed-picker-2x` … `-5x`. */
    fun pickerOption(multiplier: Int): String = "game-controls-speed-picker-${multiplier}x"

    /** The second screen's speed row, `1x` to `5x`. */
    const val PANEL_SPEEDS = "game-controls-panel-speeds"

    /** One panel speed: `game-controls-panel-speed-1x` … `-5x`. */
    fun panelSpeed(multiplier: Int): String = "game-controls-panel-speed-${multiplier}x"

    /** The panel's keyboard key (label `KEY`). */
    const val PANEL_KEYBOARD = "game-controls-panel-keyboard"

    /** The on-screen pad when it is on the second screen. */
    const val PANEL_PAD = "game-controls-panel-pad"

    /** The shortcut editor's area (the pause menu's `SHORTCUTS`). */
    const val SHORTCUTS_EDITOR = "engine-shortcuts"
}

