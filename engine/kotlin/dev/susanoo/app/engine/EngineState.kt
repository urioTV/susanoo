package dev.susanoo.app.engine

import dev.susanoo.app.companion.Companion

/**
 * The engine's process-wide lifecycle, as `nativeState` reports it.
 *
 * The host never guesses a state: every field of [EnginePoll] comes from the
 * engine, and the overlay is drawn from that.
 */
enum class EngineState(val code: Int) {
    CREATED(0),
    STARTING(1),
    RUNNING(2),
    ENDED(3),
    FAILED(4),
    ;

    companion object {
        fun fromCode(code: Int): EngineState = entries.firstOrNull { it.code == code } ?: FAILED
    }
}

/**
 * What the engine asks of the platform's soft keyboard: `-1` none, `0` hide,
 * `1` show (the JNI contract).
 */
enum class ImeRequest(val code: Int) {
    NONE(-1),
    HIDE(0),
    SHOW(1),
    ;

    companion object {
        fun fromCode(code: Int): ImeRequest = entries.firstOrNull { it.code == code } ?: NONE
    }
}

/** One poll of the engine's state, taken on the main thread. */
data class EnginePoll(
    val state: EngineState = EngineState.CREATED,
    val stage: Int = 0,
    val stageText: String = "",
    val exitCode: Int = 0,
    val error: String? = null,
    val firstFramePresented: Boolean = false,
    val ime: ImeRequest = ImeRequest.NONE,
    val keepScreenOn: Boolean = false,
    val fullscreen: Boolean = false,
    /** The game's newest companion snapshot, unchanged between renders. */
    val companion: Companion? = null,
)

/** What the Compose overlay draws. */
enum class EnginePhase {
    STARTING,
    RUNNING,
    PAUSED,
    FAILED,
    ENDED,
}

/**
 * The phase the overlay draws for a poll.
 *
 * [EnginePhase.RUNNING] means the engine has presented the first **game** frame
 * (`nativeFirstFramePresented`), not that it has merely reached state 2: a
 * refresh frame or a message box during the start-up must keep the start-up
 * screen up, so the player never gets an empty picture with the pad over it.
 */
fun phaseOf(
    poll: EnginePoll,
    paused: Boolean,
): EnginePhase =
    when {
        poll.state == EngineState.FAILED || poll.error != null -> EnginePhase.FAILED
        poll.state == EngineState.ENDED -> EnginePhase.ENDED
        paused -> EnginePhase.PAUSED
        poll.state == EngineState.RUNNING && poll.firstFramePresented -> EnginePhase.RUNNING
        else -> EnginePhase.STARTING
    }

/** Everything the overlay draws, exactly as the host last saw it. */
data class EngineUiState(
    val phase: EnginePhase = EnginePhase.STARTING,
    val title: String = "",
    val stage: Int = 0,
    val stageText: String = "",
    val elapsedMs: Long = 0L,
    val error: String? = null,
    val exitCode: Int = 0,
    val paused: Boolean = false,
    val speed: Float = 1f,
    val fastForward: List<FastForwardOption> = FastForwardPolicy.DEFAULT,
    /** The soft keyboard is wanted now: the input field is attached (never while paused). */
    val imeWanted: Boolean = false,
    /** A keyboard request not yet carried out (SHOW or HIDE); NONE is no pending request. */
    val imePending: ImeRequest = ImeRequest.NONE,
    /** The game has a data directory, so its shortcuts can be edited (paused only). */
    val shortcutsAvailable: Boolean = false,
    /** The shortcut editor is up, over the pause menu. */
    val shortcutsOpen: Boolean = false,
    /** What the game published for the second screen; null until it does. */
    val companion: Companion? = null,
)
