package dev.susanoo.app.engine

/**
 * Which surfaces take touches while the game is paused: the pure rules behind
 * the pause overlay, so the JVM tests can state them.
 *
 * While paused the pad is still drawn beneath the pause window (dimmed by the
 * scrim, as the legacy captures show it), but it takes no touch: the overlay
 * blocks the picture and the pad beneath the window, and the window's own
 * buttons are the only pointer targets. The host drops game input while paused
 * (`EngineHost.setGamePaused`), so nothing reaches the game either way.
 */
object PauseInput {
    /** The pad is drawn in these phases (the picker and a foreign panel keep it off). */
    fun padDrawn(
        phase: EnginePhase,
        padOnMainScreen: Boolean,
        pickerOpen: Boolean,
    ): Boolean = (phase == EnginePhase.RUNNING || phase == EnginePhase.PAUSED) && padOnMainScreen && !pickerOpen

    /** Whether the blocking layer sits over the picture and the pad (below the pause window). */
    fun blocksPicture(phase: EnginePhase): Boolean = phase == EnginePhase.PAUSED

    /**
     * Whether the pad is drawn but inert: the pause window is up. It claims no
     * touch and is hidden from accessibility, and the pause overlay's scrim is
     * what dims it — not a second opacity the pad applies on top.
     */
    fun padInert(phase: EnginePhase): Boolean = phase == EnginePhase.PAUSED

    /**
     * Whether the pad is in the accessibility tree: when it is drawn and not blocked.
     * While the pause blocks the picture the pad is hidden from accessibility too.
     */
    fun padAccessible(
        phase: EnginePhase,
        padDrawn: Boolean,
    ): Boolean = padDrawn && !blocksPicture(phase)
}
