package dev.susanoo.app.engine

import dev.susanoo.app.data.DEFAULT_FAST_FORWARD_MULTIPLIER

/** The Android `InputDevice` source masks, as the engine reads them. */
object SourceMask {
    /** `InputDevice.SOURCE_GAMEPAD` is 0x401 (the class bit 0x1 plus 0x400). */
    const val SOURCE_GAMEPAD = 0x401

    /** `InputDevice.SOURCE_JOYSTICK`. */
    const val SOURCE_JOYSTICK = 0x0100_0010

    /** `InputDevice.SOURCE_DPAD` is 0x201. */
    const val SOURCE_DPAD = 0x201

    /** `InputDevice.SOURCE_KEYBOARD` is 0x101. */
    const val SOURCE_KEYBOARD = 0x101

    private const val PAD_BITS = 0x0100_0400
    private const val CLASS_MASK = 0xff
    private const val KEYBOARD_BITS = SOURCE_KEYBOARD and CLASS_MASK.inv()
    private const val DPAD_BIT = 0x200

    /**
     * The engine's rule: a gamepad or joystick source is a pad; a D-pad-only
     * device is one too, unless it is also a keyboard (Android's virtual
     * keyboard is KEYBOARD | DPAD and must keep its arrows as keys).
     */
    fun isPad(sources: Int): Boolean =
        sources and PAD_BITS != 0 || (sources and DPAD_BIT != 0 && sources and KEYBOARD_BITS == 0)
}

/**
 * How one engine key event is sent. The engine keeps one key state per key, and
 * it reads a keyboard key ([ByKeyCode], with its modifiers) and a shortcut's raw
 * scancode ([ByScancode]) into that same state, so the channel does not decide
 * ownership: the engine key does ([EngineKeys]).
 */
sealed interface KeySend {
    data class ByKeyCode(
        val keyCode: Int,
        val metaState: Int,
        val repeat: Boolean,
    ) : KeySend

    data class ByScancode(val scancode: Int) : KeySend
}

/** One engine key event: the key went down or up, sent through [send]. */
data class KeyEdge(
    val pressed: Boolean,
    val send: KeySend,
)

/**
 * The engine's key identity, mirroring `engine_jni.rs`'s `android_scancode`:
 * a key code the engine maps has its scancode (USB HID usage id) as its engine
 * key; a key code it does not map has a slot of its own, above the scancode
 * range, so it never shares a holder with a shortcut. A shortcut's scancode is
 * its own engine key.
 */
object EngineKeys {
    /** Slots above the scancode range (the engine's key state has 512): unmapped key codes. */
    const val UNMAPPED_BASE = 0x1000

    /** `engine_jni.rs`'s `android_scancode`, mirrored. 0 when the engine has no scancode for the key code. */
    fun scancodeOf(keyCode: Int): Int =
        when (keyCode) {
            in 29..54 -> 4 + (keyCode - 29)
        7 -> 39
        8 -> 30
        9 -> 31
        10 -> 32
        11 -> 33
        12 -> 34
        13 -> 35
        14 -> 36
        15 -> 37
        16 -> 38
        19 -> 82
        20 -> 81
        21 -> 80
        22 -> 79
        55 -> 54
        56 -> 55
        57 -> 226
        58 -> 230
        59 -> 225
        60 -> 229
        61 -> 43
        62 -> 44
        66 -> 40
        67 -> 42
        68 -> 53
        69 -> 45
        70 -> 46
        71 -> 47
        72 -> 48
        73 -> 49
        74 -> 51
        75 -> 52
        76 -> 56
        81 -> 46
        92 -> 75
        93 -> 78
        111 -> 41
        112 -> 76
        113 -> 224
        114 -> 228
        116 -> 71
        117 -> 227
        118 -> 231
        120 -> 70
        121 -> 72
        122 -> 74
        123 -> 77
        124 -> 73
        131 -> 58
        132 -> 59
        133 -> 60
        134 -> 61
        135 -> 62
        136 -> 63
        137 -> 64
        138 -> 65
        139 -> 66
        140 -> 67
        141 -> 68
        142 -> 69
        143 -> 83
        144 -> 98
        145 -> 89
        146 -> 90
        147 -> 91
        148 -> 92
        149 -> 93
        150 -> 94
        151 -> 95
        152 -> 96
        153 -> 97
        154 -> 84
        155 -> 85
        156 -> 86
        157 -> 87
        158 -> 99
        160 -> 88
            else -> 0
        }

