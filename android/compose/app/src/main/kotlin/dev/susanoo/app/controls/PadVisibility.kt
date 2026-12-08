package dev.susanoo.app.controls

import kotlin.math.abs
import kotlin.math.roundToInt

/**
 * Whether the on-screen pad is drawn, and what a physical controller does to it.
 *
 * Port of `susanoo_core::pad_visibility`. A player with a real controller does
 * not need a second, glass one over the game: a *new* use of the physical pad
 * puts the on-screen pad away. What stays is the system controls and one way
 * back ([show]). The rule is an edge: a press of a mapped button that was not
 * already down, or the stick crossing out of its dead zone. Repeats, held
 * buttons and drift inside the dead zone are not a use; a hot-plug is not a
 * use either.
 *
 * The Kotlin slice adds one rule the Rust side does not have: when the last
 * physical pad disconnects, the on-screen pad comes back (see
 * [ControlsSession.padDeviceRemoved]).
 */
class PadVisibility {
    /** Whether the pad is drawn and takes touches. */
    var hidden: Boolean = false
        private set

    /**
     * The physical pad was used in a way the game can use: hide the pad.
     * Answers whether this call hid it. The caller reports only new uses.
     */
    fun physicalInput(): Boolean {
        if (hidden) return false
        hidden = true
        return true
    }

    /** The player asked for the pad: shown at once. Answers whether it changed. */
    fun show(): Boolean {
        val changed = hidden
        hidden = false
        return changed
    }

    /** The player put the pad away by hand. Answers whether it changed. */
    fun hide(): Boolean {
        val changed = !hidden
        hidden = true
        return changed
    }

    /** A new game starts with the pad up. Answers whether it changed. */
    fun reset(): Boolean = show()
}

/** Android key codes a physical pad's buttons arrive as, mapped to the engine's button numbers. */
object PhysicalPadButtons {
    const val A = 0
    const val B = 1
    const val X = 2
    const val Y = 3
    const val BACK = 4
    const val GUIDE = 5
    const val START = 6
    const val LEFT_STICK = 7
    const val RIGHT_STICK = 8
    const val LEFT_SHOULDER = 9
    const val RIGHT_SHOULDER = 10
    const val DPAD_UP = 11
    const val DPAD_DOWN = 12
    const val DPAD_LEFT = 13
    const val DPAD_RIGHT = 14

    /**
     * The engine button for an Android key code a pad sent, or `null`.
     *
     * Only a pad sends these codes (`KEYCODE_BUTTON_*`, and the pad's own
     * `KEYCODE_DPAD_*`). The host decides the source: a keyboard's arrows are
     * not a pad's, and must not be passed here (`pad_source::button_of`).
     */
    fun fromAndroidKeyCode(code: Int): Int? = when (code) {
        AndroidKeyCode.BUTTON_A -> A
        AndroidKeyCode.BUTTON_B -> B
        AndroidKeyCode.BUTTON_X -> X
        AndroidKeyCode.BUTTON_Y -> Y
        AndroidKeyCode.BUTTON_SELECT -> BACK
        AndroidKeyCode.BUTTON_MODE -> GUIDE
        AndroidKeyCode.BUTTON_START -> START
        AndroidKeyCode.BUTTON_THUMBL -> LEFT_STICK
        AndroidKeyCode.BUTTON_THUMBR -> RIGHT_STICK
        AndroidKeyCode.BUTTON_L1 -> LEFT_SHOULDER
        AndroidKeyCode.BUTTON_R1 -> RIGHT_SHOULDER
        AndroidKeyCode.DPAD_UP -> DPAD_UP
        AndroidKeyCode.DPAD_DOWN -> DPAD_DOWN
        AndroidKeyCode.DPAD_LEFT -> DPAD_LEFT
        AndroidKeyCode.DPAD_RIGHT -> DPAD_RIGHT
        else -> null
    }
}

/** What one physical input changed, as the monitor reports it. */
data class PhysicalChange(
    /** A new use of the physical pad (hides the on-screen pad when the setting is on). */
    val realUse: Boolean = false,
    /** Engine buttons that went down on the physical pad as a whole (first holder). */
    val buttonsDown: List<Int> = emptyList(),
    /** Engine buttons that went up on the physical pad as a whole (last holder). */
    val buttonsUp: List<Int> = emptyList(),
) {
    companion object {
        val NONE = PhysicalChange()
    }
}

/**
 * Edge detection for physical pads. Repeats, a button already held on the same
 * device and a stick still past its dead zone are not new uses. Several devices
 * may hold one button: the first holder presses, the last holder releases. The
 * device ids are the host's own (`InputDevice.getId()`).
 */
class PhysicalPadMonitor {
    private val heldByDevice = mutableMapOf<Int, MutableSet<Int>>()
    private val holders = mutableMapOf<Int, MutableSet<Int>>()
    private val stickOutside = mutableSetOf<Int>()
    private val connected = mutableSetOf<Int>()

    /** Pads the host has reported and not yet lost. */
    val connectedCount: Int get() = connected.size

    /** A pad was attached (a hot-plug is not a use). */
    fun deviceAdded(device: Int) {
        connected += device
    }

    /** A button went down or up on [device]. */
    fun button(device: Int, button: Int, down: Boolean): PhysicalChange {
        val held = heldByDevice.getOrPut(device) { mutableSetOf() }
        val owners = holders.getOrPut(button) { mutableSetOf() }
        if (down) {
            if (!held.add(button)) return PhysicalChange.NONE
            owners += device
            return PhysicalChange(realUse = true, buttonsDown = if (owners.size == 1) listOf(button) else emptyList())
        }
        if (!held.remove(button)) return PhysicalChange.NONE
        owners -= device
        if (owners.isNotEmpty()) return PhysicalChange.NONE
        holders.remove(button)
        return PhysicalChange(buttonsUp = listOf(button))
    }

    /** The left stick moved, components in `-1.0..=1.0` as Android reports them. */
    fun axis(device: Int, x: Float, y: Float): PhysicalChange {
        val raw = maxOf(abs((x * STICK_MAX).roundToInt()), abs((y * STICK_MAX).roundToInt()))
        val outside = raw > STICK_DEADZONE
        if (!outside) {
            stickOutside.remove(device)
            return PhysicalChange.NONE
        }
        return if (stickOutside.add(device)) PhysicalChange(realUse = true) else PhysicalChange.NONE
    }

    /** A pad disconnected: whatever it held is let go. */
    fun deviceRemoved(device: Int): PhysicalChange {
        connected -= device
        stickOutside -= device
        val held = heldByDevice.remove(device).orEmpty()
        val released = mutableListOf<Int>()
        for (button in held) {
            val owners = holders[button] ?: continue
            owners -= device
            if (owners.isEmpty()) {
                holders.remove(button)
                released += button
            }
        }
        return PhysicalChange(buttonsUp = released)
    }

    private companion object {
        /** Android's stick axes as the engine's `i16` scale. */
        const val STICK_MAX = 32767f

        /** The engine's stick dead zone (`controller::STICK_DEADZONE`). */
        const val STICK_DEADZONE = 0x4000
    }
}
