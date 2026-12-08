package dev.susanoo.app.engine

import dev.susanoo.app.controls.AndroidKeyCode
import dev.susanoo.app.controls.ControlsSession
import dev.susanoo.app.controls.KEY_CHOICES
import dev.susanoo.app.controls.PadPresets
import dev.susanoo.app.controls.Shortcut
import dev.susanoo.app.controls.ShortcutProfile
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * One engine key, whatever channel sends it: a keyboard's D (Android key code 32)
 * and a pad shortcut's D (HID scancode 7) are the same key to the engine.
 */
class EngineKeyArbitrationTest {
    private class Sink : ControlsSink {
        val calls = mutableListOf<String>()

        override fun keyEvent(keyCode: Int, pressed: Boolean, repeat: Boolean, metaState: Int) {
            calls += "key $keyCode ${if (pressed) "down" else "up"}"
        }

        override fun scancode(scancode: Int, pressed: Boolean) {
            calls += "scancode $scancode ${if (pressed) "down" else "up"}"
        }

        override fun padButton(deviceId: Int, keyCode: Int, pressed: Boolean) = Unit

        override fun padAxis(deviceId: Int, axis: Int, value: Float) = Unit

        override fun padAdded(deviceId: Int, name: String, sources: Int) = Unit

        override fun padRemoved(deviceId: Int) = Unit

        override fun setSpeed(multiplier: Float) = Unit
    }

    private val keyD = 32
    private val scanD = 7
    private val sink = Sink()
    private val session = ControlsSession(PadPresets.defaults(), ShortcutProfile(listOf(Shortcut(scanD, padButton = 0, touch = true))))
    private val controls = GameControls(session, sink)

    @Test
    fun theEngineKeyOfAKeyboardDAndAShortcutDIsTheSame() {
        assertEquals(scanD, EngineKeys.engineKeyOf(keyD))
        assertEquals(scanD, EngineKeys.engineKeyOfScancode(scanD))
    }

    @Test
    fun aKeyboardReleaseDoesNotLiftAPadHeldShortcut() {
        controls.physicalButton(4, AndroidKeyCode.BUTTON_A, down = true)
        controls.rawKey(7, keyD, pressed = true, repeat = false, metaState = 0)
        controls.rawKey(7, keyD, pressed = false, repeat = false, metaState = 0)
        assertEquals("the keyboard's tap sends nothing the pad's hold does not already have", listOf("scancode 7 down"), sink.calls)
        controls.physicalButton(4, AndroidKeyCode.BUTTON_A, down = false)
        assertEquals("the pad's own release is the last up", listOf("scancode 7 down", "scancode 7 up"), sink.calls)
    }

    @Test
    fun aPadReleaseDoesNotLiftAKeyboardHeldKey() {
        controls.rawKey(7, keyD, pressed = true, repeat = false, metaState = 0)
        controls.physicalButton(4, AndroidKeyCode.BUTTON_A, down = true)
        controls.physicalButton(4, AndroidKeyCode.BUTTON_A, down = false)
        assertEquals(listOf("key 32 down"), sink.calls)
        controls.rawKey(7, keyD, pressed = false, repeat = false, metaState = 0)
        assertEquals(listOf("key 32 down", "key 32 up"), sink.calls)
    }

    @Test
    fun aKeyboardsUpAfterItsOwnDownIsSentOnceEvenIfTheKeyboardRepeatsTheUp() {
        controls.rawKey(7, keyD, pressed = true, repeat = false, metaState = 0)
        controls.rawKey(7, keyD, pressed = false, repeat = false, metaState = 0)
        controls.rawKey(7, keyD, pressed = false, repeat = false, metaState = 0)
        assertEquals(listOf("key 32 down", "key 32 up"), sink.calls)
    }

    @Test
    fun theMirrorOfTheEnginesScancodesAgreesWithTheEditorsOwnTable() {
        for (choice in KEY_CHOICES.filter { it.name.length == 1 && it.name[0] in 'A'..'Z' }) {
            val keyCode = AndroidKeyCode.A + (choice.name[0] - 'A')
            assertEquals("key ${choice.name}", choice.scancode, EngineKeys.scancodeOf(keyCode))
        }
        assertEquals(39, EngineKeys.scancodeOf(7))
        assertEquals(82, EngineKeys.scancodeOf(19))
        assertEquals(225, EngineKeys.scancodeOf(59))
        assertEquals(0, EngineKeys.scancodeOf(4))
        assertTrue(EngineKeys.engineKeyOf(4) >= EngineKeys.UNMAPPED_BASE)
    }
}

/** The D-pad as a hat: the same four key codes, one edge per direction. */
class HatDirectionsTest {
    private val hats = HatDirections()

    @Test
    fun aHatDirectionIsOneDownAndOneUp() {
        assertEquals(listOf(HatDirections.LEFT to true), hats.update(4, -1f, 0f))
        assertEquals(emptyList<Pair<Int, Boolean>>(), hats.update(4, -1f, 0f))
        assertEquals(listOf(HatDirections.LEFT to false), hats.update(4, 0f, 0f))
    }

    @Test
    fun aDiagonalIsTwoDirections() {
        assertEquals(
            listOf(HatDirections.UP to true, HatDirections.RIGHT to true),
            hats.update(4, 1f, -1f),
        )
    }

    @Test
    fun devicesKeepTheirOwnHats() {
        hats.update(4, 1f, 0f)
        assertEquals(listOf(HatDirections.RIGHT to true), hats.update(5, 1f, 0f))
        assertEquals(listOf(HatDirections.RIGHT to false), hats.update(4, 0f, 0f))
    }

    @Test
    fun aDeviceThatLeftForgetsItsHat() {
        hats.update(4, 0f, 1f)
        hats.forget(4)
        assertEquals(listOf(HatDirections.DOWN to true), hats.update(4, 0f, 1f))
    }
}