    /** The engine key a keyboard key code holds. */
    fun engineKeyOf(keyCode: Int): Int = scancodeOf(keyCode).takeIf { it != 0 } ?: (UNMAPPED_BASE + keyCode)

    /** The engine key a shortcut's scancode holds: the scancode itself. */
    fun engineKeyOfScancode(scancode: Int): Int = scancode
}

/**
 * Which holders hold which engine key. A key goes down with its first holder
 * and up with its last, whatever channel each holder used: a keyboard's D and a
 * pad's shortcut D are one key to the engine, so the keyboard's release does not
 * lift the pad's hold, and two keyboards pressing one key are one press.
 *
 * A key's release carries the modifiers of its press. A repeat from a holder
 * that is not holding the key is ignored. A release from a holder that does not
 * hold the key changes nothing, so a release is never sent twice.
 */
class KeyHolds {
    private class Held(val press: KeySend, val holders: MutableSet<Int>)

    private val held = LinkedHashMap<Int, Held>()

    /** The edge for a press by [holder] of [engineKey], or null when the engine already has the key down. */
    fun press(
        holder: Int,
        engineKey: Int,
        send: KeySend,
    ): KeyEdge? {
        val repeat = (send as? KeySend.ByKeyCode)?.repeat == true
        val state = held[engineKey]
        if (state == null) {
            if (repeat) return null
            held[engineKey] = Held(send, mutableSetOf(holder))
            return KeyEdge(pressed = true, send = send)
        }
        // Another source joining a key the engine already has down is no new edge.
        if (state.holders.add(holder)) return null
        return if (repeat) KeyEdge(pressed = true, send = send) else null
    }

    /** The edge for a release by [holder] of [engineKey]: only when it was the last holder. */
    fun release(
        holder: Int,
        engineKey: Int,
    ): KeyEdge? {
        val state = held[engineKey] ?: return null
        if (!state.holders.remove(holder)) return null
        if (state.holders.isNotEmpty()) return null
        held.remove(engineKey)
        return KeyEdge(pressed = false, send = up(state.press))
    }

    /** [holder] lets go of every key it holds; edges only for keys nobody else holds. */
    fun releaseHolder(holder: Int): List<KeyEdge> {
        val edges = mutableListOf<KeyEdge>()
        for (engineKey in held.keys.toList()) {
            val state = held.getValue(engineKey)
            if (!state.holders.remove(holder)) continue
            if (state.holders.isEmpty()) {
                held.remove(engineKey)
                edges += KeyEdge(pressed = false, send = up(state.press))
            }
        }
        return edges
    }

    /** Every key lets go, once each. */
    fun releaseAll(): List<KeyEdge> {
        val edges = held.values.map { KeyEdge(pressed = false, send = up(it.press)) }
        held.clear()
        return edges
    }

    private fun up(press: KeySend): KeySend =
        when (press) {
            is KeySend.ByKeyCode -> press.copy(repeat = false)
            is KeySend.ByScancode -> press
        }
}

/** The fixed-stick directions past the dead zone, as the four arrow key codes. */
data class StickDirections(val up: Boolean, val down: Boolean, val left: Boolean, val right: Boolean) {
    /** Key edges from [previous] to this: (keyCode, pressed) for each change. */
    fun changesFrom(previous: StickDirections): List<Pair<Int, Boolean>> = buildList {
        if (up != previous.up) add(KEY_UP to up)
        if (down != previous.down) add(KEY_DOWN to down)
        if (left != previous.left) add(KEY_LEFT to left)
        if (right != previous.right) add(KEY_RIGHT to right)
    }

