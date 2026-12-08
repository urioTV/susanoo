package dev.susanoo.app.display

import dev.susanoo.app.data.DisplayMode
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class SecondScreenPolicyTest {
    /** Brings a fresh Auto policy to a live game panel with pad switch visible. */
    private fun liveGame(): SecondScreenPolicy {
        val policy = SecondScreenPolicy()
        policy.setPhase(DisplayPhase.GAME)
        assertEquals(PanelStep.SHOW, policy.step(0))
        policy.surfaceRequested()
        val gen = policy.nextGeneration()
        assertTrue(policy.surfaceLive(gen))
        return policy
    }

    @Test
    fun `auto in front wants a panel at once`() {
        val policy = SecondScreenPolicy()
        assertEquals(DisplayMode.AUTO, policy.mode)
        assertTrue(policy.wanted())
        assertEquals(PanelStep.SHOW, policy.step(0))
    }

    @Test
    fun `single never wants a panel and hides a live one`() {
        val policy = liveGame()
        assertTrue(policy.setMode(DisplayMode.SINGLE))
        assertFalse(policy.wanted())
        assertEquals(PanelStep.HIDE, policy.step(0))
        assertEquals(PanelStep.KEEP, SecondScreenPolicy(DisplayMode.SINGLE).step(0))
    }

    @Test
    fun `background hides a live panel and the pad returns to the main screen`() {
        val policy = liveGame()
        assertTrue(policy.togglePad())
        assertTrue(policy.padOnSecondScreen())

        assertTrue(policy.setForeground(false))
        assertEquals(SurfaceState.ABSENT, policy.surface)
        assertFalse(policy.padOnSecondScreen())
        assertTrue(policy.padOnMainScreen())
        assertEquals(PanelStep.KEEP, policy.step(0))
        assertNull(policy.retryInMs(0))
    }

    @Test
    fun `coming back to the front asks for the panel at once`() {
        val policy = liveGame()
        policy.setForeground(false)
        policy.attemptFailed(1_000)
        assertNull(policy.retryAt)
        policy.setForeground(true)
        assertEquals(PanelStep.SHOW, policy.step(1_000))
    }

    @Test
    fun `the backoff table is short then flat and capped`() {
        assertEquals(2_000L, DisplayBackoff.delayMs(1))
        assertEquals(5_000L, DisplayBackoff.delayMs(2))
        assertEquals(15_000L, DisplayBackoff.delayMs(3))
        assertEquals(60_000L, DisplayBackoff.delayMs(4))
        assertEquals(300_000L, DisplayBackoff.delayMs(5))
        assertEquals(300_000L, DisplayBackoff.delayMs(99))
    }

    @Test
    fun `a failure waits for its backoff and never loops`() {
        val policy = SecondScreenPolicy()
        policy.attemptFailed(1_000)
        assertEquals(1, policy.failures)
        assertEquals(3_000L, policy.retryAt)
        assertEquals(PanelStep.KEEP, policy.step(2_999))
        assertEquals(1L, policy.retryInMs(2_999))
        assertEquals(PanelStep.SHOW, policy.step(3_000))
        assertNull(policy.retryInMs(3_000))

        policy.attemptFailed(3_000)
        assertEquals(2, policy.failures)
        assertEquals(8_000L, policy.retryAt)
    }

    @Test
    fun `a failure in single mode schedules no retry`() {
        val policy = SecondScreenPolicy(DisplayMode.SINGLE)
        policy.attemptFailed(0)
        assertNull(policy.retryAt)
        assertNull(policy.retryInMs(0))
    }

    @Test
    fun `choosing auto again or a display change clears the backoff`() {
        val policy = SecondScreenPolicy(DisplayMode.SINGLE)
        policy.attemptFailed(0)
        assertTrue(policy.setMode(DisplayMode.AUTO))
        assertEquals(0, policy.failures)
        assertEquals(PanelStep.SHOW, policy.step(0))

        policy.attemptFailed(0)
        assertEquals(PanelStep.KEEP, policy.step(1))
        policy.retryNow()
        assertEquals(PanelStep.SHOW, policy.step(1))
    }

    @Test
    fun `a presentation shows a background until its first frame and nothing interactive`() {
        val policy = SecondScreenPolicy()
        assertEquals(PanelView.OFF, policy.drawing())
        policy.setPhase(DisplayPhase.GAME)
        policy.surfaceRequested()
        assertEquals(SurfaceState.REQUESTED, policy.surface)
        assertEquals(PanelView.OFF, policy.view())
        assertEquals(PanelView.BACKGROUND, policy.drawing())
        assertFalse(policy.togglePad())
        assertFalse(policy.padSwitchVisible())
    }

    @Test
    fun `the library and the start-up show the background, a game shows the controls`() {
        val policy = SecondScreenPolicy()
        policy.surfaceRequested()
        assertTrue(policy.surfaceLive(policy.nextGeneration()))
        assertEquals(PanelView.BACKGROUND, policy.view())
        policy.setPhase(DisplayPhase.STARTING)
        assertEquals(PanelView.BACKGROUND, policy.view())
        policy.setPhase(DisplayPhase.GAME)
        assertEquals(PanelView.CONTROLS, policy.view())
        assertTrue(policy.padSwitchVisible())
    }

    @Test
    fun `the pad switch moves the pad to the panel and back, only in a live game`() {
        val policy = liveGame()
        assertTrue(policy.padOnMainScreen())
        assertFalse(policy.padOnSecondScreen())
        assertTrue(policy.togglePad())
        assertTrue(policy.padOnSecondScreen())
        assertFalse(policy.padOnMainScreen())
        assertTrue(policy.togglePad())
        assertTrue(policy.padOnMainScreen())

        policy.setPhase(DisplayPhase.LIBRARY)
        assertFalse(policy.togglePad())
    }

    @Test
    fun `losing the panel while the pad is on it puts the pad back on the main screen`() {
        val policy = liveGame()
        policy.togglePad()
        policy.attemptFailed(10)
        assertFalse(policy.padOnSecondScreen())
        assertTrue(policy.padOnMainScreen())
        assertFalse(policy.padOnPanel)
    }

    @Test
    fun `no pad on any screen when the platform offers no touch`() {
        val policy = liveGame()
        policy.setPadAvailable(false)
        assertFalse(policy.padOnMainScreen())
        assertFalse(policy.padOnSecondScreen())
        assertFalse(policy.padSwitchVisible())
    }

    @Test
    fun `a callback from a replaced presentation changes nothing`() {
        val policy = SecondScreenPolicy()
        policy.surfaceRequested()
        val old = policy.nextGeneration()
        policy.attemptFailed(0)
        policy.retryNow()
        policy.surfaceRequested()
        val fresh = policy.nextGeneration()

        assertFalse(policy.surfaceLive(old))
        assertEquals(SurfaceState.REQUESTED, policy.surface)
        assertFalse(policy.loseSurfaceIf(old))
        assertEquals(SurfaceState.REQUESTED, policy.surface)
        assertTrue(policy.surfaceLive(fresh))
        assertTrue(policy.loseSurfaceIf(fresh))
        assertEquals(SurfaceState.ABSENT, policy.surface)
    }

    @Test
    fun `a live surface is not requested again and a second request changes nothing`() {
        val policy = liveGame()
        policy.surfaceRequested()
        assertEquals(SurfaceState.LIVE, policy.surface)
    }

    @Test
    fun `setters report whether anything changed`() {
        val policy = SecondScreenPolicy()
        assertFalse(policy.setMode(DisplayMode.AUTO))
        assertFalse(policy.setPhase(DisplayPhase.LIBRARY))
        assertFalse(policy.setForeground(true))
        assertTrue(policy.setPhase(DisplayPhase.GAME))
    }
}
