package dev.susanoo.app.controls

import java.util.TreeMap

/**
 * What the controls tell the host to do. The host (the game host, or the
 * launcher while a game runs) forwards each one to the engine; nothing here
 * calls the engine.
 */
sealed class ControlsEvent {
    /** A pad key or launcher action went down or up. Keys are Android key codes. */
    data class Pad(val event: PadEvent) : ControlsEvent()

    /**
     * A per-game shortcut's key went down or up. The scancode is a USB HID usage
     * id (the engine's own numbering), not an Android key code: the host passes
     * it to the engine unchanged.
     */
    data class Shortcut(val scancode: Int, val down: Boolean) : ControlsEvent()

    /** A touch produced new key-down transitions and haptics are on: give one tap. */
    data object Haptic : ControlsEvent()
}

/** Who holds a shortcut's key: a pad button or a finger on the Extra Keys bar. */
enum class ShortcutSource { PAD_BUTTON, BAR, PANEL_BAR }

/**
 * The controls of one running game, as a pure state machine.
 *
 * It owns the pad's touch state, the pad's visibility, the physical-pad rules
 * and the shortcut latch, and answers each input with the [ControlsEvent]s the
 * host must forward. Compose draws what [pressed], [padHidden] and friends
 * report after each call. Nothing here knows Android or Compose, so every rule
 * is unit-tested on the JVM.
 *
 * Call it from one thread: the UI thread, where the pointer events arrive.
 */
class ControlsSession(initialPresets: PadPresets, initialProfile: ShortcutProfile) {
    /** The stored settings in use (layouts, scale, opacity, style, rules). */
    var presets: PadPresets = initialPresets
        private set

    /** The game's shortcut profile in use. */
    var profile: ShortcutProfile = initialProfile
        private set

    /** Whether the pad is put away (by a physical pad, or by hand). */
    val padHidden: Boolean get() = visibility.hidden

    private val visibility = PadVisibility()
    private val pad = PadState(controls = 0)
    private val monitor = PhysicalPadMonitor()

    /** Scancode → the sources holding it; a key goes down with its first holder, up with its last. */
    private val latch = TreeMap<Int, MutableSet<ShortcutSource>>()

    /** Engine button → the scancode a pad button sent, so its release lifts that key. */
    private val padButtonKeys = TreeMap<Int, Int>()

    /** Which controls are held, for rendering. */
    fun pressed(): List<Boolean> = pad.pressed()

    /** Current D-pad direction mask, for rendering. */
    fun directions(): Int = pad.directions

    /** The pad geometry for an orientation and surface, with the stored scale. */
    fun geometry(orientation: Orientation, surface: PadSurface): PadGeometry =
        PadGeometry(presets.layoutFor(orientation), surface, presets.scale)

    /** Replaces the stored settings. Changes to the shape of the pad are applied on the next touch. */
    fun updatePresets(next: PadPresets) {
        presets = next
    }

    /** Replaces the shortcut profile. Keys already held keep their scancode until released. */
    fun updateProfile(next: ShortcutProfile) {
        profile = next
    }

    /** A new touch on the pad. */
    fun touchDown(pointer: Int, at: PadPoint, geometry: PadGeometry): List<ControlsEvent> {
        if (padHidden) return emptyList()
        val events = mutableListOf<PadEvent>()
        syncLayout(geometry, events)
        pad.touchDown(pointer, at, geometry, events)
        return padResult(events)
    }

    /** A touch moved on the pad. */
    fun touchMove(pointer: Int, at: PadPoint, geometry: PadGeometry): List<ControlsEvent> {
        if (padHidden) return emptyList()
        val events = mutableListOf<PadEvent>()
        syncLayout(geometry, events)
        pad.touchMove(pointer, at, geometry, events)
        return padResult(events)
    }

    /** A touch ended or was cancelled: releases what it held, even while the pad is hidden. */
    fun touchUp(pointer: Int): List<ControlsEvent> {
        val events = mutableListOf<PadEvent>()
        pad.touchUp(pointer, events)
        return padResult(events)
    }

    /** A finger on an Extra Keys bar button went down. */
    fun barDown(scancode: Int): List<ControlsEvent> = press(ShortcutSource.BAR, scancode)

    /** A finger left an Extra Keys bar button. */
    fun barUp(scancode: Int): List<ControlsEvent> = release(ShortcutSource.BAR, scancode)

    /** The panel can show the same shortcut as the main window, with a separate hold. */
    fun panelBar(scancode: Int, down: Boolean): List<ControlsEvent> =
        if (down) press(ShortcutSource.PANEL_BAR, scancode) else release(ShortcutSource.PANEL_BAR, scancode)