    companion object {
        const val KEY_UP = 19
        const val KEY_DOWN = 20
        const val KEY_LEFT = 21
        const val KEY_RIGHT = 22

        /** Half of full deflection (the pad reports -1000..1000): a push counts as a direction. */
        const val THRESHOLD = 500

        val NONE = StickDirections(false, false, false, false)

        fun of(x: Int, y: Int): StickDirections = StickDirections(
            up = y <= -THRESHOLD,
            down = y >= THRESHOLD,
            left = x <= -THRESHOLD,
            right = x >= THRESHOLD,
        )
    }
}

/**
 * Fast-forward, as the player sees it: a tap toggles between 1x and the
 * remembered multiplier; a choice in the picker remembers the multiplier and
 * turns fast-forward on. Every game starts at 1x; only the multiplier is kept.
 *
 * Only [pickerOptions] are ever remembered. A value outside them is refused
 * (the state does not change), so no caller can make it throw.
 */
class FastForward(
    initial: Int = DEFAULT_FAST_FORWARD_MULTIPLIER,
    /** The picker's choices (`2x`..`5x`, or the launcher's list). */
    val pickerOptions: List<Int> = SpeedPolicy.DEFAULT_PICKER,
) {
    private var remembered: Int = if (initial in pickerOptions) initial else pickerOptions.first()
    private var on = false

    /** The multiplier in force: 1 when off. */
    fun multiplier(): Float = if (on) remembered.toFloat() else 1f

    /** The tap: on becomes off, off becomes on at the remembered multiplier. */
    fun toggle(): Float {
        on = !on
        return multiplier()
    }

    /** A picker choice: remembered, fast-forward on at once. An unoffered value changes nothing. */
    fun choose(multiplier: Int): Float {
        if (multiplier !in pickerOptions) return multiplier()
        remembered = multiplier
        on = true
        return multiplier()
    }

    /** A chip of the pause menu: 1x is off; a listed multiplier is remembered and on. */
    fun select(multiplier: Float): Float {
        val whole = multiplier.toInt()
        if (multiplier <= 1f || whole.toFloat() != multiplier || whole !in pickerOptions) {
            on = false
            return 1f
        }
        return choose(whole)
    }

    /** Fast-forward off, the remembered multiplier kept. */
    fun off() {
        on = false
    }

    /** A new game: off, the remembered multiplier kept. */
    fun reset() {
        on = false
    }
}

/**
 * The speed lists: the picker's options, the pause menu's chips and the
 * panel's row, all from one policy.
 *
 * Without a launcher list: the chips are `1x`..`5x`, the picker offers `2x`..`5x`
 * and the starting multiplier is the setting (3x by default). With the launcher's
 * list, that list is the policy: only whole multipliers above 1x are kept, so
 * the picker, the chips and the panel never offer a value the policy filtered.
 */
object SpeedPolicy {
    /** The picker's options when the launcher does not pass its own (`2x`..`5x`). */
    val DEFAULT_PICKER: List<Int> = listOf(2, 3, 4, 5)

    /** The launcher's list as the floats it names, or null when it names none. */
    fun explicitSpeeds(raw: String?): List<Float>? =
        if (raw.isNullOrBlank()) null else FastForwardPolicy.fromExtra(raw).map { it.multiplier }

    /** The picker's options: the explicit list's whole values above 1x, or [DEFAULT_PICKER]. */
    fun pickerOptions(explicitSpeeds: List<Float>?): List<Int> {
        if (explicitSpeeds.isNullOrEmpty()) return DEFAULT_PICKER
        val whole =
            explicitSpeeds
                .filter { it > 1f && it == it.toInt().toFloat() }
                .map { it.toInt() }
                .distinct()
                .sorted()
        return whole.ifEmpty { DEFAULT_PICKER }
    }

    /** The pause menu's chips: 1x, then the picker's options. */
    fun chips(explicitSpeeds: List<Float>?): List<FastForwardOption> =
        (listOf(1) + pickerOptions(explicitSpeeds)).map { FastForwardOption(it.toFloat(), "${it}x") }

    /** The starting remembered multiplier: the setting when the picker offers it, else its first option. */
    fun startingMultiplier(setting: Int, options: List<Int>): Int = if (setting in options) setting else options.first()
}

/**
 * The `>>` gesture, told apart by a timer: a press shorter than [holdMillis] is
 * a tap; a longer one opens the picker and the release changes nothing.
 */
