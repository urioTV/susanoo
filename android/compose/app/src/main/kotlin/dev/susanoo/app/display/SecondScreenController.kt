package dev.susanoo.app.display

import android.content.Context
import android.hardware.display.DisplayManager
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import android.view.Display
import androidx.compose.runtime.Composable
import androidx.compose.runtime.State
import androidx.compose.runtime.mutableStateOf
import dev.susanoo.app.data.DisplayMode

/**
 * The second screen, for one activity: the platform side of [SecondScreenPolicy].
 *
 * It owns one [SecondScreenPresentation] at a time, on the first usable
 * non-default display ([DisplayChoice]), and carries out the policy's steps.
 * It never touches the main window, the game's surface or the engine: a panel
 * that comes or goes changes nothing on the main screen, and the game keeps
 * running. When the panel is lost, the pad goes back to the main screen
 * ([PanelSnapshot.padOnMainScreen]) and the host draws it there.
 *
 * Host wiring (the activity calls these; see `display/README.md`):
 * - [start] in `onCreate`/`onStart` (listens for displays);
 * - [setForeground] true/false in `onResume`/`onPause`;
 * - [setMode] when the Settings choice changes;
 * - [setPhase] with the library, starting or game phase;
 * - [setPadAvailable] from the host's touch capability;
 * - [stop] in `onDestroy`.
 * - [snapshot] is read by the host to decide where the on-screen pad is drawn.
 *
 * Main thread only. Retries use the main looper's handler, never a loop.
 */
