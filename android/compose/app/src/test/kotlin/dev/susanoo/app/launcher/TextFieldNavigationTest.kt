package dev.susanoo.app.launcher

import android.view.KeyEvent
import dev.susanoo.app.engine.SourceMask
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class TextFieldNavigationTest {
    @Test
    fun controllerArrowsLeaveTheFieldInTheirDirection() {
        val directions = mapOf(
            KeyEvent.KEYCODE_DPAD_LEFT to EditorExit.LEFT,
            KeyEvent.KEYCODE_DPAD_RIGHT to EditorExit.RIGHT,
            KeyEvent.KEYCODE_DPAD_UP to EditorExit.UP,
            KeyEvent.KEYCODE_DPAD_DOWN to EditorExit.DOWN,
        )
        for ((key, direction) in directions) {
            assertEquals(direction, editorExit(key, SourceMask.SOURCE_GAMEPAD, null))
            assertEquals(direction, editorExit(key, SourceMask.SOURCE_DPAD, null))
            assertEquals(direction, editorExit(key, SourceMask.SOURCE_KEYBOARD, SourceMask.SOURCE_GAMEPAD))
        }
    }

    @Test
    fun keyboardArrowsStillEditText() {
        assertNull(editorExit(KeyEvent.KEYCODE_DPAD_LEFT, SourceMask.SOURCE_KEYBOARD, null))
        assertNull(editorExit(KeyEvent.KEYCODE_DPAD_RIGHT, SourceMask.SOURCE_KEYBOARD, null))
        assertNull(editorExit(KeyEvent.KEYCODE_DPAD_DOWN, SourceMask.SOURCE_KEYBOARD, SourceMask.SOURCE_KEYBOARD or SourceMask.SOURCE_DPAD))
        assertNull(editorExit(KeyEvent.KEYCODE_B, SourceMask.SOURCE_KEYBOARD, null))
    }

    @Test
    fun bAndEscapeExitButAAndEnterKeepTheirExistingBehavior() {
        assertEquals(EditorExit.BACK, editorExit(KeyEvent.KEYCODE_BUTTON_B, 0, null))
        assertEquals(EditorExit.BACK, editorExit(KeyEvent.KEYCODE_ESCAPE, SourceMask.SOURCE_KEYBOARD, null))
        assertNull(editorExit(KeyEvent.KEYCODE_BUTTON_A, SourceMask.SOURCE_GAMEPAD, null))
        assertNull(editorExit(KeyEvent.KEYCODE_ENTER, SourceMask.SOURCE_KEYBOARD, null))
    }
}
