package dev.susanoo.app.engine

import android.content.Context
import android.view.Surface

/**
 * The engine's native calls, behind an interface.
 *
 * The host ([EngineHost], [SurfaceCoordinator]) is plain Kotlin and never
 * imports `android.*`; only [BridgeTransport] does. That keeps the lifecycle
 * and the surface serialisation testable on the JVM with a recording fake, and
 * keeps the JNI surface in one small file.
 *
 * Platform values ([Context], [Surface]) are `Any` here and cast at the JNI
 * boundary: a fake passes its own token instead.
 */
interface EngineTransport {
    /** Why the engine cannot be called at all (library not packed), or null. */
    fun availabilityError(): String?

    fun create(
        context: Any,
        density: Float,
    ): Long

    fun start(
        handle: Long,
        gameDir: String,
        title: String,
    ): Int

    fun stop(handle: Long)

    fun destroy(handle: Long)

    fun pause(handle: Long)

    fun resume(handle: Long)

    fun focus(
        handle: Long,
        focused: Boolean,
    )

    /** 1 applied, 0 stale generation, -1 bad handle. */
    fun resize(
        handle: Long,
        width: Int,
        height: Int,
        generation: Long,
    ): Int

    /** 0 attached; anything else (including -1 for a bad handle) is no attach. */
    fun surface(
        handle: Long,
        surface: Any,
        width: Int,
        height: Int,
        generation: Long,
    ): Int

    fun surfaceGone(
        handle: Long,
        generation: Long,
    )

    fun setGamePaused(
        handle: Long,
        paused: Boolean,
    )

    fun setSpeed(
        handle: Long,
        multiplier: Float,
    )

    fun key(
        handle: Long,
        keyCode: Int,
        pressed: Boolean,
        repeat: Boolean,
        metaState: Int,
    )

    fun text(
        handle: Long,
        text: String,
    )

    fun touch(
        handle: Long,
        id: Long,
        phase: Int,
        x: Float,
        y: Float,
    )

    fun back(handle: Long)

    fun padButton(
        handle: Long,
        deviceId: Int,
        keyCode: Int,
        pressed: Boolean,
    )

    fun padAxis(
        handle: Long,
        deviceId: Int,
        axis: Int,
        value: Float,
    )

    fun scancode(
        handle: Long,
        scancode: Int,
        pressed: Boolean,
    )

    fun gameDataDir(
        handle: Long,
        canonicalGamePath: String,
    ): String?

    fun padAdded(
        handle: Long,
        deviceId: Int,
        name: String,
        sources: Int,
    )

    fun padRemoved(
        handle: Long,
        deviceId: Int,
    )

    fun state(handle: Long): Int

    fun stage(handle: Long): Int

    fun stageText(handle: Long): String?

    fun exitCode(handle: Long): Int

    fun takeError(handle: Long): String?

    fun firstFramePresented(handle: Long): Boolean

    fun pollIme(handle: Long): Int

    fun pollKeepScreenOn(handle: Long): Boolean

    fun pollFullscreen(handle: Long): Boolean

    /** The game's newest companion snapshot as JSON, or null when it published none. */
    fun pollCompanion(handle: Long): String?

    /** The panel's battle answer: "command" or "move", with its index. */
    fun companionAction(handle: Long, kind: String, index: Int): Boolean
}

/** The real transport: [EngineBridge], with the Android types cast on its way in. */
class BridgeTransport : EngineTransport {
    override fun availabilityError(): String? = EngineBridge.load()

    override fun create(
        context: Any,
        density: Float,
    ): Long = EngineBridge.nativeCreate(context as Context, density)

    override fun start(
        handle: Long,
        gameDir: String,
        title: String,
    ): Int = EngineBridge.nativeStart(handle, gameDir, title)

    override fun stop(handle: Long) = EngineBridge.nativeStop(handle)

    override fun destroy(handle: Long) = EngineBridge.nativeDestroy(handle)

    override fun pause(handle: Long) = EngineBridge.nativePause(handle)

