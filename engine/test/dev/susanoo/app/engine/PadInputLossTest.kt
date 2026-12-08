package dev.susanoo.app.engine

import dev.susanoo.app.controls.AndroidKeyCode
import dev.susanoo.app.controls.ControlsSession
import dev.susanoo.app.controls.PadPresets
import dev.susanoo.app.controls.ShortcutProfile
import org.junit.Assert.assertEquals
import org.junit.Test

/**
 * A pad button held across a focus loss and a pause, then pressed again.
 *
 * The platform may deliver, on losing focus: nothing (the app is paused), a
 * synthetic up for the held key, or that up after the pause. The router sends
 * the release itself in every case, and it forgets the press, so the engine is
 * told about the *next* real press whichever order the platform used. These
 * pin that: none of the orderings can make the router drop the second press.
 *
 * What the router cannot do is see a key event the activity never received;
 * that is not a router decision and is not asserted here.
 */
class PadInputLossTest {
    private class Sink : ControlsSink {
        val calls = mutableListOf<String>()

        override fun keyEvent(keyCode: Int, pressed: Boolean, repeat: Boolean, metaState: Int) {
            calls += "key $keyCode ${if (pressed) "down" else "up"}"
        }

        override fun scancode(scancode: Int, pressed: Boolean) {
            calls += "scancode $scancode ${if (pressed) "down" else "up"}"
        }

        override fun padButton(deviceId: Int, keyCode: Int, pressed: Boolean) {
            calls += "pad $deviceId $keyCode ${if (pressed) "down" else "up"}"
        }

        override fun padAxis(deviceId: Int, axis: Int, value: Float) = Unit

        override fun padAdded(deviceId: Int, name: String, sources: Int) = Unit

        override fun padRemoved(deviceId: Int) = Unit

        override fun setSpeed(multiplier: Float) = Unit
    }

    private val up = AndroidKeyCode.DPAD_UP
    private val sink = Sink()
    private val session = ControlsSession(PadPresets.defaults(), ShortcutProfile())
    private val controls = GameControls(session, sink)

    private fun press(
        down: Boolean,
        key: Int = up,
    ) = controls.physicalButton(deviceId = 4, keyCode = key, down = down)

    private val down = "pad 4 $up down"
    private val released = "pad 4 $up up"

    @Test
    fun nothingFromThePlatformThenTheSecondRealPressIsAnewDown() {
        press(down = true)
        controls.focusLost()
        controls.pauseChanged(paused = true)
        controls.pauseChanged(paused = false)
        press(down = true)
        press(down = false)
        assertEquals(listOf(down, released, down, released), sink.calls)
    }

    @Test
    fun aSyntheticUpBeforeTheFocusLossIsNotSentTwice() {
        press(down = true)
        press(down = false)
        controls.focusLost()
        controls.pauseChanged(paused = true)
        controls.pauseChanged(paused = false)
        press(down = true)
        assertEquals(listOf(down, released, down), sink.calls)
    }

    @Test
    fun aSyntheticUpAfterTheFocusLossSendsNothingAndTheSecondPressStillGoes() {
        press(down = true)
        controls.focusLost()
        press(down = false)
        controls.pauseChanged(paused = true)
        controls.pauseChanged(paused = false)
        press(down = true)
        assertEquals(listOf(down, released, down), sink.calls)
    }

    @Test
    fun theHeldDirectionStillHeldOnReturnIsNotANewPressUntilItIsLetGoAndPressed() {
        // The player kept the D-pad down across HOME; on return the platform reports it
        // held, and the release the router already sent must not be followed by a press
        // the engine never saw up for.
        press(down = true)
        controls.focusLost()
        controls.pauseChanged(paused = false)
        press(down = false)
        press(down = true)
        assertEquals(listOf(down, released, down), sink.calls)
    }

    @Test
    fun aHatHeldAcrossTheLossAndPushedAgainIsANewDirection() {
        controls.physicalHat(4, 0f, -1f)
        controls.focusLost()
        controls.physicalHat(4, 0f, 0f)
        controls.physicalHat(4, 0f, -1f)
        assertEquals(listOf(down, released, down), sink.calls)
    }

    @Test
    fun aKeyboardKeyHeldAcrossTheLossAndPressedAgainIsANewPress() {
        controls.rawKey(7, AndroidKeyCode.A, pressed = true, repeat = false, metaState = 0)
        controls.focusLost()
        controls.rawKey(7, AndroidKeyCode.A, pressed = false, repeat = false, metaState = 0)
        controls.rawKey(7, AndroidKeyCode.A, pressed = true, repeat = false, metaState = 0)
        assertEquals(
            listOf("key ${AndroidKeyCode.A} down", "key ${AndroidKeyCode.A} up", "key ${AndroidKeyCode.A} down"),
            sink.calls,
        )
    }
}
