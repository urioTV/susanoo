package dev.susanoo.app.engine

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** What the IME's buffer turns into for the engine's append-only text call. */
class TextRelayTest {
    @Test
    fun `only the appended characters are sent`() {
        val relay = TextRelay()

        assertEquals("a", relay.feed("a"))
        assertEquals("bc", relay.feed("abc"))
        assertNull("the same buffer is not sent twice", relay.feed("abc"))
    }

    @Test
    fun `a deletion is not guessed as text`() {
        val relay = TextRelay()
        assertEquals("hey", relay.feed("hey"))

        assertNull(relay.feed("he"))
        // The next appended character is relative to what the IME now holds.
        assertEquals("y", relay.feed("hey"))
    }

    @Test
    fun `a rewritten buffer is not sent again`() {
        val relay = TextRelay()
        assertEquals("hello", relay.feed("hello"))

        assertNull("a composition rewrite must not duplicate text", relay.feed("help"))
        assertEquals("s", relay.feed("helps"))
    }

    @Test
    fun `reset forgets the buffer`() {
        val relay = TextRelay()
        assertEquals("x", relay.feed("x"))

        relay.reset()
        assertEquals("y", relay.feed("y"))
        assertNull(relay.feed(""))
    }

    @Test
    fun `an empty change sends nothing`() {
        val relay = TextRelay()
        assertNull(relay.feed(""))
    }
}