    override fun resume(handle: Long) = EngineBridge.nativeResume(handle)

    override fun focus(
        handle: Long,
        focused: Boolean,
    ) = EngineBridge.nativeFocus(handle, focused)

    override fun resize(
        handle: Long,
        width: Int,
        height: Int,
        generation: Long,
    ): Int = EngineBridge.nativeResize(handle, width, height, generation)

    override fun surface(
        handle: Long,
        surface: Any,
        width: Int,
        height: Int,
        generation: Long,
    ): Int = EngineBridge.nativeSurface(handle, surface as Surface, width, height, generation)

    override fun surfaceGone(
        handle: Long,
        generation: Long,
    ) = EngineBridge.nativeSurfaceGone(handle, generation)

    override fun setGamePaused(
        handle: Long,
        paused: Boolean,
    ) = EngineBridge.nativeSetGamePaused(handle, paused)

    override fun setSpeed(
        handle: Long,
        multiplier: Float,
    ) = EngineBridge.nativeSetSpeed(handle, multiplier)

    override fun key(
        handle: Long,
        keyCode: Int,
        pressed: Boolean,
        repeat: Boolean,
        metaState: Int,
    ) = EngineBridge.nativeKey(handle, keyCode, pressed, repeat, metaState)

    override fun text(
        handle: Long,
        text: String,
    ) = EngineBridge.nativeText(handle, text)

    override fun touch(
        handle: Long,
        id: Long,
        phase: Int,
        x: Float,
        y: Float,
    ) = EngineBridge.nativeTouch(handle, id, phase, x, y)

    override fun back(handle: Long) = EngineBridge.nativeBack(handle)

    override fun padButton(
        handle: Long,
        deviceId: Int,
        keyCode: Int,
        pressed: Boolean,
    ) = EngineBridge.nativePadButton(handle, deviceId, keyCode, pressed)

    override fun padAxis(
        handle: Long,
        deviceId: Int,
        axis: Int,
        value: Float,
    ) = EngineBridge.nativePadAxis(handle, deviceId, axis, value)

    override fun scancode(
        handle: Long,
        scancode: Int,
        pressed: Boolean,
    ) = EngineBridge.nativeScancode(handle, scancode, pressed)

    override fun gameDataDir(
        handle: Long,
        canonicalGamePath: String,
    ): String? = EngineBridge.nativeGameDataDir(handle, canonicalGamePath)

    override fun padAdded(
        handle: Long,
        deviceId: Int,
        name: String,
        sources: Int,
    ) = EngineBridge.nativePadAdded(handle, deviceId, name, sources)

    override fun padRemoved(
        handle: Long,
        deviceId: Int,
    ) = EngineBridge.nativePadRemoved(handle, deviceId)

    // Every poll takes the session handle: engine/jni exports
    // `nativeState(handle)`, so a handle-less call is a different descriptor.
    override fun state(handle: Long): Int = EngineBridge.nativeState(handle)

    override fun stage(handle: Long): Int = EngineBridge.nativeStage(handle)

    override fun stageText(handle: Long): String? = EngineBridge.nativeStageText(handle)

    override fun exitCode(handle: Long): Int = EngineBridge.nativeExitCode(handle)

    override fun takeError(handle: Long): String? = EngineBridge.nativeTakeError(handle)

    override fun firstFramePresented(handle: Long): Boolean = EngineBridge.nativeFirstFramePresented(handle)

    override fun pollIme(handle: Long): Int = EngineBridge.nativePollIme(handle)

    override fun pollKeepScreenOn(handle: Long): Boolean = EngineBridge.nativePollKeepScreenOn(handle)

    override fun pollFullscreen(handle: Long): Boolean = EngineBridge.nativePollFullscreen(handle)

    override fun pollCompanion(handle: Long): String? = EngineBridge.nativePollCompanion(handle)

    override fun companionAction(handle: Long, kind: String, index: Int): Boolean =
        EngineBridge.nativeCompanionAction(handle, kind, index)
}
