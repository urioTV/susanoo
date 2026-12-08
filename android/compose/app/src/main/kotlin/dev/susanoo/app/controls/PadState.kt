package dev.susanoo.app.controls

import java.util.TreeMap
import kotlin.math.roundToInt

/**
 * Runtime state of the on-screen pad: touches in, key events out.
 *
 * Port of `susanoo_core::pad_state`. Multi-touch is tracked per pointer; a
 * pointer that slides from one D-pad direction to another changes direction
 * without releasing; a button emits one key-down on its first finger and one
 * key-up when its last finger leaves. Nothing here knows about Android or
 * Compose: the caller feeds pointer ids and positions in dp, and gets
 * [PadEvent]s back.
 */

/** What the pad wants the host to do. */
sealed class PadEvent {
    /** A key or action went down. */
    data class Down(val key: PadKey) : PadEvent()

    /** A key or action went up. */
    data class Up(val key: PadKey) : PadEvent()

    /** Analog vector changed; components are in `-1000..=1000`. */
    data class Analog(val x: Int, val y: Int) : PadEvent()
}

/** How the D-pad reports movement. */
enum class AnalogMode {
    /** Digital directions only (key events). */
    OFF,

    /** Fixed stick: a virtual joystick, no key events. */
    FIXED,

    /** Floating stick: a drag anywhere in the pad area produces a vector. */
    FLOATING,
}

/** A point in dp. */
data class PadPoint(val x: Float, val y: Float)

/**
 * Live input state for one pad. Not thread-safe: call it from one thread
 * (the Compose pointer loop does).
 */
class PadState(controls: Int) {
    private class Pointer(var target: PadHit?, var direction: Int)

    private val pointers = TreeMap<Int, Pointer>()
    private var pressed = BooleanArray(controls)
    private var pressCounts = IntArray(controls)

    /** The key each pressed control sent, so its release never depends on the layout. */
    private var pressedKeys = arrayOfNulls<PadKey>(controls)

    /** Keys currently down, by wire code, with how many sources hold them. */
    private val held = TreeMap<Int, Int>()

    /** Current D-pad direction mask: the union of every pointer's direction. */
    var directions: Int = 0
        private set

    /** Current analog vector in `-1000..=1000`. */
    var analog: Pair<Int, Int> = 0 to 0
        private set

    var analogMode: AnalogMode = AnalogMode.OFF

    /** Number of controls the state tracks (the layout's count it was last sized for). */
    val controlCount: Int get() = pressed.size

    /** Resizes the pressed buffers when the layout changes; drops states past the new end. */
    fun resize(controls: Int) {
        pressed = pressed.copyOf(controls)
        pressCounts = pressCounts.copyOf(controls)
        pressedKeys = pressedKeys.copyOf(controls)
    }

    /** Which controls are held, for rendering. */
    fun pressed(): List<Boolean> = pressed.toList()

    /** Keys currently down, for diagnostics. */
    fun heldKeys(): List<Int> = held.keys.toList()

    /** Whether any pointer is active. */
    fun isActive(): Boolean = pointers.isNotEmpty()

    /** A new touch: [pointer] is its id, unique among the fingers on the screen. */
    fun touchDown(pointer: Int, at: PadPoint, geometry: PadGeometry, events: MutableList<PadEvent>) {
        // A second "down" for a tracked pointer (a lost up) replaces its state.
        if (pointers.containsKey(pointer)) touchUp(pointer, events)

        pointers[pointer] = Pointer(target = null, direction = 0)
        val target = targetAt(at, geometry)
        if (target != null) setTarget(pointer, target, at, geometry, events)
    }

    /** Pointer movement: keeps what it holds inside the hysteresis band. */
    fun touchMove(pointer: Int, at: PadPoint, geometry: PadGeometry, events: MutableList<PadEvent>) {
        val state = pointers[pointer] ?: return
        val current = state.target
        val drawn = geometry.pad.controlIndexAt(at.x, at.y, geometry.surface, geometry.drawnScale)
        val entry = targetAt(at, geometry)

        val next: PadHit? = when (current) {
            is PadHit.Control -> when {
                // A drawn button always wins over a zone grown around a neighbour.
                drawn != null && drawn != current.index -> PadHit.Control(drawn)
                geometry.pad.holds(current, at.x, at.y, geometry.surface, geometry.drawnScale) -> current
                else -> entry
            }
            PadHit.Dpad -> when {
                drawn != null -> PadHit.Control(drawn)
                geometry.pad.holds(PadHit.Dpad, at.x, at.y, geometry.surface, geometry.drawnScale) -> current
                else -> entry
            }
            null -> entry
        }
        setTarget(pointer, next, at, geometry, events)
    }

    /** Pointer release (or cancel): releases what the pointer held. */
    fun touchUp(pointer: Int, events: MutableList<PadEvent>) {
        val entry = pointers.remove(pointer) ?: return
        when (val target = entry.target) {
            is PadHit.Control -> releaseControl(target.index, events)
            // The mask is rebuilt without this pointer's direction, so a
            // direction another finger still holds stays down.
            PadHit.Dpad -> updateDirections(events)
            null -> Unit
        }
    }

