package dev.susanoo.app.engine

import android.content.Context
import android.view.Surface

/**
 * The engine's native entry points, exactly as `engine/jni` exports them.
 *
 * This object is the only Kotlin code that names the JNI symbols: everything
 * else goes through [EngineTransport], so the host stays testable without a
 * native library. The library is loaded lazily ([load]) because the same APK
 * must build, install and show its error screen when the engine is not packed
 * yet.
 *
 * The surface ABI (confirmed with engine/jni):
 *  * `nativeSurface` returns `0` when the surface is attached, `-1` for a bad
 *    handle, anything else is a driver/attach failure;
 *  * `nativeResize` returns `1` applied, `0` stale generation, `-1` bad handle;
 *  * `nativeSurfaceGone` releases that generation and must be called once per
 *    successfully attached generation.
 *
 * Every call takes the session handle, the polls included: engine/jni exports
 * `nativeState(handle)`, not `nativeState()`. A handle-less Kotlin declaration
 * is a different JNI descriptor and fails only at run time.
 */
object EngineBridge {
    private const val LIBRARY = "susanoo"

    @Volatile private var loadFailure: String? = null

    /**
     * Loads the engine library once. Returns null when it is usable, or the
     * reason it is not (the smoke APK and any build without the Rust engine hit
     * this).
     */
    fun load(): String? {
        loadFailure?.let { return it }
        synchronized(this) {
            loadFailure?.let { return it }
            return try {
                System.loadLibrary(LIBRARY)
                null
            } catch (error: UnsatisfiedLinkError) {
                val reason = error.message ?: error.toString()
                loadFailure = reason
                reason
            }
        }
    }

    @JvmStatic external fun nativeCreate(context: Context, density: Float): Long

    @JvmStatic external fun nativeStart(handle: Long, gameDir: String, title: String): Int

    @JvmStatic external fun nativeStop(handle: Long)

    @JvmStatic external fun nativeDestroy(handle: Long)

    @JvmStatic external fun nativePause(handle: Long)

    @JvmStatic external fun nativeResume(handle: Long)

    @JvmStatic external fun nativeFocus(handle: Long, focused: Boolean)

    @JvmStatic external fun nativeResize(handle: Long, width: Int, height: Int, generation: Long): Int

    @JvmStatic external fun nativeSurface(handle: Long, surface: Surface, width: Int, height: Int, generation: Long): Int

    @JvmStatic external fun nativeSurfaceGone(handle: Long, generation: Long)

    @JvmStatic external fun nativeSetGamePaused(handle: Long, paused: Boolean)

    @JvmStatic external fun nativeSetSpeed(handle: Long, multiplier: Float)

    @JvmStatic external fun nativeKey(handle: Long, keyCode: Int, pressed: Boolean, repeat: Boolean, metaState: Int)

    @JvmStatic external fun nativeText(handle: Long, text: String)

    @JvmStatic external fun nativeTouch(handle: Long, id: Long, phase: Int, x: Float, y: Float)

    @JvmStatic external fun nativeBack(handle: Long)

    @JvmStatic external fun nativePadButton(handle: Long, deviceId: Int, keyCode: Int, pressed: Boolean)

    @JvmStatic external fun nativePadAxis(handle: Long, deviceId: Int, axis: Int, value: Float)

    /** A physical key by scancode, for the engine's own shortcut/profile tables. */
    @JvmStatic external fun nativeScancode(handle: Long, scancode: Int, pressed: Boolean)

    /** The per-game data directory the engine uses for saves; null for an unknown game. */
    @JvmStatic external fun nativeGameDataDir(handle: Long, canonicalGamePath: String): String?

    /** A game pad arrived (hot-plug). */
    @JvmStatic external fun nativePadAdded(handle: Long, deviceId: Int, name: String, sources: Int)

    /** A game pad left. */
    @JvmStatic external fun nativePadRemoved(handle: Long, deviceId: Int)

    @JvmStatic external fun nativeState(handle: Long): Int

    @JvmStatic external fun nativeStage(handle: Long): Int

    @JvmStatic external fun nativeStageText(handle: Long): String?

    @JvmStatic external fun nativeExitCode(handle: Long): Int

    @JvmStatic external fun nativeTakeError(handle: Long): String?

    @JvmStatic external fun nativeFirstFramePresented(handle: Long): Boolean

    @JvmStatic external fun nativePollIme(handle: Long): Int

    @JvmStatic external fun nativePollKeepScreenOn(handle: Long): Boolean

    @JvmStatic external fun nativePollFullscreen(handle: Long): Boolean

    /** The companion snapshot the game published, as JSON; null before the first. */
    @JvmStatic external fun nativePollCompanion(handle: Long): String?

    /** The panel's battle answer, "command" or "move" with an index. */
    @JvmStatic external fun nativeCompanionAction(handle: Long, kind: String, index: Int): Boolean

    /**
     * Reserved, as engine/jni declares it: a message box raised in this mode
     * never blocks the engine, so there is nothing to dismiss and the host does
     * not call it. Declared so the ABI is complete in one place.
     */
    @JvmStatic external fun nativeMessageDismissed(handle: Long)
}
