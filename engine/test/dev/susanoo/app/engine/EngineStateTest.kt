package dev.susanoo.app.engine

import org.junit.Assert.assertEquals
import org.junit.Test

/** The ABI's numbers and the phase the overlay draws for them. */
class EngineStateTest {
    @Test
    fun `state codes match the engine ABI`() {
        assertEquals(EngineState.CREATED, EngineState.fromCode(0))
        assertEquals(EngineState.STARTING, EngineState.fromCode(1))
        assertEquals(EngineState.RUNNING, EngineState.fromCode(2))
        assertEquals(EngineState.ENDED, EngineState.fromCode(3))
        assertEquals(EngineState.FAILED, EngineState.fromCode(4))
        // An unknown state is never treated as "running".
        assertEquals(EngineState.FAILED, EngineState.fromCode(9))
    }

    @Test
    fun `ime codes match the engine ABI`() {
        assertEquals(ImeRequest.NONE, ImeRequest.fromCode(-1))
        assertEquals(ImeRequest.HIDE, ImeRequest.fromCode(0))
        assertEquals(ImeRequest.SHOW, ImeRequest.fromCode(1))
        assertEquals(ImeRequest.NONE, ImeRequest.fromCode(7))
    }

    @Test
    fun `the running phase waits for the first game frame`() {
        val stateRunning = EnginePoll(state = EngineState.RUNNING, firstFramePresented = false)

        assertEquals(
            "state 2 alone is not a picture: a refresh must not end the start-up",
            EnginePhase.STARTING,
            phaseOf(stateRunning, paused = false),
        )
        assertEquals(
            EnginePhase.RUNNING,
            phaseOf(stateRunning.copy(firstFramePresented = true), paused = false),
        )
    }

    @Test
    fun `a paused game stays paused until it is resumed`() {
        val running = EnginePoll(state = EngineState.RUNNING, firstFramePresented = true)

        assertEquals(EnginePhase.PAUSED, phaseOf(running, paused = true))
        assertEquals(EnginePhase.RUNNING, phaseOf(running, paused = false))
    }

    @Test
    fun `failure and the end win over the other phases`() {
        val failed = EnginePoll(state = EngineState.FAILED, error = "no such game", firstFramePresented = true)
        val ended = EnginePoll(state = EngineState.ENDED, firstFramePresented = true)

        assertEquals(EnginePhase.FAILED, phaseOf(failed, paused = true))
        assertEquals(EnginePhase.FAILED, phaseOf(failed.copy(state = EngineState.STARTING), paused = false))
        assertEquals(EnginePhase.ENDED, phaseOf(ended, paused = true))
    }
}
