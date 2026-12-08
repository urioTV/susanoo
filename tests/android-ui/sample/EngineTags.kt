// A snapshot of the `EngineTags` object in
// engine/kotlin/dev/susanoo/app/engine/EngineScreen.kt at 6d780bf (the legacy pause
// window: Paused, Continue, Controls, Hide/Show pad, Back to library; Controls
// holds the fast-forward chips, the editor and Back). tests/android-ui does not change the engine screen; it reads this
// list to know the handles, and selftest.sh checks the scripts against it (and
// against the real file when it is in the tree).
package dev.susanoo.app.engine

object EngineTags {
    const val ROOT = "engine-root"
    const val SURFACE = "engine-surface"
    const val STARTING = "engine-starting"
    const val STARTING_STAGE = "engine-starting-stage"
    const val PAUSE = "engine-pause"
    const val CONTINUE = "engine-pause-continue"
    const val SPEEDS = "engine-pause-speeds"
    const val LEAVE = "engine-pause-leave"
    const val ERROR = "engine-error"
    const val ERROR_MESSAGE = "engine-error-message"
    const val ERROR_LEAVE = "engine-error-leave"
    const val IME = "engine-ime"
    const val SHORTCUTS = "engine-pause-shortcuts"
    const val TOGGLE_PAD = "engine-pause-toggle-pad"
    const val CONTROLS = "engine-pause-controls"
    const val CONTROLS_SHORTCUTS = "engine-pause-controls-shortcuts"
    const val CONTROLS_BACK = "engine-pause-controls-back"

    /** One speed chip: `engine-pause-speed-1x`, `-2x`, ... */
    fun speed(label: String): String = "engine-pause-speed-$label"
}
