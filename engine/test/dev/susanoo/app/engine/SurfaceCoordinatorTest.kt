package dev.susanoo.app.engine

import java.util.concurrent.Executor
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * The surface rules the engine's ABI depends on. Generations are the host's
 * promise that an attach and its release are ordered, and that a surface the
 * platform already destroyed never reaches the engine.
 */
class SurfaceCoordinatorTest {
    private class QueueExecutor : Executor {
        private val tasks = ArrayDeque<Runnable>()

        override fun execute(command: Runnable) {
            tasks.add(command)
        }

        fun drain() {
            while (tasks.isNotEmpty()) tasks.removeFirst().run()
        }
    }

    private fun coordinator(
        executor: Executor,
        transport: FakeTransport,
        logs: MutableList<String> = mutableListOf(),
    ) = SurfaceCoordinator(executor, transport, { 7L }, { logs += it })

    @Test
    fun `generations grow monotonically and are never reused`() {
        val queue = QueueExecutor()
        val transport = FakeTransport()
        val coordinator = coordinator(queue, transport)

        val first = coordinator.available("surface-a", 800, 480)
        val second = coordinator.available("surface-b", 800, 480)
        val third = coordinator.available("surface-c", 800, 480)

        assertEquals(1L, first)
        assertEquals(2L, second)
        assertEquals(3L, third)
        assertEquals(3L, coordinator.snapshot().nextGeneration)
    }

    @Test
    fun `an attach is released exactly once, and only after it attached`() {
        val queue = QueueExecutor()
        val transport = FakeTransport()
        val coordinator = coordinator(queue, transport)

        val generation = coordinator.available("surface", 1024, 768)
        queue.drain()
        assertEquals(listOf("surface"), transport.names())
        assertEquals(generation, coordinator.attachedGeneration)
        assertTrue(coordinator.isAttached)

        coordinator.destroyed(generation)
        queue.drain()
        assertEquals(listOf("surface", "surfaceGone"), transport.names())
        assertEquals(listOf(generation), transport.surfaceReleases)
        assertEquals(0L, coordinator.attachedGeneration)

        // A second destroy of the same generation is not a second release.
        coordinator.destroyed(generation)
        queue.drain()
        assertEquals(2, transport.names().size)
    }

    @Test
    fun `a generation destroyed before its attach never reaches the engine`() {
        val queue = QueueExecutor()
        val transport = FakeTransport()
        val coordinator = coordinator(queue, transport)

        val generation = coordinator.available("surface", 640, 480)
        coordinator.destroyed(generation)
        queue.drain()

        assertTrue(transport.names().isEmpty())
        assertEquals(0L, coordinator.attachedGeneration)
    }

    @Test(timeout = 10_000)
    fun `a generation destroyed while its attach is outstanding is released after it`() {
        val executor = Executors.newSingleThreadExecutor()
        try {
            val transport = FakeTransport()
            val entered = java.util.concurrent.CountDownLatch(1)
            val release = java.util.concurrent.CountDownLatch(1)
            transport.attachEntered = entered
            transport.attachRelease = release
            val logs = mutableListOf<String>()
            val coordinator = coordinator(executor, transport, logs)

            val generation = coordinator.available("surface", 800, 480)
            assertTrue("the attach must be in flight", entered.await(5, TimeUnit.SECONDS))

            // The platform destroys the surface while the engine is still
            // attaching it.
            coordinator.destroyed(generation)
            release.countDown()
            executor.submit {}.get(5, TimeUnit.SECONDS)

            assertEquals(listOf("surface", "surfaceGone"), transport.names())
            assertEquals(listOf(generation), transport.surfaceAttaches)
            assertEquals(listOf(generation), transport.surfaceReleases)
            assertEquals(0L, coordinator.attachedGeneration)
            assertTrue(logs.any { it.contains("destroyed while attaching") })
        } finally {
            executor.shutdownNow()
        }
    }

    @Test
    fun `an attach superseded by a newer surface is skipped`() {
        val queue = QueueExecutor()
        val transport = FakeTransport()
        val coordinator = coordinator(queue, transport)

        coordinator.available("old", 800, 480)
        val newest = coordinator.available("new", 1080, 2404)
        queue.drain()

        assertEquals(listOf("surface"), transport.names())
        assertEquals(listOf(newest), transport.surfaceAttaches)
        assertEquals(newest, coordinator.attachedGeneration)
    }

    @Test
    fun `resize only reaches the attached generation and its answer is logged`() {
        val queue = QueueExecutor()
        val transport = FakeTransport()
        val logs = mutableListOf<String>()
        val coordinator = coordinator(queue, transport, logs)
        val generation = coordinator.available("surface", 800, 480)
        queue.drain()

        coordinator.resized(generation, 1080, 2404)
        queue.drain()
        assertEquals(1, transport.callsNamed("resize").size)

        // A generation the engine does not have: no call at all.
        coordinator.resized(generation + 1, 1080, 2404)
        queue.drain()
        assertEquals(1, transport.callsNamed("resize").size)

        // The engine's answer (0 stale, -1 bad handle) is not retried. 1 is
        // applied and silent.
        transport.resizeResult = 0
        coordinator.resized(generation, 900, 600)
        queue.drain()
        assertEquals(2, transport.callsNamed("resize").size)
        assertTrue(logs.any { it.contains("returned 0") })

        transport.resizeResult = 1
        coordinator.resized(generation, 1000, 700)
        queue.drain()
        assertEquals(3, transport.callsNamed("resize").size)
        assertFalse(logs.any { it.contains("700") })
    }

    @Test
    fun `shutdown releases the attached generation and refuses later surfaces`() {
        val executor = Executors.newSingleThreadExecutor()
        try {
            val transport = FakeTransport()
            val coordinator = coordinator(executor, transport)
            val generation = coordinator.available("surface", 800, 480)
            executor.submit {}.get(5, TimeUnit.SECONDS)
            assertEquals(generation, coordinator.attachedGeneration)

            coordinator.shutdown()
            assertEquals(listOf("surface", "surfaceGone"), transport.names())
            assertEquals(0L, coordinator.attachedGeneration)

            assertEquals(0L, coordinator.available("late", 800, 480))
            executor.submit {}.get(5, TimeUnit.SECONDS)
            assertEquals(2, transport.names().size)
        } finally {
            executor.shutdownNow()
        }
    }

    @Test
    fun `an attach that fails is not attached and is not released`() {
        val queue = QueueExecutor()
        val transport = FakeTransport()
        transport.surfaceResult = -1
        val coordinator = coordinator(queue, transport)

        val generation = coordinator.available("surface", 800, 480)
        queue.drain()

        assertEquals(listOf("surface"), transport.names())
        assertNotEquals(generation, coordinator.attachedGeneration)
        coordinator.destroyed(generation)
        queue.drain()
        assertEquals(listOf("surface"), transport.names())
        assertFalse(coordinator.isAttached)
    }
}
