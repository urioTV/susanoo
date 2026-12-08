package dev.susanoo.app.engine

import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/**
 * A recording engine for the JVM tests: every call is kept, the polls answer
 * what the test set, and [surface] can be blocked to model a slow attach.
 */
class FakeTransport : EngineTransport {
    data class Call(
        val name: String,
        val args: List<Any?>,
    )

    val calls = mutableListOf<Call>()
    val surfaceAttaches = mutableListOf<Long>()
    val surfaceReleases = mutableListOf<Long>()

    var availability: String? = null
    var createHandle = 42L
    var startResult = 0
    var surfaceResult = 0
    var resizeResult = 1
    var stateCode = EngineState.CREATED.code
    var stage = 0
    var stageText: String? = null
    var exitCode = 0
    var error: String? = null
    var firstFrame = false
    var imeCode = ImeRequest.NONE.code
    var keepScreenOn = false
    var fullscreen = false
    var gameDataDirValue: String? = null

    /** Released by [surface] and awaited in it: a test can hold an attach open. */
    var attachEntered: CountDownLatch? = null

    var attachRelease: CountDownLatch? = null

    fun callsNamed(name: String): List<Call> = calls.filter { it.name == name }

    fun names(): List<String> = calls.map { it.name }

    private fun record(
        name: String,
        vararg args: Any?,
    ) {
        calls += Call(name, args.toList())
    }

    override fun availabilityError(): String? = availability

    override fun create(
        context: Any,
        density: Float,
    ): Long {
        record("create", context, density)
        return createHandle
    }

    override fun start(
        handle: Long,
        gameDir: String,
        title: String,
    ): Int {
        record("start", handle, gameDir, title)
        return startResult
    }

    override fun stop(handle: Long) = record("stop", handle)

    override fun destroy(handle: Long) = record("destroy", handle)

    override fun pause(handle: Long) = record("pause", handle)

    override fun resume(handle: Long) = record("resume", handle)

    override fun focus(
        handle: Long,
        focused: Boolean,
    ) = record("focus", handle, focused)

    override fun resize(
        handle: Long,
        width: Int,
        height: Int,
        generation: Long,
    ): Int {
        record("resize", handle, width, height, generation)
        return resizeResult
    }

    override fun surface(
        handle: Long,
        surface: Any,
        width: Int,
        height: Int,
        generation: Long,
    ): Int {
        record("surface", handle, surface, width, height, generation)
        attachEntered?.countDown()
        attachRelease?.await(5, TimeUnit.SECONDS)
        surfaceAttaches += generation
        return surfaceResult
    }

    override fun surfaceGone(
        handle: Long,
        generation: Long,
    ) {
        record("surfaceGone", handle, generation)
        surfaceReleases += generation
    }

    override fun setGamePaused(
        handle: Long,
        paused: Boolean,
    ) = record("setGamePaused", handle, paused)

    override fun setSpeed(
        handle: Long,
        multiplier: Float,
    ) = record("setSpeed", handle, multiplier)

    override fun key(
        handle: Long,
        keyCode: Int,
        pressed: Boolean,
        repeat: Boolean,
        metaState: Int,
    ) = record("key", handle, keyCode, pressed, repeat, metaState)

    override fun text(
        handle: Long,
        text: String,
    ) = record("text", handle, text)

    override fun touch(
        handle: Long,
        id: Long,
        phase: Int,
        x: Float,
        y: Float,
    ) = record("touch", handle, id, phase, x, y)

    override fun back(handle: Long) = record("back", handle)

    override fun padButton(
        handle: Long,
        deviceId: Int,
        keyCode: Int,
        pressed: Boolean,
    ) = record("padButton", handle, deviceId, keyCode, pressed)

    override fun padAxis(
        handle: Long,
        deviceId: Int,
        axis: Int,
        value: Float,
    ) = record("padAxis", handle, deviceId, axis, value)

    override fun scancode(
        handle: Long,
        scancode: Int,
        pressed: Boolean,
    ) = record("scancode", handle, scancode, pressed)

    override fun gameDataDir(
        handle: Long,
        canonicalGamePath: String,
    ): String? {
        record("gameDataDir", handle, canonicalGamePath)
        return gameDataDirValue
    }

    override fun padAdded(
        handle: Long,
        deviceId: Int,
        name: String,
        sources: Int,
    ) = record("padAdded", handle, deviceId, name, sources)

    override fun padRemoved(
        handle: Long,
        deviceId: Int,
    ) = record("padRemoved", handle, deviceId)

    override fun state(handle: Long): Int = stateCode

    override fun stage(handle: Long): Int = stage

    override fun stageText(handle: Long): String? = stageText

    override fun exitCode(handle: Long): Int = exitCode

    override fun takeError(handle: Long): String? {
        record("takeError", handle)
        return error
    }

    override fun firstFramePresented(handle: Long): Boolean = firstFrame

    override fun pollIme(handle: Long): Int = imeCode

    override fun pollKeepScreenOn(handle: Long): Boolean = keepScreenOn

    override fun pollFullscreen(handle: Long): Boolean = fullscreen

    /** The companion JSON the fake engine answers; tests set it directly. */
    var companionJson: String? = null

    override fun pollCompanion(handle: Long): String? = companionJson

    /** Battle answers the panel sent, in order. */
    val companionActions = mutableListOf<String>()

    override fun companionAction(handle: Long, kind: String, index: Int): Boolean {
        companionActions += "$kind:$index"
        return true
    }
}
