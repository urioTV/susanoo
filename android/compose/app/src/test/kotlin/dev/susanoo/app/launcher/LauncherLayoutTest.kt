package dev.susanoo.app.launcher

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** The shelf's geometry: a portrait case, sized so the neighbours still peek in. */
class LauncherLayoutTest {
    @Test
    fun landscapeCasesAreHeightBoundAndTheNextOnesPeekIn() {
        val case = LauncherLayout.caseSize(986f, 392f)
        assertEquals(0.74f, case.width / case.height, 0.01f)
        // At least four cases, shrunk, fit across the row.
        val visible = (0 until 4).sumOf { LauncherLayout.caseSize(986f, 392f).width * scaleAt(it.toFloat()) + 14.0 }
        assertTrue(visible.toFloat() + 28f <= 986f)
    }

    @Test
    fun portraitCasesTakeMoreOfTheWidthButStayPortrait() {
        val case = LauncherLayout.caseSize(393f, 874f)
        assertTrue(case.width in 160f..200f)
        assertTrue(case.height > case.width)
    }

    @Test
    fun aTinyWindowStillGetsAUsableCase() {
        assertEquals(LauncherLayout.MIN_WIDTH, LauncherLayout.caseSize(90f, 60f).width, 0.01f)
    }

    /** The same falloff the shelf draws, so the test measures what the screen shows. */
    private fun scaleAt(distance: Float): Double =
        if (distance >= 0f) 1.0 / (1.0 + 0.60 * distance) else 1.0 / (1.0 + 0.20 * -distance)
}
