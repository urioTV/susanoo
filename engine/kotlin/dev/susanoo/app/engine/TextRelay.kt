package dev.susanoo.app.engine

/**
 * Turns the IME's text buffer into what the engine receives.
 *
 * `nativeText` appends, so the relay sends only what is new: the suffix the IME
 * added since the last change. Two cases the append-only call cannot express are
 * reported as nothing rather than guessed:
 *  * a shorter buffer (the player backspaced inside the IME's buffer) — that
 *    needs a key event or a contract extension;
 *  * a rewritten buffer (composition replaced the word) — sending it again
 *    would duplicate text.
 *
 * [reset] forgets the buffer when the field is cleared, so the next word starts
 * clean.
 */
class TextRelay {
    private var previous = ""

    /** The text to hand to the engine, or null when there is nothing to send. */
    fun feed(value: String): String? {
        val before = previous
        previous = value
        if (value == before) return null
        if (value.length > before.length && value.startsWith(before)) {
            return value.substring(before.length).ifEmpty { null }
        }
        return null
    }

    fun reset() {
        previous = ""
    }
}
