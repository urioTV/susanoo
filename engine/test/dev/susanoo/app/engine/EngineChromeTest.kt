package dev.susanoo.app.engine

import org.junit.Assert.assertEquals
import org.junit.Test

class EngineChromeTest {
    private fun lit(seconds: Float): List<Int> =
        indicatorLitCells(seconds).withIndex().filter { it.value }.map { it.index }

    @Test
    fun `the start-up indicator starts at the left and runs right then left`() {
        assertEquals(listOf(0, 1, 2), lit(0f))
        assertEquals(listOf(3, 4, 5), lit(0.5f)) // 3 cells in 0.5 s
        assertEquals(listOf(6, 7, 8), lit(1f)) // the right end
        assertEquals(listOf(3, 4, 5), lit(1.5f)) // and back
        assertEquals(listOf(0, 1, 2), lit(2f)) // a full cycle is two seconds
    }

    @Test
    fun `exactly three cells are lit at every time, and a negative time is the start`() {
        var seconds = 0f
        while (seconds < 10f) {
            assertEquals("at $seconds s", 3, indicatorLitCells(seconds).count { it })
            seconds += 0.1f
        }
        assertEquals(listOf(0, 1, 2), lit(-3f))
    }

    /**
     * The pause window's geometry, from the legacy captures (08/16 at 390 dpi,
     * 2.4375 px/dp): a 244 dp window, rows of 200 x 48 dp with 14 dp between them,
     * four rows (Continue, Controls, Hide pad, Back to library), and the window is
     * 316 dp high: 8 dp top padding, a 30 dp heading line, 18 dp, the rows, 26 dp.
     */
    @Test
    fun the_pause_window_keeps_the_legacy_geometry() {
        assertEquals(244f, ChromeMetrics.WindowWidth.value, 0f)
        assertEquals(200f, ChromeMetrics.ButtonWidth.value, 0f)
        assertEquals(48f, ChromeMetrics.RowHeight.value, 0f)
        assertEquals(14f, ChromeMetrics.RowGap.value, 0f)
        val rows = 4
        val continueTop = 8f + 30f + 18f
        assertEquals(56f, continueTop, 0f)
        val lastRowBottom = continueTop + rows * 48f + (rows - 1) * 14f
        assertEquals(290f, lastRowBottom, 0f)
        assertEquals(316f, lastRowBottom + 26f, 0f)
    }
}
