package dev.susanoo.app.engine

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class PauseInputTest {
    @Test
    fun the_pad_is_drawn_running_and_under_the_pause_window() {
        assertTrue(PauseInput.padDrawn(EnginePhase.RUNNING, padOnMainScreen = true, pickerOpen = false))
        assertTrue(PauseInput.padDrawn(EnginePhase.PAUSED, padOnMainScreen = true, pickerOpen = false))
    }

    @Test
    fun the_pad_is_not_drawn_on_the_other_screen_nor_under_the_picker_nor_before_or_after_the_game() {
        assertFalse(PauseInput.padDrawn(EnginePhase.RUNNING, padOnMainScreen = false, pickerOpen = false))
        assertFalse(PauseInput.padDrawn(EnginePhase.PAUSED, padOnMainScreen = false, pickerOpen = false))
        assertFalse(PauseInput.padDrawn(EnginePhase.PAUSED, padOnMainScreen = true, pickerOpen = true))
        assertFalse(PauseInput.padDrawn(EnginePhase.STARTING, padOnMainScreen = true, pickerOpen = false))
        assertFalse(PauseInput.padDrawn(EnginePhase.FAILED, padOnMainScreen = true, pickerOpen = false))
        assertFalse(PauseInput.padDrawn(EnginePhase.ENDED, padOnMainScreen = true, pickerOpen = false))
    }

    @Test
    fun the_pad_is_inert_only_under_the_pause_window() {
        assertTrue(PauseInput.padInert(EnginePhase.PAUSED))
        assertFalse(PauseInput.padInert(EnginePhase.RUNNING))
        assertFalse(PauseInput.padInert(EnginePhase.STARTING))
        assertFalse(PauseInput.padInert(EnginePhase.FAILED))
        assertFalse(PauseInput.padInert(EnginePhase.ENDED))
    }

    /** No touch leak: while paused, the blocking layer takes the picture and the pad. */
    @Test
    fun a_paused_game_blocks_the_picture_and_the_pad_and_nothing_else() {
        assertTrue(PauseInput.blocksPicture(EnginePhase.PAUSED))
        assertFalse(PauseInput.blocksPicture(EnginePhase.RUNNING))
        assertFalse(PauseInput.blocksPicture(EnginePhase.STARTING))
        assertFalse(PauseInput.blocksPicture(EnginePhase.FAILED))
        assertFalse(PauseInput.blocksPicture(EnginePhase.ENDED))
    }

    /** No accessibility route into a blocked pad: it is hidden while paused. */
    @Test
    fun the_pad_is_not_accessible_while_the_pause_blocks_it() {
        assertTrue(PauseInput.padAccessible(EnginePhase.RUNNING, padDrawn = true))
        assertFalse(PauseInput.padAccessible(EnginePhase.PAUSED, padDrawn = true))
        assertFalse(PauseInput.padAccessible(EnginePhase.RUNNING, padDrawn = false))
    }
}
