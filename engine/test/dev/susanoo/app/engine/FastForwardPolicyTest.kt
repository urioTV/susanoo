package dev.susanoo.app.engine

import org.junit.Assert.assertEquals
import org.junit.Test

/** The pause menu's speed list: the game's own when given, sane when not. */
class FastForwardPolicyTest {
    @Test
    fun `the default is normal speed and four faster ones, 1x to 5x`() {
        assertEquals(listOf(1f, 2f, 3f, 4f, 5f), FastForwardPolicy.DEFAULT.map { it.multiplier })
        assertEquals(listOf("1x", "2x", "3x", "4x", "5x"), FastForwardPolicy.DEFAULT.map { it.label })
    }

    @Test
    fun `a game's own list is used as given, sorted and without duplicates`() {
        assertEquals(listOf(1f, 2f, 4f), FastForwardPolicy.fromExtra("1,2,4").map { it.multiplier })
        assertEquals(listOf(1f, 2f, 3.5f), FastForwardPolicy.fromExtra("3.5,2,2,1").map { it.multiplier })
        assertEquals(listOf("1x", "2x", "4x", "8x"), FastForwardPolicy.fromExtra("8,4,2").map { it.label })
    }

    @Test
    fun `nonsense falls back to the default and 1x is always offered`() {
        assertEquals(FastForwardPolicy.DEFAULT, FastForwardPolicy.fromExtra(null))
        assertEquals(FastForwardPolicy.DEFAULT, FastForwardPolicy.fromExtra(""))
        assertEquals(FastForwardPolicy.DEFAULT, FastForwardPolicy.fromExtra("fast"))
        assertEquals(FastForwardPolicy.DEFAULT, FastForwardPolicy.fromExtra("0,-2,17,NaN"))
        assertEquals(listOf(1f, 4f), FastForwardPolicy.fromExtra("4,4").map { it.multiplier })
    }

    @Test
    fun `the maximum multiplier is clamped, not accepted`() {
        assertEquals(listOf(1f, 16f), FastForwardPolicy.fromExtra("16").map { it.multiplier })
        assertEquals(
            "anything above the maximum is not offered at all: the default list stands",
            listOf(1f, 2f, 3f, 4f, 5f),
            FastForwardPolicy.fromExtra("32").map { it.multiplier },
        )
    }
}
