package dev.susanoo.app.controls

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** The cases of `susanoo_core::pad_snap`'s own tests, plus the margins. */
class PadSnapTest {
    /** A 40 dp button on a 415 dp wide, 923 dp tall surface. */
    private val small = Fraction(20f / 415f, 20f / 923f)
    private val dpad = Fraction(0.155f, 0.77f)

    @Test
    fun aPositionNearTheDpadSnapsOntoIt() {
        assertEquals(dpad, snapPosition(Fraction(0.165f, 0.760f), emptyList(), dpad, small))
    }

    @Test
    fun aPositionNearAnotherControlAlignsWithIt() {
        val neighbour = Occupant(Fraction(0.8f, 0.3f), small)
        val snapped = snapPosition(Fraction(0.79f, 0.62f), listOf(neighbour), dpad, small)
        assertEquals(0.8f, snapped.x, 0f)
        assertFalse(collides(snapped, small, neighbour))
    }

    @Test
    fun droppingOntoANeighbourDoesNotStackThem() {
        val neighbour = Occupant(Fraction(0.8f, 0.3f), small)
        val snapped = snapPosition(Fraction(0.795f, 0.305f), listOf(neighbour), dpad, small)
        assertFalse("$snapped", collides(snapped, small, neighbour))
    }

    @Test
    fun aFreeMoveSnapsToTheGridAndStaysInTheMargins() {
        val free = snapPosition(Fraction(0.5f, 0.5f), emptyList(), Fraction(0.1f, 0.1f), small)
        assertEquals(0.5f, free.x, 0f) // the surface centre is a guide
        val corner = snapPosition(Fraction(0f, 1f), emptyList(), Fraction(0.9f, 0.9f), small)
        assertEquals(PadSnap.MARGIN, corner.x, 1e-6f)
        assertEquals(1f - PadSnap.MARGIN, corner.y, 1e-6f)
        val grid = snapPosition(Fraction(0.3f, 0.3f), emptyList(), Fraction(0.9f, 0.9f), small)
        val steps = grid.x / PadSnap.GRID
        assertEquals(steps, Math.round(steps).toFloat(), 1e-3f)
    }

    @Test
    fun collidesUsesTheSummedRadiiWithAGap() {
        val other = Occupant(Fraction(0.5f, 0.5f), Fraction(0.05f, 0.05f))
        assertTrue(collides(Fraction(0.5f, 0.5f), small, other))
        assertFalse(collides(Fraction(0.7f, 0.5f), small, other))
    }
}
