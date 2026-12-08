package dev.susanoo.app.engine

import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executor
import java.util.concurrent.TimeUnit

/**
 * The engine's one surface, its generations, and the order its calls happen in.
 *
 * The platform creates and destroys surfaces on the main thread while an attach
 * may block (the engine probes the GPU there), so every native surface call
 * runs on one serial executor and the main thread never waits for it. The
 * engine's own ABI is the backstop: an attach that lands on a generation the
 * platform already destroyed is undone in the same task.
 *
 * The rules, each one a test in `SurfaceCoordinatorTest`:
 *  * generations grow monotonically and are never reused;
 *  * a generation destroyed while its attach is still outstanding is never
 *    left attached: the attach result is released at once and no later attach
 *    of that generation is issued;
 *  * `surfaceGone` is called exactly once per attached generation, always
 *    after `surface` returned 0 and never concurrently with it;
 *  * `resize` is only called for the generation that is attached, and its
 *    answer (1 applied, 0 stale, -1 bad handle) is logged;
 *  * nothing is attached after [shutdown].
 */
class SurfaceCoordinator(
    private val executor: Executor,
    private val transport: EngineTransport,
    private val engineHandle: () -> Long,
    private val log: (String) -> Unit = {},
    private val onAttached: (generation: Long) -> Unit = {},
) {
    private class Generation {
        @Volatile var destroyed = false
    }

    private val lock = Any()
    private var counter = 0L
    private var requested = 0L
    private val live = HashMap<Long, Generation>()
    private var closing = false

    @Volatile private var attached = 0L

    /** The generation currently attached to the engine, or 0. */
    val attachedGeneration: Long get() = attached

    /** True while a generation is attached (the engine may be started then). */
    val isAttached: Boolean get() = attached != 0L

    data class Snapshot(
        val nextGeneration: Long,
        val requestedGeneration: Long,
        val attachedGeneration: Long,
        val liveGenerations: List<Long>,
    )

    fun snapshot(): Snapshot =
        synchronized(lock) {
            Snapshot(counter, requested, attached, live.keys.sorted())
        }

    /**
     * A platform surface exists. Returns its generation (0 while shutting down),
     * which the caller must pass to [resized] and [destroyed].
     */
    fun available(
        surface: Any,
        width: Int,
        height: Int,
    ): Long {
        val generation: Long
        synchronized(lock) {
            if (closing) return 0L
            generation = ++counter
            live[generation] = Generation()
            requested = generation
        }
        executor.execute { attach(generation, surface, width, height) }
        return generation
    }

    fun resized(
        generation: Long,
        width: Int,
        height: Int,
    ) {
        if (generation == 0L || width <= 0 || height <= 0) return
        executor.execute { resize(generation, width, height) }
    }

    /**
     * The platform surface is gone. Recorded at once — an attach still in
     * flight can see it — and the release is serialised behind that attach.
     */
    fun destroyed(generation: Long) {
        if (generation == 0L) return
        synchronized(lock) {
            live.remove(generation)?.destroyed = true
            if (requested == generation) requested = 0
        }
        executor.execute { release(generation) }
    }

    /** Releases whatever is attached without destroying the engine (activity recreation). */
    fun releaseAttached() {
        executor.execute { releaseAttachedNow() }
    }

    /** Stops accepting surfaces, releases the attached one and drains the queue. */
    fun shutdown() {
        synchronized(lock) {
            closing = true
            live.values.forEach { it.destroyed = true }
            live.clear()
            requested = 0
        }
        val drained = CountDownLatch(1)
        executor.execute {
            try {
                releaseAttachedNow()
            } finally {
                drained.countDown()
            }
        }
        if (!drained.await(SHUTDOWN_TIMEOUT_MS, TimeUnit.MILLISECONDS)) {
            log("surface: the queue did not drain within $SHUTDOWN_TIMEOUT_MS ms")
        }
    }

    private fun attach(
        generation: Long,
        surface: Any,
        width: Int,
        height: Int,
    ) {
        val handle = engineHandle()
        if (handle == 0L) {
            log("surface: generation $generation arrived with no engine")
            return
        }
        val current = synchronized(lock) { live[generation] } ?: return alreadyDestroyed(generation)
        if (current.destroyed) return alreadyDestroyed(generation)
        if (generation != requested) {
            log("surface: generation $generation was superseded by $requested; not attaching it")
            return
        }
        releaseAttachedNow()
        val rc = transport.surface(handle, surface, width, height, generation)
        if (rc != 0) {
            log("surface: generation $generation did not attach (rc $rc)")
            return
        }
        attached = generation
        log("surface: generation $generation attached (${width}x$height)")
        // The platform may have destroyed the surface while the attach was
        // blocked in the engine. The Surface is invalid by now, so the attach
        // is undone here rather than left to the queued release.
        if (current.destroyed) {
            log("surface: generation $generation was destroyed while attaching; releasing it")
            releaseAttachedNow()
            return
        }
        onAttached(generation)
    }

    private fun alreadyDestroyed(generation: Long) {
        log("surface: generation $generation was destroyed before it attached; nothing to attach")
    }

    private fun resize(
        generation: Long,
        width: Int,
        height: Int,
    ) {
        val handle = engineHandle()
        if (handle == 0L || attached != generation) return
        val rc = transport.resize(handle, width, height, generation)
        if (rc != 1) log("surface: resize of generation $generation to ${width}x$height returned $rc")
    }

    private fun release(generation: Long) {
        if (attached == generation) releaseAttachedNow()
    }

    private fun releaseAttachedNow() {
        val generation = attached
        if (generation == 0L) return
        attached = 0
        val handle = engineHandle()
        if (handle == 0L) return
        transport.surfaceGone(handle, generation)
        log("surface: generation $generation released")
    }

    private companion object {
        const val SHUTDOWN_TIMEOUT_MS = 2_000L
    }
}
