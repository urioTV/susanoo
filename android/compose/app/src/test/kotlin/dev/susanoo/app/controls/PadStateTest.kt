package dev.susanoo.app.controls

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class PadStateTest {
    private val surface = PadSurface(914f, 411f)
    private val geometry = PadGeometry(FreePad.defaultLandscape(), surface, 1f)
    private val pad = geometry.pad

    private fun centre(label: String): PadPoint {
        val index = pad.controls.indexOfFirst { it.label == label }
        val (x, y) = pad.controlCentre(index, surface)!!
        return PadPoint(x, y)
    }

    private fun dpadAt(dx: Float, dy: Float): PadPoint {
        val (cx, cy) = pad.dpadCentre(surface)
        return PadPoint(cx + dx * pad.dpadDrawRadius(1f), cy + dy * pad.dpadDrawRadius(1f))
    }

    @Test
    fun aButtonSendsOneDownAndOneUp() {
        val state = PadState(pad.controls.size)
        val events = mutableListOf<PadEvent>()
        state.touchDown(1, centre("A"), geometry, events)
        assertEquals(listOf(PadEvent.Down(PadKey.Key(29))), events)
        assertEquals(true, state.pressed()[pad.controls.indexOfFirst { it.label == "A" }])

        events.clear()
        state.touchUp(1, events)
        assertEquals(listOf(PadEvent.Up(PadKey.Key(29))), events)
        assertFalse(state.pressed().any { it })
    }

    @Test
    fun twoFingersOnOneButtonReleaseOnlyWhenTheLastLeaves() {
        val state = PadState(pad.controls.size)
        val events = mutableListOf<PadEvent>()
        state.touchDown(1, centre("Enter"), geometry, events)
        state.touchDown(2, centre("Enter"), geometry, events)
        assertEquals(1, events.count { it is PadEvent.Down })

        events.clear()
        state.touchUp(1, events)
        assertTrue("first finger left: still held", events.isEmpty())
        state.touchUp(2, events)
        assertEquals(listOf(PadEvent.Up(PadKey.Key(66))), events)
    }

    @Test
    fun chordsAreIndependent() {
        val state = PadState(pad.controls.size)
        val events = mutableListOf<PadEvent>()
        state.touchDown(1, centre("A"), geometry, events)
        state.touchDown(2, centre("S"), geometry, events)
        assertEquals(
            listOf(PadEvent.Down(PadKey.Key(29)), PadEvent.Down(PadKey.Key(47))),
            events,
        )
        assertEquals(listOf(29, 47), state.heldKeys())
    }

    @Test
    fun aDirectionSlidesWithoutReleasing() {
        val state = PadState(pad.controls.size)
        val events = mutableListOf<PadEvent>()
        state.touchDown(7, dpadAt(0f, -0.6f), geometry, events)
        assertEquals(listOf(PadEvent.Down(PadKey.Key(19))), events)

        events.clear()
        state.touchMove(7, dpadAt(0.7f, 0f), geometry, events)
        assertEquals(
            listOf(PadEvent.Up(PadKey.Key(19)), PadEvent.Down(PadKey.Key(22))),
            events,
        )
        assertEquals(DIR_RIGHT, state.directions)
    }

    @Test
    fun aSecondFingerKeepsADirectionTheFirstStillHolds() {
        val state = PadState(pad.controls.size)
        val events = mutableListOf<PadEvent>()
        state.touchDown(1, dpadAt(-0.6f, 0f), geometry, events)
        state.touchDown(2, dpadAt(0.6f, 0f), geometry, events)
        assertEquals(DIR_LEFT or DIR_RIGHT, state.directions)

        events.clear()
        state.touchUp(1, events)
        assertEquals(listOf(PadEvent.Up(PadKey.Key(21))), events)
        assertEquals(DIR_RIGHT, state.directions)
    }

    @Test
    fun releaseAllLetsEverythingGoAndCentresTheStick() {
        val state = PadState(pad.controls.size)
        state.analogMode = AnalogMode.FLOATING
        val events = mutableListOf<PadEvent>()
        state.touchDown(1, centre("KeyZ".let { "Z" }), geometry, events)
        state.touchDown(2, dpadAt(0.6f, 0.2f), geometry, events)
        assertTrue(state.analog != (0 to 0))

        events.clear()
        state.releaseAll(events)
        assertTrue(events.contains(PadEvent.Up(PadKey.Key(54))))
        assertTrue(events.contains(PadEvent.Up(PadKey.Key(22))))
        assertTrue(events.contains(PadEvent.Analog(0, 0)))
        assertFalse(state.isActive())
        assertEquals(emptyList<Int>(), state.heldKeys())
    }

    @Test
    fun aDuplicateDownForATrackedPointerReplacesItsState() {
        val state = PadState(pad.controls.size)
        val events = mutableListOf<PadEvent>()
        state.touchDown(1, centre("A"), geometry, events)
        state.touchDown(1, centre("S"), geometry, events)
        assertEquals(
            listOf(PadEvent.Down(PadKey.Key(29)), PadEvent.Up(PadKey.Key(29)), PadEvent.Down(PadKey.Key(47))),
            events,
        )
    }

    @Test
    fun aFingerThatLeavesEveryZoneStillReleasesWhatItHeld() {
        val state = PadState(pad.controls.size)
        val events = mutableListOf<PadEvent>()
        state.touchDown(1, centre("A"), geometry, events)
        // Far from every zone: the button is released by the move.
        state.touchMove(1, PadPoint(surface.width - 1f, 0f), geometry, events)
        assertEquals(PadEvent.Up(PadKey.Key(29)), events.last())
        assertTrue(state.isActive())
    }

    @Test
    fun aHeldButtonIsNotLostWhenTheCountsResize() {
        val state = PadState(pad.controls.size)
        val events = mutableListOf<PadEvent>()
        state.touchDown(1, centre("A"), geometry, events)
        state.resize(pad.controls.size + 2)
        assertEquals(pad.controls.size + 2, state.controlCount)
        assertTrue(state.pressed()[pad.controls.indexOfFirst { it.label == "A" }])
    }
}
