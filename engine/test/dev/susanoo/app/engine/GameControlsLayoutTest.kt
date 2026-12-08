package dev.susanoo.app.engine

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class GameControlsLayoutTest {
    private val eps = 0.01f

    private fun assertRect(expected: DpRect, actual: DpRect?) {
        assertNotNull(actual)
        assertEquals(expected.left, actual!!.left, eps)
        assertEquals(expected.top, actual.top, eps)
        assertEquals(expected.width, actual.width, eps)
        assertEquals(expected.height, actual.height, eps)
    }

    @Test
    fun landscapeKeepsTheFourByThreePictureCentredOverTheWholePadSurface() {
        val regions = GameControlsLayout.compute(960f, 480f, extraKeys = false)
        assertTrue(regions.landscape)
        assertRect(DpRect(160f, 0f, 640f, 480f), regions.picture)
        assertRect(DpRect(0f, 0f, 960f, 480f), regions.pad)
        assertNull(regions.extraKeys)
    }

    @Test
    fun landscapeWithExtraKeysPutsTheBarUnderThePictureAndNeverOverIt() {
        val regions = GameControlsLayout.compute(960f, 480f, extraKeys = true)
        val bar = regions.extraKeys!!
        assertRect(DpRect(0f, 424f, 960f, GameControlsLayout.EXTRA_KEYS_HEIGHT), bar)
        assertFalse(regions.picture.intersects(bar))
        // The pad is measured on the whole safe area, bar included: the layouts'
        // fractions are of the gameplay surface, and the bar takes its own touches.
        assertRect(DpRect(0f, 0f, 960f, 480f), regions.pad)
    }

    @Test
    fun portraitPutsThePictureOnTopAndMeasuresThePadOnTheWholeWindow() {
        val regions = GameControlsLayout.compute(400f, 800f, extraKeys = false)
        assertFalse(regions.landscape)
        assertRect(DpRect(0f, 0f, 400f, 300f), regions.picture)
        // The stored layouts were authored against the whole gameplay surface;
        // measuring them on the strip below the picture is what made the buttons
        // overlap (Enter drew at 0.784 of 500 dp, not of 800 dp).
        assertRect(DpRect(0f, 0f, 400f, 800f), regions.pad)
    }

    @Test
    fun portraitWithExtraKeysStacksPictureBarAndPadWithoutOverlap() {
        val regions = GameControlsLayout.compute(400f, 800f, extraKeys = true)
        val bar = regions.extraKeys!!
        assertRect(DpRect(0f, 300f, 400f, GameControlsLayout.EXTRA_KEYS_HEIGHT), bar)
        assertFalse(regions.picture.intersects(bar))
        assertRect(DpRect(0f, 0f, 400f, 800f), regions.pad)
    }

    @Test
    fun aTinyPortraitWindowGivesTheMissingRoomToThePictureNotTheBar() {
        val regions = GameControlsLayout.compute(200f, 200f, extraKeys = true)
        val bar = regions.extraKeys!!
        assertTrue(regions.picture.height <= 200f - GameControlsLayout.EXTRA_KEYS_HEIGHT)
        assertFalse(regions.picture.intersects(bar))
        assertTrue(bar.bottom <= regions.pad.bottom + eps)
    }

    @Test
    fun aPortraitPhoneDrawsItsBuiltInClusterBelowTheFourByThreePicture() {
        // 1080x2404 px at 2.625 (the screen the overlap was reported on): the
        // picture ends at 308 dp and the built-in portrait cluster starts lower,
        // so measuring the pad on the whole window puts no button on the picture.
        val regions = GameControlsLayout.compute(411.4f, 915.8f, extraKeys = true)
        assertRect(DpRect(0f, 0f, 411.4f, 308.55f), regions.picture)
        assertTrue(regions.extraKeys!!.bottom <= 364.56f)
        assertFalse(regions.picture.intersects(regions.extraKeys!!))
        assertEquals(915.8f, regions.pad.bottom, eps)
    }

    @Test
    fun everyRegionStaysInsideTheWindowAndNoneIsNegative() {
        for (width in listOf(0f, 40f, 320f, 411f, 800f, 1280f)) {
            for (height in listOf(0f, 30f, 200f, 411f, 900f)) {
                for (extra in listOf(false, true)) {
                    val regions = GameControlsLayout.compute(width, height, extra)
                    val all = listOfNotNull(regions.picture, regions.pad, regions.extraKeys)
                    for (rect in all) {
                        assertTrue("$rect in ${width}x$height", rect.width >= 0f && rect.height >= 0f)
                        assertTrue("$rect in ${width}x$height", rect.right <= width + eps && rect.bottom <= height + eps)
                    }
                    regions.extraKeys?.let { assertFalse(regions.picture.intersects(it)) }
                    // The pad covers the window; the bar sits inside it but is composed
                    // after it, so the bar takes the touches on its own strip first.
                    assertRect(DpRect(0f, 0f, width, height), regions.pad)
                }
            }
        }
    }
}
