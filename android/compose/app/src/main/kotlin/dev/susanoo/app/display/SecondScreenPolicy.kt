package dev.susanoo.app.display

import dev.susanoo.app.data.DisplayMode

/*
 * The second screen's policy, as plain Kotlin: which mode, what the panel
 * shows, where the on-screen pad lives, and what a lost panel falls back to.
 * It is a port of `susanoo_core::dual::Panel` (crates/susanoo-core/src/dual.rs),
 * which this replaces for the Compose build; the Rust copy stays until the
 * cutover. Nothing here touches Android: the adapter ([SecondScreenController])
 * carries out [PanelStep]s and reports back what the platform did.
 *
 * Time is a plain number of milliseconds on the caller's monotonic clock, so
 * the whole state machine is tested on the JVM.
 *
 * Rules (the same as the Rust policy):
 * - [DisplayMode.AUTO] wants a panel while the app is in front; [DisplayMode.SINGLE]
 *   never does. A failure does not clear the want: it delays the next attempt
 *   (bounded backoff), so the panel comes back on its own without a hot loop.
 * - The library and a game's start-up show a static background; nothing on the
 *   panel is interactive there.
 * - A running game shows the controls. The on-screen pad is on the panel only
 *   when the player switched it there; otherwise it stays on the main screen.
 * - Losing the panel (dismissed, display gone, refused, app in background) falls
 *   back to one screen: the pad returns to the main screen.
 */

/** The application's phase: the three the window has. */
enum class DisplayPhase {
    /** The library and its settings. */
    LIBRARY,

    /** A game is starting; its first frame is not up. */
    STARTING,

    /** The engine presents; the game owns the main screen. */
    GAME,
}

/** The panel's presentation, as the platform reports it. */
enum class SurfaceState {
    /** No presentation (or it is gone). */
    ABSENT,

    /** Asked for; the platform has not put its first frame up yet. */
    REQUESTED,

    /** Its first frame is up: the panel is live and may take touches. */
    LIVE,
}

/** What the panel draws. */
enum class PanelView {
    /** Nothing: there is no panel, or it is not live. */
    OFF,

    /** A static background: the library and a game's start-up. */
    BACKGROUND,

    /** The game's controls, with the pad when the switch puts it there. */
    CONTROLS,
}

/** What the adapter should do about the platform presentation now. */
enum class PanelStep {
    /** Ask the platform for a presentation (the retry is due). */
    SHOW,

    /** Take the presentation down. */
    HIDE,

    /** Nothing to do. */
    KEEP,
}

/** The bounded retry delay after failed attempts. */
object DisplayBackoff {
    private val STEPS_MS = longArrayOf(2_000L, 5_000L, 15_000L, 60_000L, 300_000L)

    /**
     * How long to wait before attempt number [failures] (1-based): short at
     * first, then far apart, capped at five minutes. Same table as
     * `susanoo_core::dual::backoff_ms`.
     */
    fun delayMs(failures: Int): Long {
        val index = (failures - 1).coerceIn(0, STEPS_MS.lastIndex)
        return STEPS_MS[index]
    }
}

/**
 * The panel's policy and its last known state. Single-threaded: the adapter
 * calls it from the main thread only.
 */
class SecondScreenPolicy(mode: DisplayMode = DisplayMode.AUTO) {
    var mode: DisplayMode = mode
        private set

    var phase: DisplayPhase = DisplayPhase.LIBRARY
        private set

    var surface: SurfaceState = SurfaceState.ABSENT
        private set

    /** The application is in the foreground. */
    var foreground: Boolean = true
        private set

    /** The player switched the on-screen pad to the panel. */
    var padOnPanel: Boolean = false
        private set

    /** The platform offers touch at all; false turns the pad off everywhere. */
    var padAvailable: Boolean = true
        private set

    /** Bumped for every presentation the adapter attaches; callbacks carry it back. */
    var generation: Long = 0L
        private set

    /** Consecutive failed attempts. */
    var failures: Int = 0
        private set

    /** The earliest time another attempt may be made; `null` means "at once". */
    var retryAt: Long? = null
        private set

    /** A panel is wanted: the mode allows one and the app is in front. */
    fun wanted(): Boolean = mode == DisplayMode.AUTO && foreground

    fun retryReady(now: Long): Boolean = retryAt.let { at -> at == null || now >= at }

