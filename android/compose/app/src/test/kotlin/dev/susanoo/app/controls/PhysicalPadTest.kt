package dev.susanoo.app.controls

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PhysicalPadTest {
    @Test
    fun aPadButtonMapsToTheEnginesNumbering() {
        assertEquals(PhysicalPadButtons.A, PhysicalPadButtons.fromAndroidKeyCode(96))
        assertEquals(PhysicalPadButtons.START, PhysicalPadButtons.fromAndroidKeyCode(108))
        assertEquals(PhysicalPadButtons.RIGHT_SHOULDER, PhysicalPadButtons.fromAndroidKeyCode(103))
        assertEquals(PhysicalPadButtons.DPAD_LEFT, PhysicalPadButtons.fromAndroidKeyCode(21))
        assertNull(PhysicalPadButtons.fromAndroidKeyCode(29))
    }

    @Test
    fun aRepeatedPressIsNotANewUse() {
        val monitor = PhysicalPadMonitor()
        val first = monitor.button(4, PhysicalPadButtons.A, true)
        assertTrue(first.realUse)
        assertEquals(listOf(PhysicalPadButtons.A), first.buttonsDown)
        assertEquals(PhysicalChange.NONE, monitor.button(4, PhysicalPadButtons.A, true))
        val up = monitor.button(4, PhysicalPadButtons.A, false)
        assertEquals(listOf(PhysicalPadButtons.A), up.buttonsUp)
        assertFalse(up.realUse)
    }

    @Test
    fun theFirstHolderPressesAndTheLastReleases() {
        val monitor = PhysicalPadMonitor()
        assertEquals(listOf(PhysicalPadButtons.A), monitor.button(4, PhysicalPadButtons.A, true).buttonsDown)
        assertEquals(emptyList<Int>(), monitor.button(5, PhysicalPadButtons.A, true).buttonsDown)
        assertEquals(emptyList<Int>(), monitor.button(4, PhysicalPadButtons.A, false).buttonsUp)
        assertEquals(listOf(PhysicalPadButtons.A), monitor.button(5, PhysicalPadButtons.A, false).buttonsUp)
    }

    @Test
    fun aStickIsANewUseOnlyWhenItCrossesTheDeadZone() {
        val monitor = PhysicalPadMonitor()
        assertEquals(PhysicalChange.NONE, monitor.axis(4, 0.3f, 0.3f))
        assertTrue(monitor.axis(4, 0.9f, 0f).realUse)
        assertEquals(PhysicalChange.NONE, monitor.axis(4, 0.95f, 0f))
        assertEquals(PhysicalChange.NONE, monitor.axis(4, 0f, 0f))
        assertTrue(monitor.axis(4, 0f, -0.9f).realUse)
    }

    @Test
    fun aDisconnectLetsGoOfWhatItHeldAndCountsPads() {
        val monitor = PhysicalPadMonitor()
        monitor.deviceAdded(4)
        monitor.deviceAdded(5)
        monitor.button(4, PhysicalPadButtons.B, true)
        assertEquals(2, monitor.connectedCount)
        assertEquals(listOf(PhysicalPadButtons.B), monitor.deviceRemoved(4).buttonsUp)
        assertEquals(1, monitor.connectedCount)
    }

    @Test
    fun aButtonHeldByTwoPadsStaysDownWhenOneLeaves() {
        val monitor = PhysicalPadMonitor()
        monitor.button(4, PhysicalPadButtons.B, true)
        monitor.button(5, PhysicalPadButtons.B, true)
        assertEquals(emptyList<Int>(), monitor.deviceRemoved(4).buttonsUp)
        assertEquals(listOf(PhysicalPadButtons.B), monitor.deviceRemoved(5).buttonsUp)
    }

    @Test
    fun visibilityFollowsTheEdgeRules() {
        val visibility = PadVisibility()
        assertFalse(visibility.hidden)
        assertTrue(visibility.physicalInput())
        assertFalse("a second use changes nothing", visibility.physicalInput())
        assertTrue(visibility.show())
        assertFalse(visibility.show())
        assertTrue(visibility.hide())
        assertFalse("hidden by hand already", visibility.physicalInput())
        assertTrue(visibility.reset())
        assertFalse(visibility.hidden)
    }
}
