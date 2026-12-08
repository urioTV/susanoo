package dev.susanoo.app.launcher

import android.view.KeyEvent
import dev.susanoo.app.engine.SourceMask

/** Which editor keys belong to launcher navigation rather than the text cursor. */
internal enum class EditorExit { LEFT, RIGHT, UP, DOWN, BACK }

internal fun editorExit(key: Int, eventSource: Int, deviceSources: Int?): EditorExit? {
    if (key == KeyEvent.KEYCODE_BUTTON_B || key == KeyEvent.KEYCODE_ESCAPE) return EditorExit.BACK
    if (!SourceMask.isPad(eventSource) && !SourceMask.isPad(deviceSources ?: 0)) return null
    return when (key) {
        KeyEvent.KEYCODE_DPAD_LEFT -> EditorExit.LEFT
        KeyEvent.KEYCODE_DPAD_RIGHT -> EditorExit.RIGHT
        KeyEvent.KEYCODE_DPAD_UP -> EditorExit.UP
        KeyEvent.KEYCODE_DPAD_DOWN -> EditorExit.DOWN
        else -> null
    }
}