    /** Milliseconds until the next attempt, or `null` when nothing is pending. */
    fun retryInMs(now: Long): Long? {
        if (!wanted() || surface != SurfaceState.ABSENT) return null
        val at = retryAt ?: return null
        return if (at > now) at - now else null
    }

    /** What the adapter should do now. */
    fun step(now: Long): PanelStep =
        when {
            wanted() && surface == SurfaceState.ABSENT && retryReady(now) -> PanelStep.SHOW
            !wanted() && surface != SurfaceState.ABSENT -> PanelStep.HIDE
            else -> PanelStep.KEEP
        }

    /** What the panel draws; only a live panel is presented as live. */
    fun view(): PanelView {
        if (surface != SurfaceState.LIVE) return PanelView.OFF
        return when (phase) {
            DisplayPhase.LIBRARY, DisplayPhase.STARTING -> PanelView.BACKGROUND
            DisplayPhase.GAME -> PanelView.CONTROLS
        }
    }

    /**
     * What to draw this frame, including the frame before the panel is live.
     * A requested panel shows the background (not interactive) while its first
     * frame is pending.
     */
    fun drawing(): PanelView =
        when (surface) {
            SurfaceState.LIVE -> view()
            SurfaceState.REQUESTED -> if (wanted()) PanelView.BACKGROUND else PanelView.OFF
            SurfaceState.ABSENT -> PanelView.OFF
        }

    /** The pad is on the panel: live, a game is up, and the player switched it there. */
    fun padOnSecondScreen(): Boolean =
        surface == SurfaceState.LIVE && phase == DisplayPhase.GAME && padOnPanel && padAvailable

    /** The main window draws the on-screen pad: exactly one screen ever does. */
    fun padOnMainScreen(): Boolean = padAvailable && !padOnSecondScreen()

    /** The pad switch is shown: a game on a live panel. */
    fun padSwitchVisible(): Boolean =
        phase == DisplayPhase.GAME && surface == SurfaceState.LIVE && padAvailable

    /** The settings changed. Choosing Auto again is a fresh attempt. */
    fun setMode(next: DisplayMode): Boolean {
        if (mode == next) return false
        mode = next
        if (next == DisplayMode.AUTO) retryNow()
        return true
    }

    fun setPhase(next: DisplayPhase): Boolean {
        if (phase == next) return false
        phase = next
        return true
    }

    /** Back in front (true) is a fresh signal; going to the background loses the panel. */
    fun setForeground(inFront: Boolean): Boolean {
        if (foreground == inFront) return false
        foreground = inFront
        if (inFront) retryNow() else loseSurface()
        return true
    }

    fun setPadAvailable(available: Boolean) {
        padAvailable = available
        if (!available) padOnPanel = false
    }

    /** The player flipped the pad switch; refused unless a game is on a live panel. */
    fun togglePad(): Boolean {
        if (surface != SurfaceState.LIVE || phase != DisplayPhase.GAME) return false
        padOnPanel = !padOnPanel
        return true
    }

    /** A new generation for the presentation about to be attached. */
    fun nextGeneration(): Long {
        generation += 1
        return generation
    }

    /** The platform accepted the request; the first frame is pending. */
    fun surfaceRequested() {
        if (surface == SurfaceState.ABSENT) surface = SurfaceState.REQUESTED
    }

    /** The presentation of [gen] put its first frame up. False for a stale generation. */
    fun surfaceLive(gen: Long): Boolean {
        if (gen != generation) return false
        surface = SurfaceState.LIVE
        failures = 0
        retryAt = null
        return true
    }

    /** The panel is gone (no failure counted here; see [attemptFailed]). */
    fun loseSurface(): Boolean {
        if (surface == SurfaceState.ABSENT) return false
        surface = SurfaceState.ABSENT
        padOnPanel = false
        return true
    }

    /** [loseSurface] for [gen] only: a callback from a replaced presentation changes nothing. */
    fun loseSurfaceIf(gen: Long): Boolean = gen == generation && loseSurface()

    /**
     * An attempt failed (no display, a refusal, a presentation that was lost).
     * Schedules the next attempt with the bounded backoff; while no panel is
     * wanted there is no retry at all.
     */
    fun attemptFailed(now: Long) {
        surface = SurfaceState.ABSENT
        padOnPanel = false
        failures += 1
        retryAt = if (wanted()) now + DisplayBackoff.delayMs(failures) else null
    }

    /** Something that may bring the panel back changed: the displays, the foreground, the mode. */
    fun retryNow() {
        failures = 0
        retryAt = null
    }
}