    /**
     * Releases every pointer, emitting the matching key-ups, and centres the
     * analog stick. Used on pause, on focus loss, and when the pad goes away.
     */
    fun releaseAll(events: MutableList<PadEvent>) {
        for (pointer in pointers.keys.toList()) touchUp(pointer, events)
        if (analog != (0 to 0)) {
            analog = 0 to 0
            events += PadEvent.Analog(0, 0)
        }
    }

    /** Hit target under a point, as the state machine records it. */
    private fun targetAt(at: PadPoint, geometry: PadGeometry): PadHit? =
        geometry.pad.hit(at.x, at.y, geometry.surface, geometry.drawnScale)

    /** Changes what one pointer holds, with the matching events. */
    private fun setTarget(
        pointer: Int,
        next: PadHit?,
        at: PadPoint,
        geometry: PadGeometry,
        events: MutableList<PadEvent>,
    ) {
        val state = pointers[pointer] ?: return
        val current = state.target

        if (current == next) {
            if (next == PadHit.Dpad) trackDpad(pointer, at, geometry, events)
            return
        }

        when (current) {
            is PadHit.Control -> releaseControl(current.index, events)
            PadHit.Dpad -> {
                state.direction = 0
                updateDirections(events)
            }
            null -> Unit
        }

        state.target = next

        when (next) {
            is PadHit.Control -> pressControl(next.index, geometry.pad, events)
            PadHit.Dpad -> trackDpad(pointer, at, geometry, events)
            null -> Unit
        }
    }

    /** Presses one control, counting the finger; only the first finger sends the key down. */
    private fun pressControl(index: Int, pad: FreePad, events: MutableList<PadEvent>) {
        val control = pad.controls.getOrNull(index) ?: return
        if (index >= pressCounts.size) return
        pressCounts[index] += 1
        if (pressCounts[index] != 1) return
        pressed[index] = true
        pressedKeys[index] = control.key
        hold(control.key, events)
    }

    /** Releases one control once its last finger leaves. */
    private fun releaseControl(index: Int, events: MutableList<PadEvent>) {
        if (index >= pressCounts.size || pressCounts[index] == 0) return
        pressCounts[index] -= 1
        if (pressCounts[index] != 0) return
        pressed[index] = false
        val key = pressedKeys[index] ?: return
        pressedKeys[index] = null
        release(key, events)
    }

    /** Reads this pointer's direction on the D-pad and rebuilds the mask. */
    private fun trackDpad(pointer: Int, at: PadPoint, geometry: PadGeometry, events: MutableList<PadEvent>) {
        val centre = geometry.pad.dpadCentre(geometry.surface)
        val radius = geometry.pad.dpadDrawRadius(geometry.drawnScale).coerceAtLeast(1f)
        val dx = (at.x - centre.first) / radius
        val dy = (at.y - centre.second) / radius

        val state = pointers[pointer] ?: return
        state.direction = directionAtHeld(dx, dy, state.direction) ?: 0

        updateDirections(events)
        publishAnalog(dx, dy, events)
    }

    /**
     * Rebuilds the direction mask from every pointer on the D-pad. Called after
     * every change, so a direction another finger holds is never released early
     * and a direction no finger holds is never left down.
     */
    private fun updateDirections(events: MutableList<PadEvent>) {
        var next = 0
        for (state in pointers.values) {
            if (state.target == PadHit.Dpad) next = next or state.direction
        }
        if (next == directions) return

        val released = directions and next.inv()
        val pressedNow = next and directions.inv()
        for ((bit, key) in DIRECTION_KEYS) {
            if (released and bit != 0) release(PadKey.Key(key), events)
            if (pressedNow and bit != 0) hold(PadKey.Key(key), events)
        }
        directions = next
    }

    private fun publishAnalog(dx: Float, dy: Float, events: MutableList<PadEvent>) {
        if (analogMode == AnalogMode.OFF) return
        fun scale(value: Float): Int = (value.coerceIn(-1f, 1f) * 1000f).roundToInt()
        val next = scale(dx) to scale(dy)
        if (next != analog) {
            analog = next
            events += PadEvent.Analog(next.first, next.second)
        }
    }

    private fun hold(key: PadKey, events: MutableList<PadEvent>) {
        val code = key.code
        val count = (held[code] ?: 0) + 1
        held[code] = count
        if (count == 1) events += PadEvent.Down(key)
    }

    private fun release(key: PadKey, events: MutableList<PadEvent>) {
        val code = key.code
        val count = held[code] ?: return
        if (count <= 1) {
            held.remove(code)
            events += PadEvent.Up(key)
        } else {
            held[code] = count - 1
        }
    }

    private companion object {
        /** Direction bits and the Android key each one sends, in a stable order. */
        val DIRECTION_KEYS = listOf(
            DIR_UP to AndroidKeyCode.DPAD_UP,
            DIR_DOWN to AndroidKeyCode.DPAD_DOWN,
            DIR_LEFT to AndroidKeyCode.DPAD_LEFT,
            DIR_RIGHT to AndroidKeyCode.DPAD_RIGHT,
        )
    }
}

