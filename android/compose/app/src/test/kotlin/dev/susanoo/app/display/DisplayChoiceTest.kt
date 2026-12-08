package dev.susanoo.app.display

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class DisplayChoiceTest {
    private val presentation = DisplayChoice.FLAG_PRESENTATION

    private fun display(
        id: Int,
        isDefault: Boolean = false,
        isValid: Boolean = true,
        flags: Int = presentation,
    ) = DisplayCandidate(id, isDefault, isValid, flags)

    @Test
    fun `the default display is never the panel`() {
        assertNull(DisplayChoice.pick(listOf(display(0, isDefault = true))))
    }

    @Test
    fun `the first usable display in the system's order is chosen, whatever its id`() {
        val chosen = DisplayChoice.pick(listOf(display(0, isDefault = true), display(7), display(2)))
        assertEquals(7, chosen?.id)
    }

    @Test
    fun `a display without FLAG_PRESENTATION is refused, not forced`() {
        val list = listOf(display(0, isDefault = true), display(3, flags = 0))
        assertNull(DisplayChoice.pick(list))
        assertEquals(1, DisplayChoice.othersCount(list))
    }

    @Test
    fun `an invalid display is skipped for a usable one after it`() {
        val list = listOf(display(0, isDefault = true), display(1, isValid = false), display(2))
        assertEquals(2, DisplayChoice.pick(list)?.id)
    }

    @Test
    fun `no displays at all means no panel`() {
        assertNull(DisplayChoice.pick(emptyList()))
        assertEquals(0, DisplayChoice.othersCount(emptyList()))
    }

    @Test
    fun `the flag test looks at the bit only`() {
        assertTrue(DisplayChoice.usable(display(1, flags = presentation or 0x100)))
        assertFalse(DisplayChoice.usable(display(1, flags = 0x100)))
    }
}
