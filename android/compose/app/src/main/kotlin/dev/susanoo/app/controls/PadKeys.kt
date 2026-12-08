package dev.susanoo.app.controls

/**
 * The on-screen pad's keys, as the stored layouts name them.
 *
 * Port of `susanoo_core::gamepad` (`PadKey`, `PadAction`, `key_label`). The
 * numbers are Android's `KeyEvent.KEYCODE_*` values, which the stored layouts
 * keep, and the engine maps them to its own scancodes
 * (`susanoo-app/src/keys.rs`). The wire codes of the four launcher actions
 * (-1001, -1002, -1003, -1007) are part of the stored format and must not move.
 */

/** Android `KeyEvent` key codes the pad and the physical-pad matcher use. */
object AndroidKeyCode {
    const val BACK = 4
    const val DPAD_UP = 19
    const val DPAD_DOWN = 20
    const val DPAD_LEFT = 21
    const val DPAD_RIGHT = 22
    /** `KEYCODE_A`; `KEYCODE_A..KEYCODE_Z` are 29..54. */
    const val A = 29
    const val Z = 54
    /** `KEYCODE_0`; `KEYCODE_0..KEYCODE_9` are 7..16. */
    const val DIGIT_0 = 7
    const val DIGIT_9 = 16
    const val ALT_LEFT = 57
    const val SHIFT_LEFT = 59
    const val TAB = 61
    const val SPACE = 62
    const val ENTER = 66
    const val DEL = 67
    const val MENU = 82
    const val ESCAPE = 111
    const val BUTTON_A = 96
    const val BUTTON_B = 97
    const val BUTTON_X = 99
    const val BUTTON_Y = 100
    const val BUTTON_L1 = 102
    const val BUTTON_R1 = 103
    const val BUTTON_THUMBL = 106
    const val BUTTON_THUMBR = 107
    const val BUTTON_START = 108
    const val BUTTON_SELECT = 109
    const val BUTTON_MODE = 110
}

/** Launcher actions a pad button can trigger instead of sending a key. */
enum class PadAction(val wireName: String, val defaultLabel: String, val code: Int) {
    /** Show or hide the soft keyboard. */
    TOGGLE_KEYBOARD("\$susanooKeyboard", "KEY", -1001),

    /** Toggle fast-forward. */
    TOGGLE_FAST_FORWARD("\$toggleFastForward", ">>", -1002),

    /** Toggle auto-fire. */
    TOGGLE_AUTO_PULSE("\$susanooAutoPulse", "AUTO", -1003),

    /** Toggle online translation. */
    TOGGLE_ONLINE_TRANSLATION("\$susanooTranslation", "T", -1007);

    /** Every action is a latched switch (`pad_state::is_toggle`). */
    val isToggle: Boolean get() = true

    companion object {
        /** Action for a stored wire name, or `null`. */
        fun fromWireName(name: String): PadAction? = entries.firstOrNull { it.wireName == name }
    }
}

/** What a pad button sends: an Android key code, or a launcher action. */
sealed class PadKey {
    /** Wire code: the Android key code, or the action's negative code. */
    abstract val code: Int

    /** Label drawn when the layout does not name one. */
    abstract val defaultLabel: String

    /** An Android key code forwarded to the engine. */
    data class Key(val keyCode: Int) : PadKey() {
        override val code: Int get() = keyCode
        override val defaultLabel: String get() = keyLabel(keyCode)
    }

    /** A launcher action. */
    data class Action(val action: PadAction) : PadKey() {
        override val code: Int get() = action.code
        override val defaultLabel: String get() = action.defaultLabel
    }

    companion object {
        /**
         * Parses a key name as the stored layouts and the editor's picker write it:
         * `KeyA`, `Enter`, `AltLeft`, and the short picker forms `Esc`, `Shift`.
         * An unknown name is `Key(0)`, a key nothing presses, as in Rust.
         */
        fun fromName(name: String): PadKey {
            PadAction.fromWireName(name)?.let { return Action(it) }
            val code = when (name) {
                "Enter" -> 66
                "Escape", "Esc" -> 111
                "Tab" -> 61
                "Space" -> 62
                "AltLeft", "Alt" -> 57
                "ShiftLeft", "Shift" -> 59
                "Del" -> 67
                "Up" -> 19
                "Down" -> 20
                "Left" -> 21
                "Right" -> 22
                // KEYCODE_MENU: no engine binding; old files still round-trip.
                "Menu" -> 82
                else -> if (name.startsWith("Key")) letterCode(name.removePrefix("Key")) else 0
            }
            return Key(code)
        }
    }
}

/** Keys the pad editor offers, in the order its picker lists them. */
val PAD_KEY_NAMES: List<String> = listOf(
    "\$susanooKeyboard", "\$toggleFastForward",
    "Up", "Down", "Left", "Right", "Enter", "Esc", "Shift", "Space", "Alt", "Tab", "Del",
) + ('A'..'Z').map { "Key$it" }

private fun letterCode(letter: String): Int {
    val byte = letter.firstOrNull() ?: return 0
    return when (byte) {
        in 'A'..'Z' -> AndroidKeyCode.A + (byte - 'A')
        in '0'..'9' -> AndroidKeyCode.DIGIT_0 + (byte - '0')
        else -> 0
    }
}

/** Display label for an Android key code, as `key_label` draws it. */
fun keyLabel(code: Int): String = when (code) {
    in AndroidKeyCode.A..AndroidKeyCode.Z -> ('A' + (code - AndroidKeyCode.A)).toString()
    in AndroidKeyCode.DIGIT_0..AndroidKeyCode.DIGIT_9 -> ('0' + (code - AndroidKeyCode.DIGIT_0)).toString()
    AndroidKeyCode.DPAD_UP -> "Up"
    AndroidKeyCode.DPAD_DOWN -> "Down"
    AndroidKeyCode.DPAD_LEFT -> "Left"
    AndroidKeyCode.DPAD_RIGHT -> "Right"
    AndroidKeyCode.ALT_LEFT -> "Alt"
    AndroidKeyCode.SHIFT_LEFT -> "Shift"
    AndroidKeyCode.TAB -> "Tab"
    AndroidKeyCode.SPACE -> "Space"
    AndroidKeyCode.ENTER -> "Enter"
    AndroidKeyCode.DEL -> "Del"
    AndroidKeyCode.MENU -> "Menu"
    AndroidKeyCode.ESCAPE -> "Esc"
    else -> "?"
}