class SecondScreenController(
    private val context: Context,
    private val controls: @Composable (PanelControls) -> Unit,
    private val background: PanelContent = { SecondScreenBackdrop() },
    private val log: (String) -> Unit = { Log.i(TAG, it) },
) {
    private val handler = Handler(Looper.getMainLooper())
    private val displayManager =
        context.getSystemService(Context.DISPLAY_SERVICE) as DisplayManager
    private val policy = SecondScreenPolicy()

    private var panel: SecondScreenPresentation? = null
    private var panelDisplayId = Display.INVALID_DISPLAY
    private var panelGeneration = 0L
    private var listening = false

    private val snapshotState = mutableStateOf(PanelSnapshot())

    /** What the panel and the host should show now. Read it from composition or the main thread. */
    val snapshot: State<PanelSnapshot> get() = snapshotState

    private val retry = Runnable { reconcile() }
    private val liveDeadline = Runnable { onLiveDeadline() }

    private val displayListener =
        object : DisplayManager.DisplayListener {
            override fun onDisplayAdded(displayId: Int) = displaysChanged()

            override fun onDisplayChanged(displayId: Int) = displaysChanged()

            override fun onDisplayRemoved(displayId: Int) {
                if (displayId == panelDisplayId) {
                    panelGone(panelGeneration, "display $displayId removed")
                }
                displaysChanged()
            }
        }

    /** Starts listening for displays and brings the panel up to date. */
    fun start() {
        requireMain()
        if (!listening) {
            displayManager.registerDisplayListener(displayListener, handler)
            listening = true
        }
        reconcile()
    }

    /** Takes the panel down and stops listening. Call once, when the activity is destroyed. */
    fun stop() {
        requireMain()
        if (listening) {
            displayManager.unregisterDisplayListener(displayListener)
            listening = false
        }
        handler.removeCallbacks(retry)
        releasePanel()
        policy.loseSurface()
        publish()
    }

    /** The activity is in front (true) or not (false). Leaving it releases the panel. */
    fun setForeground(inFront: Boolean) {
        requireMain()
        if (!inFront) {
            // The platform takes the presentation down with the activity; release
            // it here so the policy and the window agree before the next step.
            releasePanel()
        }
        if (policy.setForeground(inFront)) reconcile()
    }

    /** The Settings choice: [DisplayMode.AUTO] wants a panel, [DisplayMode.SINGLE] never does. */
    fun setMode(mode: DisplayMode) {
        requireMain()
        if (policy.setMode(mode)) reconcile()
    }

    /** The application's phase; it decides what the panel draws. */
    fun setPhase(phase: DisplayPhase) {
        requireMain()
        if (policy.setPhase(phase)) reconcile()
    }

    /** Whether the platform offers touch at all. False turns the pad off on every screen. */
    fun setPadAvailable(available: Boolean) {
        requireMain()
        policy.setPadAvailable(available)
        reconcile()
    }

    /**
     * The player flipped the pad switch: the on-screen pad moves between the
     * main screen and the panel. Refused (no change) unless a game is on a live
     * panel. The host's own pad widgets are the ones that move; this only says
     * where.
     */
    fun togglePad() {
        requireMain()
        if (policy.togglePad()) publish()
    }

    /* ----- the steps ----------------------------------------------------- */

    /** Carries out the policy's step, publishes the new state and schedules the next retry. */
    private fun reconcile() {
        requireMain()
        handler.removeCallbacks(retry)
        // A presentation the policy has given up is released, whatever the reason.
        if (panel != null && policy.surface == SurfaceState.ABSENT) releasePanel()
        when (policy.step(now())) {
            PanelStep.SHOW -> attach()
            PanelStep.HIDE -> detach()
            PanelStep.KEEP -> Unit
        }
        publish()
        policy.retryInMs(now())?.let { handler.postDelayed(retry, it) }
    }

    private fun attach() {
        val candidates =
            displayManager.displays.map {
                DisplayCandidate(
                    id = it.displayId,
                    isDefault = it.displayId == Display.DEFAULT_DISPLAY,
                    isValid = it.isValid,
                    flags = it.flags,
                )
            }
        val chosen = DisplayChoice.pick(candidates)
        if (chosen == null) {
            log("panel: ${DisplayChoice.othersCount(candidates)} display(s) beside the main one, none usable")
            policy.attemptFailed(now())
            return
        }
        val display = displayManager.getDisplay(chosen.id)
        if (display == null || !display.isValid) {
            log("panel: display ${chosen.id} vanished before it could be used")
            policy.attemptFailed(now())
            return
        }

        val generation = policy.nextGeneration()
        policy.surfaceRequested()
        val presentation =
            SecondScreenPresentation(
                context = context,
                display = display,
                content = { PanelBody() },
                onFirstFrame = { firstFrame(generation) },
                onDismissedByPlatform = { panelGone(generation, "dismissed by the platform") },
            )
        try {
            presentation.show()
        } catch (error: RuntimeException) {
            // A refusal (the display went, the window type is not allowed):
            // one fallback to a single screen, retried later by the backoff.
            presentation.release()
            log("panel: the presentation was refused: $error")
            policy.attemptFailed(now())
            return
        }
        panel = presentation
        panelDisplayId = chosen.id
        panelGeneration = generation
        handler.postDelayed(liveDeadline, LIVE_DEADLINE_MS)
        log("panel: presentation shown on display ${chosen.id}")
    }

    private fun detach() {
        releasePanel()
        policy.loseSurface()
    }

    private fun releasePanel() {
        handler.removeCallbacks(liveDeadline)
        val presentation = panel ?: return
        panel = null
        panelDisplayId = Display.INVALID_DISPLAY
        presentation.release()
    }

    /** The presentation of [generation] put its first frame up. */
    private fun firstFrame(generation: Long) {
        if (panel == null || generation != panelGeneration) return
        if (policy.surfaceLive(generation)) {
            handler.removeCallbacks(liveDeadline)
            log("panel: live")
            publish()
        }
    }

    /** The presentation of [generation] is gone: one failure, then the backoff. */
    private fun panelGone(generation: Long, reason: String) {
        if (panel == null || generation != panelGeneration) return
        releasePanel()
        log("panel: gone ($reason); falling back to one screen")
        policy.attemptFailed(now())
        reconcile()
    }

    /** No first frame within [LIVE_DEADLINE_MS]: the attempt failed. */
    private fun onLiveDeadline() {
        if (panel != null && policy.surface != SurfaceState.LIVE) {
            panelGone(panelGeneration, "no first frame in ${LIVE_DEADLINE_MS} ms")
        }
    }

    private fun displaysChanged() {
        // A display added, removed or changed is the signal that brings the
        // panel back at once, without waiting out a backoff.
        policy.retryNow()
        reconcile()
    }

    private fun publish() {
        val next =
            PanelSnapshot(
                view = policy.drawing(),
                padOnSecondScreen = policy.padOnSecondScreen(),
                padOnMainScreen = policy.padOnMainScreen(),
                padSwitchVisible = policy.padSwitchVisible(),
            )
        if (snapshotState.value != next) snapshotState.value = next
    }

    /** The panel's content: the shared panel layout with the host's content. */
    @Composable
    private fun PanelBody() {
        SecondScreenPanel(
            snapshot = snapshotState.value,
            background = background,
            controls = controls,
            onTogglePad = { togglePad() },
        )
    }

    private fun now(): Long = SystemClock.uptimeMillis()

    private fun requireMain() {
        check(Looper.myLooper() == Looper.getMainLooper()) { "SecondScreenController is main-thread only" }
    }

    companion object {
        const val TAG = "susanoo"

        /** How long a presentation may take to put its first frame up before the attempt fails. */
        const val LIVE_DEADLINE_MS = 5_000L
    }
}
