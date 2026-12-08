package dev.susanoo.app.engine

import java.util.concurrent.Executor
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * The host's contract with the engine: one create, one start — and only once
 * the engine owns a surface — input dropped while paused, one error taken per
 * failure, and stop before destroy on the way out.
 */
class EngineHostTest {
    private fun host(transport: FakeTransport) = EngineHost(transport, surfaceExecutor = Executor { it.run() })

    private fun readyHost(transport: FakeTransport): EngineHost {
        val host = host(transport)
        assertTrue(host.create("context", 2f))
        assertTrue(host.startGame("/games/Test", "Test"))
        host.surfaces.available("surface", 800, 480)
        assertTrue(host.startIfReady())
        return host
    }

    @Test
    fun `create is called once and keeps the engine handle`() {
        val transport = FakeTransport()
        val host = host(transport)

        assertTrue(host.create("context", 2.75f))
        assertTrue(host.create("context", 2.75f))
        assertEquals(1, transport.callsNamed("create").size)
        assertEquals(listOf("context", 2.75f), transport.callsNamed("create").single().args)
        assertEquals(42L, host.handle)
    }

    @Test
    fun `a missing engine library is reported instead of thrown`() {
        val transport = FakeTransport()
        transport.availability = "libsusanoo.so is not in this APK"
        val host = host(transport)

        assertFalse(host.create("context", 1f))
        assertEquals("libsusanoo.so is not in this APK", host.startupFailure)
        val poll = host.poll()
        assertEquals(EngineState.FAILED, poll.state)
        assertEquals("libsusanoo.so is not in this APK", poll.error)
        assertFalse(host.startGame("/games/Test", "Test"))
    }

    @Test
    fun `the game starts only after a surface attached, and only once per process`() {
        val transport = FakeTransport()
        val host = host(transport)
        assertTrue(host.create("context", 2f))

        assertTrue(host.startGame("/games/Test", "Test"))
        assertEquals("start must wait for a surface", 0, transport.callsNamed("start").size)
        assertFalse(host.startIfReady())

        host.surfaces.available("surface", 800, 480)
        assertTrue(host.startIfReady())
        val start = transport.callsNamed("start").single()
        assertEquals(42L, start.args[0])
        assertEquals("/games/Test", start.args[1])
        assertEquals("Test", start.args[2])

        assertFalse(host.startGame("/games/Other", "Other"))
        assertFalse(host.startIfReady())
        assertEquals(1, transport.callsNamed("start").size)
    }

    @Test
    fun `a surface that failed to attach never starts the game`() {
        val transport = FakeTransport()
        transport.surfaceResult = -1
        val host = host(transport)
        assertTrue(host.create("context", 2f))
        assertTrue(host.startGame("/games/Test", "Test"))

        host.surfaces.available("surface", 800, 480)

        assertFalse(host.startIfReady())
        assertEquals(0, transport.callsNamed("start").size)
    }

    @Test
    fun `a refused start is a failure the overlay can show`() {
        val transport = FakeTransport()
        transport.startResult = -1
        val host = host(transport)
        assertTrue(host.create("context", 2f))
        assertTrue(host.startGame("/games/Test", "Test"))
        host.surfaces.available("surface", 800, 480)

        assertFalse(host.startIfReady())
        assertNotNull(host.startupFailure)
        assertEquals(EngineState.FAILED, host.poll().state)
        assertEquals(host.startupFailure, host.poll().error)
    }

