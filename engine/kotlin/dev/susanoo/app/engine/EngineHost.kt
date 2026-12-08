package dev.susanoo.app.engine

import dev.susanoo.app.companion.Companion
import dev.susanoo.app.companion.parseCompanion
import java.util.concurrent.Executor
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors

/**
 * One game per process: the engine handle, the pending start and every call the
 * platform makes on it.
 *
 * **The start waits for a surface.** `nativeStart` is not called until
 * `nativeSurface` has returned 0 for a generation ([startIfReady]); the request
 * from the launcher is recorded by [startGame] and performed when the engine
 * owns a window. A surface destroyed while attaching never starts the engine.
 *
 * All surface work happens in [SurfaceCoordinator], on its own thread; the
 * lifecycle here is called from the main thread.
 */
class EngineHost(
    private val transport: EngineTransport,
    surfaceExecutor: Executor? = null,
    private val log: (String) -> Unit = {},
) {
    private val ownedExecutor: ExecutorService? =
        if (surfaceExecutor == null) {
            Executors.newSingleThreadExecutor { task ->
                Thread(task, "susanoo-surface").apply { isDaemon = true }
            }
        } else {
            null
        }

    private val executor: Executor = ownedExecutor ?: surfaceExecutor!!

    val surfaces =
        SurfaceCoordinator(
            executor = executor,
            transport = transport,
            engineHandle = { handle },
            log = log,
        )

    private val lock = Any()

    @Volatile private var engineHandle = 0L

    @Volatile private var started = false

    @Volatile private var closed = false

    @Volatile private var gamePaused = false

    @Volatile private var speed = 1f

    @Volatile private var failure: String? = null
    private var pendingDir: String? = null
    private var pendingTitle: String = ""

    /** The engine handle, 0 until [create] succeeded. */
    val handle: Long get() = engineHandle

    val isPaused: Boolean get() = gamePaused

    val currentSpeed: Float get() = speed

    /** Why the engine could not be created or started, or null. */
    val startupFailure: String? get() = failure

    /** True once [startIfReady] handed the game to the engine (one per process). */
    val hasGame: Boolean get() = started

    val isClosed: Boolean get() = closed

    /** Creates the engine once. False means [startupFailure] says why. */
    fun create(
        context: Any,
        density: Float,
    ): Boolean =
        synchronized(lock) {
            if (closed) return false
            if (engineHandle != 0L) return true
            transport.availabilityError()?.let {
                failure = it
                return false
            }
            val created =
                try {
                    transport.create(context, density)
                } catch (error: Throwable) {
                    failure = error.toString()
                    0L
                }
            engineHandle = created
            if (created == 0L) {
                if (failure == null) failure = "the engine could not be created"
                log("engine: create failed: ${failure ?: "unknown"}")
                return false
            }
            log("engine: created handle $created")
            true
        }

    /**
     * Remembers the game this process plays and returns true. The start itself
     * happens in [startIfReady] once a surface is attached. A second game in the
     * same process is refused and logged: the launcher must wait for the
     * previous GameActivity to finish first.
     */
    fun startGame(
        gameDir: String,
        title: String,
    ): Boolean =
        synchronized(lock) {
            if (closed || engineHandle == 0L) return false
            if (started || pendingDir != null) {
                log("engine: a game is already running in this process; not starting another")
                return false
            }
            pendingDir = gameDir
            pendingTitle = title
            log("engine: start requested for $gameDir; waiting for a surface")
            true
        }

    /**
     * Starts the pending game if the engine owns a surface. Called on the main
     * thread (after [create] and from the activity's poll loop), never from the
     * surface thread, so the engine's start-up runs where the contract expects
     * it.
     */
    fun startIfReady(): Boolean =
        synchronized(lock) {
            if (closed || started || engineHandle == 0L) return false
            val dir = pendingDir ?: return false
            if (!surfaces.isAttached) return false
            started = true
            pendingDir = null
            val rc =
                try {
                    transport.start(engineHandle, dir, pendingTitle)
                } catch (error: Throwable) {
                    failure = error.toString()
                    -1
                }
            if (rc != 0) {
                if (failure == null) failure = "the engine refused to start (rc $rc)"
                log("engine: start refused (rc $rc)")
                return false
            }
            log("engine: started ${pendingTitle.ifEmpty { dir }} on the attached surface")
            true
        }

    fun pause() = withEngine { transport.pause(it) }

    fun resume() = withEngine { transport.resume(it) }

    fun focus(focused: Boolean) = withEngine { transport.focus(it, focused) }

    /** The player's pause: a real stop at the frame boundary, not a hidden picture. */
    fun setGamePaused(paused: Boolean) =
        withEngine {
            gamePaused = paused
            transport.setGamePaused(it, paused)
        }

    fun setSpeed(multiplier: Float) =
        withEngine {
            if (multiplier > 0f && multiplier.isFinite()) {
                speed = multiplier
                transport.setSpeed(it, multiplier)
            }
        }

    // Input is dropped while the game is paused, so nothing reaches a game that
    // is not running (the pause menu owns the window then).
    fun key(
        keyCode: Int,
        pressed: Boolean,
        repeat: Boolean,
        metaState: Int,
    ) = withEngine { if (!gamePaused) transport.key(it, keyCode, pressed, repeat, metaState) }

    fun text(text: String) = withEngine { if (!gamePaused) transport.text(it, text) }

    fun touch(
        id: Long,
        phase: Int,
        x: Float,
        y: Float,
    ) = withEngine { if (!gamePaused) transport.touch(it, id, phase, x, y) }

    fun back() = withEngine { transport.back(it) }

    fun padButton(
        deviceId: Int,
        keyCode: Int,
        pressed: Boolean,
    ) = withEngine { if (!gamePaused) transport.padButton(it, deviceId, keyCode, pressed) }

    fun padAxis(
        deviceId: Int,
        axis: Int,
        value: Float,
    ) = withEngine { if (!gamePaused) transport.padAxis(it, deviceId, axis, value) }

    /** A physical key's scancode, for the engine's shortcut/profile tables. */
    fun scancode(
        scancode: Int,
        pressed: Boolean,
    ) = withEngine { if (!gamePaused) transport.scancode(it, scancode, pressed) }

    /** The per-game data directory the engine uses, or null. */
    fun gameDataDir(canonicalGamePath: String): String? {
        val handle = handle
        if (handle == 0L || closed) return null
        return transport.gameDataDir(handle, canonicalGamePath)
    }

    fun padAdded(
        deviceId: Int,
        name: String,
        sources: Int,
    ) = withEngine { transport.padAdded(it, deviceId, name, sources) }

    fun padRemoved(deviceId: Int) = withEngine { transport.padRemoved(it, deviceId) }

    /** One poll of everything the overlay needs. Only the main thread calls it. */
    /** The companion snapshot, decoded once and kept until the JSON changes. */
    private var companionJson: String? = null
    private var companionValue: Companion? = null

    private fun companion(): Companion? {
        val handle = engineHandle
        val json = transport.pollCompanion(handle)
        if (json != companionJson) {
            companionJson = json
            companionValue = parseCompanion(json)
        }
        return companionValue
    }

    /** The panel answered the battle question the game is waiting on. */
    fun companionAction(kind: String, index: Int) {
        val handle = engineHandle
        if (closed || handle == 0L) return
        transport.companionAction(handle, kind, index)
    }

    fun poll(): EnginePoll {
        val handle = engineHandle
        if (closed || handle == 0L) {
            return EnginePoll(
                state = if (failure != null) EngineState.FAILED else EngineState.CREATED,
                error = failure,
            )
        }
        val state =
            if (failure != null) {
                EngineState.FAILED
            } else {
                EngineState.fromCode(transport.state(handle))
            }
        return EnginePoll(
            state = state,
            stage = transport.stage(handle),
            stageText = transport.stageText(handle).orEmpty(),
            exitCode = transport.exitCode(handle),
            error = if (state == EngineState.FAILED) transport.takeError(handle) ?: failure else failure,
            firstFramePresented = transport.firstFramePresented(handle),
            ime = ImeRequest.fromCode(transport.pollIme(handle)),
            keepScreenOn = transport.pollKeepScreenOn(handle),
            fullscreen = transport.pollFullscreen(handle),
            companion = companion(),
        )
    }

    /**
     * Stops and destroys the engine. The surface queue is drained first, so no
     * attach can land after the engine is gone. Safe to call twice.
     */
    fun close() {
        synchronized(lock) {
            if (closed) return
            closed = true
        }
        surfaces.shutdown()
        ownedExecutor?.shutdown()
        val handle = engineHandle
        engineHandle = 0L
        if (handle != 0L) {
            runCatching { transport.stop(handle) }
            runCatching { transport.destroy(handle) }
        }
        log("engine: closed")
    }

    private inline fun withEngine(block: (Long) -> Unit) {
        val handle = engineHandle
        if (handle == 0L || closed) return
        block(handle)
    }
}

/**
 * The `:engine` process's one engine.
 *
 * The activity binds to this in `onCreate`, so an activity recreated for a
 * configuration change finds the running engine instead of starting a second
 * game, and only finishing the game releases it. The launcher lives in another
 * process and is never touched by this.
 */
object EngineProcess {
    @Volatile private var instance: EngineHost? = null

    fun acquire(factory: () -> EngineHost): EngineHost =
        synchronized(this) {
            instance ?: factory().also { instance = it }
        }

    fun current(): EngineHost? = instance

    fun release() {
        val host = synchronized(this) { instance.also { instance = null } }
        host?.close()
    }

    internal fun resetForTest() {
        synchronized(this) { instance = null }
    }
}