class FastForwardGesture(private val holdMillis: Long = HOLD_MILLIS) {
    enum class Outcome { NONE, TAP, PICKER }

    private var downAt: Long? = null

    /** The picker was opened by [tick] during this press, so the release changes nothing. */
    private var openedWhileHeld = false

    fun down(now: Long) {
        downAt = now
        openedWhileHeld = false
    }

    /** True once per press, when the hold passes the threshold while still down. */
    fun tick(now: Long): Boolean {
        val start = downAt ?: return false
        if (openedWhileHeld || now - start < holdMillis) return false
        openedWhileHeld = true
        return true
    }

    fun up(now: Long): Outcome {
        val start = downAt ?: return Outcome.NONE
        val longPress = now - start >= holdMillis
        val opened = openedWhileHeld
        downAt = null
        openedWhileHeld = false
        return when {
            opened -> Outcome.NONE
            longPress -> Outcome.PICKER
            else -> Outcome.TAP
        }
    }

    fun cancel() {
        downAt = null
        openedWhileHeld = false
    }

    companion object {
        const val HOLD_MILLIS = 500L
    }
}

/**
 * Which key events are a pad's, not a keyboard's.
 *
 * A key event's source is not enough: a mixed device (keyboard | gamepad |
 * joystick) reports its D-pad with the keyboard source. The device decides:
 * a pad key code (a D-pad direction or a gamepad button) from a device whose
 * registered sources are a pad's ([SourceMask.isPad]) is the pad's. A keyboard's
 * arrows and its modifiers and letters stay keys. With no registered device
 * (it left), the event's own source decides.
 *
 * A key's down and up are classified once, at the down, and the up follows the
 * down, so a pad press is never released as a key nor the reverse, even when the
 * device disappeared between the two.
 */
class PadKeyPairs {
    private val padDown = HashSet<Long>()

    /** Whether this event belongs to the pad. [deviceSources] is null when the device is gone. */
    fun classify(
        deviceId: Int,
        keyCode: Int,
        pressed: Boolean,
        deviceSources: Int?,
        eventSource: Int,
    ): Boolean {
        val key = (deviceId.toLong() shl 32) or (keyCode.toLong() and 0xffffffffL)
        if (!pressed) return padDown.remove(key)
        val pad = isPadKeyCode(keyCode) && SourceMask.isPad(deviceSources ?: eventSource)
        if (pad) padDown += key else padDown -= key
        return pad
    }

    companion object {
        /** `KEYCODE_DPAD_UP`..`KEYCODE_DPAD_RIGHT` and `KEYCODE_BUTTON_A`..`KEYCODE_BUTTON_MODE`. */
        fun isPadKeyCode(keyCode: Int): Boolean = keyCode in 19..22 || keyCode in 96..110
    }
}

/**
 * A pad's hat (the D-pad reported as ABS_HAT0X/Y, which Android delivers as
 * motion, not as keys) as the four D-pad key codes. Each direction is an edge
 * of its own, so a diagonal is two directions and a held hat is no repeat.
 */
class HatDirections {
    private val last = HashMap<Int, Set<Int>>()

    /** The edges from the device's last hat value to this one: (D-pad key code, pressed). */
    fun update(
        deviceId: Int,
        hatX: Float,
        hatY: Float,
    ): List<Pair<Int, Boolean>> {
        val now = buildSet {
            if (hatX <= -HALF) add(LEFT)
            if (hatX >= HALF) add(RIGHT)
            if (hatY <= -HALF) add(UP)
            if (hatY >= HALF) add(DOWN)
        }
        val before = last[deviceId].orEmpty()
        if (now.isEmpty()) last.remove(deviceId) else last[deviceId] = now
        return buildList {
            for (key in listOf(UP, DOWN, LEFT, RIGHT)) {
                if ((key in now) != (key in before)) add(key to (key in now))
            }
        }
    }

    /** The device left: its hat is let go by the engine with the device. */
    fun forget(deviceId: Int) {
        last.remove(deviceId)
    }

    companion object {
        const val UP = 19
        const val DOWN = 20
        const val LEFT = 21
        const val RIGHT = 22
        private const val HALF = 0.5f
    }
}
