package dev.susanoo.app.engine

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** The soft keyboard as the host holds it: NONE is no request, only HIDE hides. */
class SoftKeyboardTest {
    @Test
    fun aNewHostWantsNoKeyboardAndHasNothingPending() {
        val keyboard = SoftKeyboard()
        assertFalse(keyboard.wanted)
        assertEquals(ImeRequest.NONE, keyboard.pending)
    }

    @Test
    fun noRequestFromTheEngineChangesNothing() {
        val keyboard = SoftKeyboard()
        keyboard.engineRequest(ImeRequest.NONE)
        assertFalse(keyboard.wanted)
        assertEquals(ImeRequest.NONE, keyboard.pending)

        keyboard.engineRequest(ImeRequest.SHOW)
        keyboard.consumed()
        keyboard.engineRequest(ImeRequest.NONE)
        assertTrue("a poll with no new request does not hide the keyboard", keyboard.wanted)
        assertEquals(ImeRequest.NONE, keyboard.pending)
    }

    @Test
    fun aShowIsWantedAndPendingUntilTheUiConsumesIt() {
        val keyboard = SoftKeyboard()
        keyboard.engineRequest(ImeRequest.SHOW)
        assertTrue(keyboard.wanted)
        assertEquals(ImeRequest.SHOW, keyboard.pending)
        keyboard.consumed()
        assertTrue(keyboard.wanted)
        assertEquals(ImeRequest.NONE, keyboard.pending)
    }

    @Test
    fun aHideTakesTheKeyboardDownAndIsPendingUntilConsumed() {
        val keyboard = SoftKeyboard()
        keyboard.engineRequest(ImeRequest.SHOW)
        keyboard.consumed()
        keyboard.engineRequest(ImeRequest.HIDE)
        assertFalse(keyboard.wanted)
        assertEquals(ImeRequest.HIDE, keyboard.pending)
        keyboard.consumed()
        assertEquals(ImeRequest.NONE, keyboard.pending)
    }

    @Test
    fun leavingTheInputTakesDownOnlyWhatWasUp() {
        val keyboard = SoftKeyboard()
        keyboard.release()
        assertEquals("nothing was up: nothing to take down", ImeRequest.NONE, keyboard.pending)

        keyboard.engineRequest(ImeRequest.SHOW)
        keyboard.consumed()
        keyboard.release()
        assertFalse(keyboard.wanted)
        assertEquals(ImeRequest.HIDE, keyboard.pending)
    }

    @Test
    fun theKeyTogglesAndTheBackGestureHides() {
        val keyboard = SoftKeyboard()
        keyboard.toggle()
        assertTrue(keyboard.wanted)
        keyboard.consumed()
        keyboard.toggle()
        assertFalse(keyboard.wanted)
        assertEquals(ImeRequest.HIDE, keyboard.pending)
        keyboard.consumed()
        keyboard.hide()
        assertEquals("a hide of a hidden keyboard is no request", ImeRequest.NONE, keyboard.pending)
    }
}
