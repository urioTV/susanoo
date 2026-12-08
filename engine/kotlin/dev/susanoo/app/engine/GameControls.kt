package dev.susanoo.app.engine

import dev.susanoo.app.controls.ControlsEvent
import dev.susanoo.app.controls.ControlsSession
import dev.susanoo.app.controls.PadAction
import dev.susanoo.app.controls.PadEvent
import dev.susanoo.app.controls.PadKey
import dev.susanoo.app.controls.PadPresets
import dev.susanoo.app.controls.PhysicalPadButtons
import dev.susanoo.app.controls.ShortcutProfile

/**
 * The game-side control router: one [ControlsSession] per running game, and
 * the only place that turns its [ControlsEvent]s and the raw input into engine
 * calls.
 *
 * Ownership: one session, one router, one thread (the UI thread, where every
 * pointer and key event arrives). The main screen's pad, the Extra Keys bar,
 * the physical pad, the physical keyboard and the second screen's panel all
 * call this router, so a release of any of them is the same release.
 *
 * Everything the engine has down is tracked, so [releaseAll] (pause, focus
 * loss, picker, leaving the game) lets all of it go, once, before the caller's
 * gate closes the engine's input:
 * - pad buttons passed through, and the shortcut keys they sent;
 * - key states, per key, across every holder (keyboards, the on-screen pad);
 * - the physical sticks' axes, per device, back to zero.
 *
 * Nothing here draws or touches Android: the [ControlsSink] is the engine's
 * side ([EngineControlsSink] in production, a recording fake in tests).
 *
 * [log] receives the shortcut contract lines (`shortcuts: …`), metadata only.
 */
