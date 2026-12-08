package dev.susanoo.app.launcher

import org.junit.Assert.assertEquals
import org.junit.Test

/**
 * The volume and scan-depth sliders read a touch position on the legacy 100 dp
 * track: the ends reach the range's ends, the middle is the middle, and the
 * result never leaves the range.
 */
class SliderMathTest {
    @Test
    fun theTrackEndsAreTheRangeEnds() {
        assertEquals(0, SliderMath.valueAt(0f, 100f, 0..100))
        assertEquals(100, SliderMath.valueAt(100f, 100f, 0..100))
        assertEquals(1, SliderMath.valueAt(0f, 100f, 1..8))
        assertEquals(8, SliderMath.valueAt(100f, 100f, 1..8))
    }

    @Test
    fun theMiddleOfTheTrackIsTheMiddleOfTheRange() {
        assertEquals(50, SliderMath.valueAt(50f, 100f, 0..100))
        assertEquals(5, SliderMath.valueAt(50f, 100f, 1..8))
    }

    @Test
    fun aTouchOutsideTheTrackIsClamped() {
        assertEquals(0, SliderMath.valueAt(-40f, 100f, 0..100))
        assertEquals(100, SliderMath.valueAt(180f, 100f, 0..100))
        assertEquals(8, SliderMath.valueAt(180f, 100f, 1..8))
    }

    @Test
    fun theValueSnapsToTheStep() {
        assertEquals(20, SliderMath.valueAt(24f, 100f, 0..100, step = 10))
        assertEquals(30, SliderMath.valueAt(26f, 100f, 0..100, step = 10))
    }

    @Test
    fun theHandleFractionMirrorsTheValue() {
        assertEquals(0f, SliderMath.fraction(0, 0..100), 0.001f)
        assertEquals(0.5f, SliderMath.fraction(50, 0..100), 0.001f)
        assertEquals(1f, SliderMath.fraction(100, 0..100), 0.001f)
        assertEquals(3f / 7f, SliderMath.fraction(4, 1..8), 0.001f)
    }
}
