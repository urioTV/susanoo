package dev.susanoo.app.launcher

import androidx.compose.ui.graphics.toArgb
import kotlin.math.roundToInt
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Pins the palette and the cover-placeholder colours to the Rust UI's
 * `theme.rs` at c68799d. A port that drifts from those numbers is a visual
 * change, not a detail.
 */
class PixelColorsTest {
    private fun rgb(value: androidx.compose.ui.graphics.Color): Triple<Int, Int, Int> = Triple(
        (value.red * 255f).roundToInt(),
        (value.green * 255f).roundToInt(),
        (value.blue * 255f).roundToInt(),
    )

    @Test
    fun thePaletteIsTheRustThemesPalette() {
        assertEquals(0xFF0F1220.toInt(), Pixel.Bg.toArgb())
        assertEquals(0xFF1A1F33.toInt(), Pixel.Panel.toArgb())
        assertEquals(0xFF232A44.toInt(), Pixel.PanelHi.toArgb())
        assertEquals(0xFF2C3555.toInt(), Pixel.PanelActive.toArgb())
        assertEquals(0xFF0A0D18.toInt(), Pixel.InputBg.toArgb())
        assertEquals(0xFF3B4468.toInt(), Pixel.Border.toArgb())
        assertEquals(0xFF5A6699.toInt(), Pixel.BorderHi.toArgb())
        assertEquals(0xFFE8E6D9.toInt(), Pixel.Text.toArgb())
        assertEquals(0xFF9AA3C0.toInt(), Pixel.TextDim.toArgb())
        assertEquals(0xFF6B7495.toInt(), Pixel.TextFaint.toArgb())
        assertEquals(0xFFF2B33D.toInt(), Pixel.Accent.toArgb())
        assertEquals(0xFFFFD166.toInt(), Pixel.AccentHi.toArgb())
        assertEquals(0xFF1A1405.toInt(), Pixel.AccentText.toArgb())
        assertEquals(0xFFE5484D.toInt(), Pixel.Danger.toArgb())
        assertEquals(0xFF4CC38A.toInt(), Pixel.Success.toArgb())
        assertEquals(0xFF05070E.toInt(), Pixel.Shadow.toArgb())
    }

    @Test
    fun identityColoursMatchTheFixturesUsedByTheRustUi() {
        // FNV-1a 32 over the id, hue = hash % 360, HSL(0.55, 0.55) / (0.60, 0.22).
        assertEquals(Triple(203, 170, 77), rgb(identityColor("3473a5d5c7cb0a32")))
        assertEquals(Triple(90, 72, 22), rgb(identityColorDark("3473a5d5c7cb0a32")))
        assertEquals(Triple(83, 203, 77), rgb(identityColor("f5b0f8f5533d9558")))
        assertEquals(Triple(26, 90, 22), rgb(identityColorDark("f5b0f8f5533d9558")))
        assertEquals(Triple(100, 77, 203), rgb(identityColor("abc")))
        assertEquals(Triple(35, 22, 90), rgb(identityColorDark("abc")))
    }

    @Test
    fun anIdentityColourIsStableAndTheDarkVariantIsDarker() {
        assertEquals(identityColor("abc"), identityColor("abc"))
        assertNotEquals(identityColor("abc"), identityColor("xyz"))

        val bright = identityColor("game-1")
        val dark = identityColorDark("game-1")
        val luminance = { colour: androidx.compose.ui.graphics.Color ->
            colour.red + colour.green + colour.blue
        }
        assertTrue("the dark companion is darker", luminance(dark) < luminance(bright))
    }

    @Test
    fun theCoverInitialFallsBackToAQuestionMark() {
        assertEquals("A", initialOf("  alpha quest"))
        assertEquals("?", initialOf(""))
    }
}