class GameControls(
    /** The game's one controls session: pad state, visibility, shortcut latch. */
    val session: ControlsSession,
    private val sink: ControlsSink,
    private val fastForward: FastForward = FastForward(),
    private val now: () -> Long = ::monotonicMillis,
    /** Called for the `KEY` action: the host shows or hides the soft keyboard. */
    private val onToggleKeyboard: () -> Unit = {},
    /** Called when the picker or the pad's state changed, so the UI redraws. */
    var onChanged: () -> Unit = {},
    private val log: (String) -> Unit = {},
) {
    private val gesture = FastForwardGesture()

    /** Physical buttons this router sent down (device, key code), so their release is sent too. */
    private val passedButtons = HashSet<Long>()

    /** Physical pads currently known to the router; a hot-plug of another device is not a pad. */
    private val pads = HashSet<Int>()

    /** Every engine key the router has down, by holder: a keyboard's device id, [ON_SCREEN], or [SHORTCUT]. */
    private val keys = KeyHolds()

    /** The D-pad as a hat, per device. */
    private val hats = HatDirections()

    /** Per device, the axes last sent to the engine (X, Y); only non-zero ones need a release. */
    private val axes = HashMap<Int, FloatArray>()

    private var stickDirs = StickDirections.NONE

    /** The multiplier picker is up (a long press on `>>`): modal, no game input goes in. */
    var pickerOpen: Boolean = false
        private set

    /** The speed in force, for the label: 1 when fast-forward is off. */
    val speed: Float get() = fastForward.multiplier()

    /** The picker's choices, `2x`..`5x`, in the order they are drawn. */
    val pickerOptions: List<Int> get() = fastForward.pickerOptions

    /** The panel's speed row: `1x`, then the picker's options. Only these are ever offered. */
    val panelSpeeds: List<Int> get() = listOf(1) + fastForward.pickerOptions

    /**
     * True while the picker is up: keys, pad buttons, the stick, touches and
     * typed text must not reach the game (the picker is modal). Releases still do.
     */
    val inputGated: Boolean get() = pickerOpen

    // ---- events from the on-screen controls (OnScreenControls, ExtraKeysBar) ----

    /** Every event of the on-screen pad and the Extra Keys bar goes here (haptics never do). */
    fun onScreenEvents(events: List<ControlsEvent>) {
        route(events)
    }

    // ---- physical keyboard and pads (from the activity's key and motion handlers) ----

    /**
     * A key of a physical keyboard (or any device that is not a pad). A press
     * is dropped while the picker is up; a release always goes through, and only
     * if this router sent the press.
     */
    fun rawKey(deviceId: Int, keyCode: Int, pressed: Boolean, repeat: Boolean, metaState: Int) {
        if (pressed && pickerOpen) return
        val engineKey = EngineKeys.engineKeyOf(keyCode)
        val edge =
            if (pressed) {
                keys.press(deviceId, engineKey, KeySend.ByKeyCode(keyCode, metaState, repeat))
            } else {
                keys.release(deviceId, engineKey)
            }
        edge?.let(::sendEdge)
    }

    /**
     * A pad's hat moved: its D-pad directions, as the four D-pad key codes, go
     * through the same pad path as a D-pad button (so the hide rule, the
     * shortcuts and the passthrough all apply to them).
     */
    fun physicalHat(deviceId: Int, hatX: Float, hatY: Float) {
        for ((keyCode, down) in hats.update(deviceId, hatX, hatY)) {
            physicalButton(deviceId, keyCode, down)
        }
    }

    /**
     * A key from a physical device the host has already told apart as a pad.
     * Mapped buttons go to the session (shortcuts, the hide rule); an unmapped
     * button, and a mapped one that no shortcut owns, reaches the engine as its
     * own pad button (physical passthrough). A release always goes to the engine
     * that the press went to, even if the profile changed meanwhile.
     */
    fun physicalButton(deviceId: Int, keyCode: Int, down: Boolean) {
        val id = passKey(deviceId, keyCode)
        val owned = session.ownsButton(keyCode)
        val wasHidden = session.padHidden
        val events = session.physicalButton(deviceId, keyCode, down)
        route(events)
        notifyIfChanged(wasHidden)
        if (down) {
            if (!owned && !pickerOpen && passedButtons.add(id)) {
                sink.padButton(deviceId, keyCode, true)
            }
            if (owned && events.any { it is ControlsEvent.Shortcut && it.down }) {
                logShortcut(keyCode)
            }
        } else if (passedButtons.remove(id)) {
            sink.padButton(deviceId, keyCode, false)
        }
    }

    /**
     * The physical left stick of one device. The engine gets the real axes,
     * deduplicated: a value is sent when it changes. While the picker is up
     * only zeros go in, so the stick cannot move the game under the picker.
     */
    fun physicalAxis(deviceId: Int, x: Float, y: Float) {
        val wasHidden = session.padHidden
        route(session.physicalAxis(deviceId, x, y))
        notifyIfChanged(wasHidden)
        val sent = axes.getOrPut(deviceId) { FloatArray(2) }
        val gated = pickerOpen && (x != 0f || y != 0f)
        if (!gated) {
            sendAxis(deviceId, sent, AXIS_X, x)
            sendAxis(deviceId, sent, AXIS_Y, y)
        }
        if (sent.all { it == 0f }) axes.remove(deviceId)
    }

    private fun sendAxis(
        deviceId: Int,
        sent: FloatArray,
        axis: Int,
        value: Float,
    ) {
        if (value == sent[axis]) return
        sent[axis] = value
        sink.padAxis(deviceId, axis, value)
    }

    /**
     * The platform's input listener saw a device. Only a pad (by its source
     * mask, as the engine's own rule) is forwarded; anything else is ignored.
     */
    fun padAdded(deviceId: Int, name: String, sources: Int) {
        if (!SourceMask.isPad(sources)) return
        pads += deviceId
        session.padDeviceAdded(deviceId)
        sink.padAdded(deviceId, name, sources)
    }

    /** The UI must redraw when the session's visibility or pressed state may have changed. */
    private fun notifyIfChanged(wasHidden: Boolean?) {
        if (wasHidden == null || session.padHidden != wasHidden) onChanged()
    }

    /**
     * A pad left: what it held is let go by the engine itself (it is told the
     * device left), so the router forgets it without sending a second release.
     * The last pad leaving can bring the on-screen pad back.
     */
    fun padRemoved(deviceId: Int) {
        if (!pads.remove(deviceId)) return
        val wasHidden = session.padHidden
        route(session.padDeviceRemoved(deviceId))
        passedButtons.removeAll { passDevice(it) == deviceId }
        axes.remove(deviceId)
        hats.forget(deviceId)
        sink.padRemoved(deviceId)
        notifyIfChanged(wasHidden)
    }

    /**
     * Any input device left (a keyboard too): the keys it held are released,
     * because its key-up will never come. A pad leaving is [padRemoved].
     */
    fun inputDeviceRemoved(deviceId: Int) {
        for (edge in keys.releaseHolder(deviceId)) sendEdge(edge)
        hats.forget(deviceId)
        padRemoved(deviceId)
    }

    // ---- lifecycle: release everything, the one rule ----

    /** The game paused (the pause menu) or resumed. Pausing lets go of everything. */
    fun pauseChanged(paused: Boolean) {
        if (paused) {
            closePicker()
            releaseAll()
        }
    }

    /** Focus lost, or the app went to the background, or the game left the screen. */
    fun focusLost() = releaseAll()

    /** A new game starts with the pad up, nothing held, and normal speed. */
    fun startGame() {
        route(session.startGame())
        fastForward.reset()
        closePicker()
        sink.setSpeed(1f)
        onChanged()
    }

    /**
     * Lets go of everything the engine has down from this router: the pad's
     * keys and stick, every shortcut, every passed button, every key of every
     * holder, and every non-zero axis of every device. Each release is sent
     * once; a second call sends nothing.
     */
    fun releaseAll() {
        route(session.releaseAll())
        for (id in passedButtons.toList()) {
            passedButtons.remove(id)
            sink.padButton(passDevice(id), passKeyCode(id), false)
        }
        for (edge in keys.releaseAll()) sendEdge(edge)
        for ((deviceId, sent) in axes) {
            for (axis in 0..1) {
                if (sent[axis] != 0f) {
                    sent[axis] = 0f
                    sink.padAxis(deviceId, axis, 0f)
                }
            }
        }
        axes.clear()
        stickDirs = StickDirections.NONE
        onChanged()
    }

    // ---- the `>>` gesture: a tap toggles, a long press opens the picker ----

    /** Called once per UI frame while a `>>` press is held: opens the picker after the hold. */
    fun tick() {
        if (gesture.tick(now())) openPicker()
    }

    private fun openPicker() {
        pickerOpen = true
        releaseAll()
        onChanged()
    }

    /** The player picked a multiplier in the picker: remember it, turn fast-forward on. */
    fun choosePicker(multiplier: Int) {
        if (!pickerOpen) return
        pickerOpen = false
        choosePickerOption(multiplier)
    }

    private fun choosePickerOption(multiplier: Int) {
        if (multiplier !in fastForward.pickerOptions) {
            onChanged()
            return
        }
        sink.setSpeed(fastForward.choose(multiplier))
        onChanged()
    }

    /** The picker closed without a choice (Back, Escape, a tap outside). Changes nothing. */
    fun dismissPicker() {
        closePicker()
        onChanged()
    }

    /** A pause-menu chip or a `>>` choice of a speed that is on the list: shown and applied. */
    fun selectSpeed(multiplier: Float) {
        sink.setSpeed(fastForward.select(multiplier))
        onChanged()
    }

    /** The panel's speed row: `1x` turns fast-forward off; a listed `2x`..`5x` is remembered and turned on. */
    fun panelSpeed(multiplier: Int) {
        if (multiplier == 1) {
            fastForward.off()
            sink.setSpeed(1f)
            onChanged()
        } else {
            choosePickerOption(multiplier)
        }
    }

    /** A panel tap goes through the same key latch as a physical keyboard. */
    fun panelTapKey(keyCode: Int) {
        rawKey(PANEL_KEYS, keyCode, pressed = true, repeat = false, metaState = 0)
        rawKey(PANEL_KEYS, keyCode, pressed = false, repeat = false, metaState = 0)
    }

    /** The profile on disk changed (the shortcut editor saved, or was closed). */
    fun updateProfile(profile: ShortcutProfile) {
        session.updateProfile(profile)
        onChanged()
    }

    /** The pad layouts and scale changed on disk. */
    fun updatePresets(presets: PadPresets) {
        session.updatePresets(presets)
        onChanged()
    }

    // ---- routing ----

    /** Sends each event to the engine, the host's actions, or the UI. Pure dispatch. */
    private fun route(events: List<ControlsEvent>) {
        for (event in events) {
            when (event) {
                is ControlsEvent.Pad -> routePad(event.event)
                is ControlsEvent.Shortcut -> {
                    if (event.down && pickerOpen) continue
                    val engineKey = EngineKeys.engineKeyOfScancode(event.scancode)
                    val edge =
                        if (event.down) {
                            keys.press(SHORTCUT, engineKey, KeySend.ByScancode(event.scancode))
                        } else {
                            keys.release(SHORTCUT, engineKey)
                        }
                    edge?.let(::sendEdge)
                }
                ControlsEvent.Haptic -> Unit // the Compose layer plays it, never the engine
            }
        }
    }

    private fun routePad(event: PadEvent) {
        when (event) {
            is PadEvent.Down -> when (val key = event.key) {
                is PadKey.Key -> onScreenKey(key.keyCode, down = true)
                is PadKey.Action -> action(key.action, down = true)
            }
            is PadEvent.Up -> when (val key = event.key) {
                is PadKey.Key -> onScreenKey(key.keyCode, down = false)
                is PadKey.Action -> action(key.action, down = false)
            }
            is PadEvent.Analog -> analog(event.x, event.y)
        }
    }

    /** A key of the on-screen pad or the Extra Keys bar: one holder among the others. */
    private fun onScreenKey(keyCode: Int, down: Boolean) {
        if (keyCode == 0) return
        if (down && pickerOpen) return
        val engineKey = EngineKeys.engineKeyOf(keyCode)
        val edge =
            if (down) {
                keys.press(ON_SCREEN, engineKey, KeySend.ByKeyCode(keyCode, metaState = 0, repeat = false))
            } else {
                keys.release(ON_SCREEN, engineKey)
            }
        edge?.let(::sendEdge)
    }

    private fun action(action: PadAction, down: Boolean) {
        when (action) {
            PadAction.TOGGLE_FAST_FORWARD -> {
                if (down) {
                    gesture.down(now())
                } else {
                    when (gesture.up(now())) {
                        FastForwardGesture.Outcome.TAP -> sink.setSpeed(fastForward.toggle())
                        FastForwardGesture.Outcome.PICKER -> openPicker()
                        FastForwardGesture.Outcome.NONE -> Unit
                    }
                }
            }
            PadAction.TOGGLE_KEYBOARD -> if (down) onToggleKeyboard()
            // Auto-pulse and online translation are not part of this slice.
            PadAction.TOGGLE_AUTO_PULSE, PadAction.TOGGLE_ONLINE_TRANSLATION -> Unit
        }
    }

    /**
     * The on-screen stick, in the engine's own language: RGSS reads directions
     * as keys, so the stick sends the four arrow keys past the dead zone. No
     * virtual pad device is registered, so the engine's connection state and
     * its PadAdded/PadRemoved events are not touched by the on-screen controls.
     */
    private fun analog(x: Int, y: Int) {
        val dirs = StickDirections.of(x, y)
        for ((keyCode, down) in dirs.changesFrom(stickDirs)) onScreenKey(keyCode, down)
        stickDirs = dirs
    }

    private fun sendEdge(edge: KeyEdge) {
        when (val send = edge.send) {
            is KeySend.ByKeyCode -> sink.keyEvent(send.keyCode, edge.pressed, send.repeat, send.metaState)
            is KeySend.ByScancode -> sink.scancode(send.scancode, edge.pressed)
        }
    }

    private fun logShortcut(keyCode: Int) {
        val button = PhysicalPadButtons.fromAndroidKeyCode(keyCode) ?: return
        val scancode = session.profile.keyForButton(button) ?: return
        log("shortcuts: pad button $button sends key $scancode")
    }

    private fun closePicker() {
        pickerOpen = false
        gesture.cancel()
    }

    private fun passKey(deviceId: Int, keyCode: Int): Long =
        (deviceId.toLong() shl 32) or (keyCode.toLong() and 0xffffffffL)

    private fun passDevice(id: Long): Int = (id shr 32).toInt()

    private fun passKeyCode(id: Long): Int = id.toInt()

    companion object {
        const val AXIS_X = 0
        const val AXIS_Y = 1

        /** The holder of the on-screen pad's keys: no Android device has this id. */
        const val ON_SCREEN = Int.MIN_VALUE

        /** The holder of the shortcut keys the session sends (its own latch sorts out the sources). */
        const val SHORTCUT = Int.MIN_VALUE + 1

        private const val PANEL_KEYS = Int.MIN_VALUE + 2
    }
}