    @Test
    fun `input is dropped while the game is paused`() {
        val transport = FakeTransport()
        val host = readyHost(transport)

        host.setGamePaused(true)
        host.key(66, true, false, 0)
        host.text("a")
        host.touch(1, 0, 10f, 20f)
        host.padButton(3, 96, true)
        host.padAxis(3, 0, 0.5f)

        assertEquals(listOf("setGamePaused"), transport.names().filter { it != "create" && it != "surface" && it != "start" })
        assertEquals(true, transport.callsNamed("setGamePaused").first().args[1])
        assertTrue("nothing reached the paused game", transport.callsNamed("key").isEmpty())

        host.setGamePaused(false)
        host.key(66, true, false, 0)
        host.text("a")
        host.touch(1, 2, 10f, 20f)
        host.padButton(3, 96, true)
        host.padAxis(3, 1, -0.25f)

        assertEquals(listOf(42L, 66, true, false, 0), transport.callsNamed("key").single().args)
        assertEquals(listOf(42L, "a"), transport.callsNamed("text").single().args)
        assertEquals(listOf(42L, 1L, 2, 10f, 20f), transport.callsNamed("touch").single().args)
        assertEquals(listOf(42L, 3, 96, true), transport.callsNamed("padButton").single().args)
        assertEquals(listOf(42L, 3, 1, -0.25f), transport.callsNamed("padAxis").single().args)
    }

    @Test
    fun `speed is forwarded and refuses nonsense`() {
        val transport = FakeTransport()
        val host = readyHost(transport)

        host.setSpeed(4f)
        host.setSpeed(-2f)
        host.setSpeed(Float.NaN)

        assertEquals(1, transport.callsNamed("setSpeed").size)
        assertEquals(listOf(42L, 4f), transport.callsNamed("setSpeed").single().args)
        assertEquals(4f, host.currentSpeed)
    }

    @Test
    fun `poll reads every field and takes an error only on failure`() {
        val transport = FakeTransport()
        val host = readyHost(transport)
        transport.stateCode = EngineState.RUNNING.code
        transport.stage = 4
        transport.stageText = "fonts"
        transport.exitCode = 0
        transport.firstFrame = true
        transport.imeCode = ImeRequest.SHOW.code
        transport.keepScreenOn = true
        transport.fullscreen = true

        val running = host.poll()
        assertEquals(EngineState.RUNNING, running.state)
        assertEquals(4, running.stage)
        assertEquals("fonts", running.stageText)
        assertTrue(running.firstFramePresented)
        assertEquals(ImeRequest.SHOW, running.ime)
        assertTrue(running.keepScreenOn)
        assertTrue(running.fullscreen)
        assertTrue("no error is taken while the engine runs", transport.callsNamed("takeError").isEmpty())

        transport.stateCode = EngineState.FAILED.code
        transport.error = "bitmap too large"
        val failed = host.poll()
        assertEquals(EngineState.FAILED, failed.state)
        assertEquals("bitmap too large", failed.error)
        assertEquals(1, transport.callsNamed("takeError").size)
    }

    @Test
    fun `close releases the surface then stops and destroys, once`() {
        val transport = FakeTransport()
        val host = readyHost(transport)

        host.close()
        host.close()

        assertEquals(
            listOf("create", "surface", "start", "surfaceGone", "stop", "destroy"),
            transport.names(),
        )
        assertEquals(0L, host.handle)
        assertTrue(host.isClosed)

        host.key(4, true, false, 0)
        assertEquals("a closed engine gets no input", 0, transport.callsNamed("key").size)
    }

    @Test
    fun `a profile change keeps the engine and only releases the surface`() {
        val transport = FakeTransport()
        val host = readyHost(transport)
        host.surfaces.releaseAttached()

        assertEquals(listOf("create", "surface", "start", "surfaceGone"), transport.names())
        assertEquals(42L, host.handle)
        assertFalse(host.isClosed)

        // The recreated activity brings a new generation: still one game.
        host.surfaces.available("new-surface", 1080, 2404)
        assertFalse("the game is not started twice", host.startIfReady())
        assertEquals(1, transport.callsNamed("start").size)
    }

    @Test
    fun `the process keeps one host and releases it`() {
        EngineProcess.resetForTest()
        try {
            val transport = FakeTransport()
            val first = EngineProcess.acquire { EngineHost(transport, surfaceExecutor = Executor { it.run() }) }
            val second = EngineProcess.acquire { EngineHost(FakeTransport(), surfaceExecutor = Executor { it.run() }) }

            assertSame(first, second)
            assertEquals("the factory ran once", 0, transport.callsNamed("create").size)

            EngineProcess.release()
            assertNull(EngineProcess.current())
            assertTrue(first.isClosed)
        } finally {
            EngineProcess.resetForTest()
        }
    }
}