    /**
     * A key from a physical pad, which the host has already told apart from a
     * keyboard. [androidKeyCode] is the platform's `KEYCODE_*`; codes that are
     * not a pad's are ignored.
     */
    fun physicalButton(device: Int, androidKeyCode: Int, down: Boolean): List<ControlsEvent> {
        val button = PhysicalPadButtons.fromAndroidKeyCode(androidKeyCode) ?: return emptyList()
        return applyPhysical(monitor.button(device, button, down))
    }

    /** The physical pad's left stick moved (components as Android reports them, `-1..1`). */
    fun physicalAxis(device: Int, x: Float, y: Float): List<ControlsEvent> =
        applyPhysical(monitor.axis(device, x, y))

    /**
     * Whether the host must keep this Android key code from reaching the engine
     * as its own button: a pad button that a shortcut has taken over sends the
     * shortcut's key instead of its own action.
     */
    fun ownsButton(androidKeyCode: Int): Boolean {
        val button = PhysicalPadButtons.fromAndroidKeyCode(androidKeyCode) ?: return false
        return profile.keyForButton(button) != null
    }

    /** A physical pad was attached. A hot-plug alone changes nothing on screen. */
    fun padDeviceAdded(device: Int) {
        monitor.deviceAdded(device)
    }

    /**
     * A physical pad was detached: what it held is let go. When the last pad
     * leaves, the on-screen pad comes back (if the setting hides it for a pad).
     */
    fun padDeviceRemoved(device: Int): List<ControlsEvent> {
        val events = applyPhysical(monitor.deviceRemoved(device))
        if (monitor.connectedCount == 0 && presets.hideOnPhysicalPad) visibility.show()
        return events
    }

    /** The player asked for the pad: shown at once. */
    fun showPad() {
        visibility.show()
    }

    /** The player put the pad away by hand. Its touches are let go. */
    fun hidePad(): List<ControlsEvent> {
        if (!visibility.hide()) return emptyList()
        val events = mutableListOf<PadEvent>()
        pad.releaseAll(events)
        return padResult(events)
    }

    /**
     * Lets go of everything the controls hold: the pad's keys, the stick, and
     * every shortcut. The host calls it on pause, stop, focus loss and when a
     * game leaves the screen. Idempotent.
     */
    fun releaseAll(): List<ControlsEvent> {
        val events = mutableListOf<PadEvent>()
        pad.releaseAll(events)
        val result = padResult(events).toMutableList()
        for (scancode in latch.keys.toList()) {
            result += ControlsEvent.Shortcut(scancode, false)
        }
        latch.clear()
        padButtonKeys.clear()
        return result
    }

    /** A new game starts with the pad up and nothing held. */
    fun startGame(): List<ControlsEvent> {
        val events = releaseAll()
        visibility.reset()
        return events
    }

    /** Re-sizes the pad state when the layout's shape changed, releasing what it held first. */
    private fun syncLayout(geometry: PadGeometry, events: MutableList<PadEvent>) {
        val count = geometry.pad.controls.size
        if (pad.controlCount == count) return
        pad.releaseAll(events)
        pad.resize(count)
    }

    /** Pad events for the host, plus one haptic tap when a touch made a new key down. */
    private fun padResult(events: List<PadEvent>): List<ControlsEvent> {
        val result = events.map { ControlsEvent.Pad(it) as ControlsEvent }.toMutableList()
        if (presets.haptics && events.any { it is PadEvent.Down }) result += ControlsEvent.Haptic
        return result
    }

    /** Applies what the physical monitor saw: the hide rule, then the shortcut edges. */
    private fun applyPhysical(change: PhysicalChange): List<ControlsEvent> {
        val events = mutableListOf<ControlsEvent>()
        if (change.realUse && presets.hideOnPhysicalPad && visibility.physicalInput()) {
            // Whatever a finger held on the hidden pad is let go.
            val padEvents = mutableListOf<PadEvent>()
            pad.releaseAll(padEvents)
            events += padResult(padEvents)
        }
        for (button in change.buttonsDown) {
            val scancode = profile.keyForButton(button) ?: continue
            padButtonKeys[button] = scancode
            events += press(ShortcutSource.PAD_BUTTON, scancode)
        }
        for (button in change.buttonsUp) {
            val scancode = padButtonKeys.remove(button) ?: continue
            events += release(ShortcutSource.PAD_BUTTON, scancode)
        }
        return events
    }

    private fun press(source: ShortcutSource, scancode: Int): List<ControlsEvent> {
        val owners = latch.getOrPut(scancode) { mutableSetOf() }
        val wasFree = owners.isEmpty()
        owners += source
        return if (wasFree) listOf(ControlsEvent.Shortcut(scancode, true)) else emptyList()
    }

    private fun release(source: ShortcutSource, scancode: Int): List<ControlsEvent> {
        val owners = latch[scancode] ?: return emptyList()
        if (!owners.remove(source)) return emptyList()
        if (owners.isNotEmpty()) return emptyList()
        latch.remove(scancode)
        return listOf(ControlsEvent.Shortcut(scancode, false))
    }
}