/** Sends the engine's calls. The production sink is [EngineControlsSink]. */
interface ControlsSink {
    /** A key state change, with the modifiers the event carried (a release carries its press's). */
    fun keyEvent(
        keyCode: Int,
        pressed: Boolean,
        repeat: Boolean,
        metaState: Int,
    )

    /** A USB HID usage id, the engine's own numbering. */
    fun scancode(scancode: Int, pressed: Boolean)

    /** A physical pad's own button. */
    fun padButton(deviceId: Int, keyCode: Int, pressed: Boolean)

    /** `axis` 0 is X, 1 is Y; `value` in -1..1. */
    fun padAxis(deviceId: Int, axis: Int, value: Float)

    fun padAdded(deviceId: Int, name: String, sources: Int)

    fun padRemoved(deviceId: Int)

    /** The speed the engine runs at now (1 is normal). */
    fun setSpeed(multiplier: Float)
}

/** The production sink: the engine host's own calls. */
class EngineControlsSink(private val host: EngineHost) : ControlsSink {
    override fun keyEvent(
        keyCode: Int,
        pressed: Boolean,
        repeat: Boolean,
        metaState: Int,
    ) = host.key(keyCode, pressed, repeat, metaState)

    override fun scancode(scancode: Int, pressed: Boolean) = host.scancode(scancode, pressed)

    override fun padButton(deviceId: Int, keyCode: Int, pressed: Boolean) = host.padButton(deviceId, keyCode, pressed)

    override fun padAxis(deviceId: Int, axis: Int, value: Float) = host.padAxis(deviceId, axis, value)

    override fun padAdded(deviceId: Int, name: String, sources: Int) = host.padAdded(deviceId, name, sources)

    override fun padRemoved(deviceId: Int) = host.padRemoved(deviceId)

    override fun setSpeed(multiplier: Float) = host.setSpeed(multiplier)
}

/** A monotonic clock in milliseconds, for the gesture. */
fun monotonicMillis(): Long = System.nanoTime() / 1_000_000L
