package dev.susanoo.app.engine

import java.lang.reflect.Modifier
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * The JNI contract, frozen.
 *
 * Every `EngineBridge` native with its exact parameter types, as
 * `engine/jni` exports it. A change here is a change to the native ABI on both
 * sides, so a failure means they disagree — the bug this pins down is a poll
 * declared without the session handle (`nativeState()` instead of
 * `nativeState(handle)`): that is a different JNI descriptor, it links by the
 * short name anyway, and it fails only at run time on the device.
 */
class EngineBridgeAbiTest {
    private val long = "long"
    private val int = "int"
    private val float = "float"
    private val boolean = "boolean"
    private val string = "java.lang.String"
    private val surface = "android.view.Surface"
    private val context = "android.content.Context"

    private val expected: Map<String, List<String>> =
        mapOf(
            "nativeCreate" to listOf(context, float),
            "nativeStart" to listOf(long, string, string),
            "nativeStop" to listOf(long),
            "nativeDestroy" to listOf(long),
            "nativePause" to listOf(long),
            "nativeResume" to listOf(long),
            "nativeFocus" to listOf(long, boolean),
            "nativeResize" to listOf(long, int, int, long),
            "nativeSurface" to listOf(long, surface, int, int, long),
            "nativeSurfaceGone" to listOf(long, long),
            "nativeSetGamePaused" to listOf(long, boolean),
            "nativeSetSpeed" to listOf(long, float),
            "nativeKey" to listOf(long, int, boolean, boolean, int),
            "nativeText" to listOf(long, string),
            "nativeTouch" to listOf(long, long, int, float, float),
            "nativeBack" to listOf(long),
            "nativePadButton" to listOf(long, int, int, boolean),
            "nativePadAxis" to listOf(long, int, int, float),
            "nativeScancode" to listOf(long, int, boolean),
            "nativeGameDataDir" to listOf(long, string),
            "nativePadAdded" to listOf(long, int, string, int),
            "nativePadRemoved" to listOf(long, int),
            // Every poll takes the session handle, exactly as engine/jni does.
            "nativeState" to listOf(long),
            "nativeStage" to listOf(long),
            "nativeStageText" to listOf(long),
            "nativeExitCode" to listOf(long),
            "nativeTakeError" to listOf(long),
            "nativeFirstFramePresented" to listOf(long),
            "nativePollIme" to listOf(long),
            "nativePollKeepScreenOn" to listOf(long),
            "nativePollFullscreen" to listOf(long),
            "nativePollCompanion" to listOf(long),
            "nativeCompanionAction" to listOf(long, string, int),
            "nativeMessageDismissed" to listOf(long),
        )

    private fun natives(): Map<String, List<String>> =
        EngineBridge::class.java.declaredMethods
            .filter { Modifier.isNative(it.modifiers) }
            .associate { method -> method.name to method.parameterTypes.map { it.name } }

    @Test
    fun `every native is declared with the engine's exact parameter types`() {
        val declared = natives()
        assertEquals("the frozen ABI names", expected.keys.sorted(), declared.keys.sorted())
        for ((name, types) in expected) {
            assertEquals(name, types, declared[name])
        }
    }

    @Test
    fun `the poll functions carry the session handle`() {
        // The mistake this test exists for: state, stage and the other polls
        // were once declared without the handle, and the device called a
        // different descriptor than the engine exported.
        val declared = natives()
        for (poll in expected.keys.filter { it.startsWith("nativeState") || it.startsWith("nativeStage") }) {
            assertEquals("$poll must take the handle", listOf("long"), declared[poll])
        }
        for (poll in listOf("nativeExitCode", "nativeTakeError", "nativeFirstFramePresented", "nativePollIme", "nativePollKeepScreenOn", "nativePollFullscreen", "nativePollCompanion")) {
            assertEquals("$poll must take the handle", listOf("long"), declared[poll])
        }
        assertTrue("the engine exports at least one poll", declared.isNotEmpty())
    }
}
