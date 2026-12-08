package dev.susanoo.app.display

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class PanelLayoutTest {
    @Test
    fun `the background shows alone and the controls show nothing else`() {
        val regions = PanelLayout.regions(PanelView.BACKGROUND, padSwitchVisible = true)
        assertTrue(regions.background)
        assertFalse(regions.controls)
        assertFalse(regions.padSwitch)
    }

    @Test
    fun `off shows nothing`() {
        val regions = PanelLayout.regions(PanelView.OFF, padSwitchVisible = true)
        assertFalse(regions.background || regions.controls || regions.padSwitch)
    }

    @Test
    fun `the controls show the pad switch only when it is visible`() {
        assertTrue(PanelLayout.regions(PanelView.CONTROLS, padSwitchVisible = true).padSwitch)
        val hidden = PanelLayout.regions(PanelView.CONTROLS, padSwitchVisible = false)
        assertTrue(hidden.controls)
        assertFalse(hidden.padSwitch)
    }

    @Test
    fun `a row of eight fits six columns on a 360 dp panel, in two rows`() {
        assertEquals(PanelLayout.RowPlan(columns = 6, rows = 2), PanelLayout.rowPlan(360f, 8))
    }

    @Test
    fun `a narrow panel wraps the row instead of squeezing a button under 48 dp`() {
        // (300 + 8) / (48 + 8) = 5.5 -> 5 columns
        assertEquals(PanelLayout.RowPlan(columns = 5, rows = 2), PanelLayout.rowPlan(300f, 8))
        // Three buttons at 200 dp: 4 would fit, but there are only 3.
        assertEquals(PanelLayout.RowPlan(columns = 3, rows = 1), PanelLayout.rowPlan(200f, 3))
    }

    @Test
    fun `a panel too narrow for one button still gets one column`() {
        assertEquals(PanelLayout.RowPlan(columns = 1, rows = 4), PanelLayout.rowPlan(10f, 4))
        assertEquals(PanelLayout.RowPlan(columns = 1, rows = 4), PanelLayout.rowPlan(Float.NaN, 4))
        assertEquals(PanelLayout.RowPlan(columns = 1, rows = 4), PanelLayout.rowPlan(-5f, 4))
    }

    @Test
    fun `the pad sits beside the controls on a wide panel and below them on a tall panel`() {
        assertEquals(PanelLayout.Split(true, 326.4f), PanelLayout.split(960f, 540f))
        assertEquals(PanelLayout.Split(false, 268.8f), PanelLayout.split(540f, 960f))
    }

    @Test
    fun `a compact display leaves room for the pad instead of consuming it all`() {
        val layout = PanelLayout.split(300f, 220f)
        assertTrue(layout.controlsExtent in 48f..(300f - 28f - 12f - 48f))
        assertEquals(0f, PanelLayout.split(20f, 10f).controlsExtent)
    }

    @Test
    fun `no items means an empty plan`() {
        assertEquals(PanelLayout.RowPlan(0, 0), PanelLayout.rowPlan(360f, 0))
    }
}
