package dev.susanoo.app.engine

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** Which key events are the pad's, decided by the device, with the down and the up paired. */
class PadKeyPairsTest {
    private val keyboard = SourceMask.SOURCE_KEYBOARD
    private val dpad = SourceMask.SOURCE_DPAD
    private val gamepad = SourceMask.SOURCE_GAMEPAD
    private val joystick = SourceMask.SOURCE_JOYSTICK
    private val mixed = keyboard or gamepad or joystick
    private val keyboardWithDpad = keyboard or dpad

    private val dpadUp = 19
    private val dpadDown = 20
    private val buttonA = 96
    private val shiftLeft = 59
    private val letterA = 29

    @Test
    fun aMixedDevicesDpadIsThePadsEvenWhenItArrivesWithTheKeyboardSource() {
        val pairs = PadKeyPairs()
        assertTrue(pairs.classify(4, dpadUp, true, deviceSources = mixed, eventSource = keyboard))
        assertTrue(pairs.classify(4, dpadUp, false, deviceSources = mixed, eventSource = keyboard))
    }

    @Test
    fun aPressThatStartedAsThePadIsReleasedAsThePadEvenIfTheDeviceLeftMeanwhile() {
        val pairs = PadKeyPairs()
        assertTrue(pairs.classify(4, dpadDown, true, deviceSources = mixed, eventSource = keyboard))
        assertTrue("the device is gone at the up: the down still decides", pairs.classify(4, dpadDown, false, deviceSources = null, eventSource = keyboard))
    }

    @Test
    fun aPlainKeyboardsArrowsStayKeys() {
        val pairs = PadKeyPairs()
        assertFalse(pairs.classify(7, dpadUp, true, deviceSources = keyboardWithDpad, eventSource = keyboard))
        assertFalse(pairs.classify(7, dpadUp, false, deviceSources = keyboardWithDpad, eventSource = keyboard))
    }

    @Test
    fun theVirtualKeyboardsArrowsStayKeys() {
        val pairs = PadKeyPairs()
        assertFalse(pairs.classify(-1, dpadUp, true, deviceSources = keyboardWithDpad, eventSource = keyboardWithDpad))
    }

    @Test
    fun modifiersAndLettersOfAMixedDeviceStayKeys() {
        val pairs = PadKeyPairs()
        assertFalse(pairs.classify(4, shiftLeft, true, deviceSources = mixed, eventSource = keyboard))
        assertFalse(pairs.classify(4, letterA, true, deviceSources = mixed, eventSource = keyboard))
    }

    @Test
    fun aGamepadButtonIsThePadsOnAPadDevice() {
        val pairs = PadKeyPairs()
        assertTrue(pairs.classify(4, buttonA, true, deviceSources = gamepad, eventSource = gamepad))
        assertTrue(pairs.classify(4, buttonA, false, deviceSources = gamepad, eventSource = gamepad))
    }

    @Test
    fun aDpadOnlyRemoteIsAPadWhileAKeyboardWithDpadIsNot() {
        val pairs = PadKeyPairs()
        assertTrue(pairs.classify(5, dpadDown, true, deviceSources = dpad, eventSource = dpad))
        assertFalse(pairs.classify(6, dpadDown, true, deviceSources = keyboardWithDpad, eventSource = keyboard))
    }

    @Test
    fun withNoRegisteredDeviceTheEventsOwnSourceDecides() {
        val pairs = PadKeyPairs()
        assertTrue(pairs.classify(9, buttonA, true, deviceSources = null, eventSource = gamepad))
        assertFalse(pairs.classify(9, dpadUp, true, deviceSources = null, eventSource = keyboard))
    }

    @Test
    fun anUpWithoutItsDownIsNotThePads() {
        val pairs = PadKeyPairs()
        assertFalse(pairs.classify(4, dpadUp, false, deviceSources = mixed, eventSource = keyboard))
        assertEquals("a repeat of the classification is stable", true, pairs.classify(4, dpadUp, true, deviceSources = mixed, eventSource = keyboard))
    }
}
