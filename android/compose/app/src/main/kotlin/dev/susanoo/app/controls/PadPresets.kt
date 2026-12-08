package dev.susanoo.app.controls

import dev.susanoo.app.data.Fields
import dev.susanoo.app.data.JsonFile
import dev.susanoo.app.data.SchemaException
import dev.susanoo.app.data.StoreException
import dev.susanoo.app.data.decodeJsonValue
import dev.susanoo.app.data.encodeJsonValue
import dev.susanoo.app.data.putUnknown
import dev.susanoo.app.data.unknownFields
import java.io.File
import java.math.BigDecimal
import org.json.JSONArray
import org.json.JSONObject

/**
 * The on-screen pad's stored settings: the thirteen layouts, the active one,
 * size, opacity, D-pad style and feedback. One file, `pad-presets.json`, in the
 * data directory, byte-compatible with `susanoo_core::pad_presets` (format
 * version 1).
 *
 * Slots 0..11 are the twelve built-in presets and keep their meaning; slot 12
 * is Susanoo's full RGSS layout. A twelve-slot file gains slot 12 on load without
 * any existing slot moving. Slots past the thirteenth (never written by Rust,
 * which drops them) are kept as JSON text and written back, so nothing a
 * newer or hand-edited file holds is lost on save.
 */

/** Number of stored presets: the twelve built-in ones plus Susanoo's own. */
const val PRESET_COUNT = 13

/** Index of Susanoo's own full layout: the last slot, so no slot moves. */
const val FULL_PRESET_INDEX = PRESET_COUNT - 1

/** Format version written to disk and the newest one read. */
const val PRESETS_VERSION = 1

/** Default pad scale (1.0 = 100 %). */
const val DEFAULT_PAD_SCALE = 1.0f

/** Default pad opacity. */
const val DEFAULT_PAD_OPACITY = 0.8f

/** Smallest scale the slider offers (30 %). */
const val MIN_PAD_SCALE = 0.30f

/** Largest scale the slider offers (135 %). */
const val MAX_PAD_SCALE = 1.35f

/** How the D-pad is drawn; the stored names are Rust's `snake_case`. */
enum class DpadStyle(val key: String, val label: String) {
    /** Rounded cross with outlined chevrons. */
    CROSS("cross", "Cross"),

    /** Five rounded cells with filled chevrons. */
    GRID("grid", "Grid"),

    /** Circle with a thumb. */
    STICK("stick", "Stick"),
    ;

    companion object {
        /** The style for a stored key, or `null` for an unknown one. */
        fun fromKey(key: String): DpadStyle? = entries.firstOrNull { it.key == key }
    }
}

/** The whole pad settings document. Immutable: every change returns a copy. */
data class PadPresets(
    /** Layouts, always [PRESET_COUNT] long. */
    val presets: List<FreePad>,
    /** Index of the active preset, `0 until PRESET_COUNT`. */
    val current: Int = 0,
    /** Scale multiplier, clamped to [MIN_PAD_SCALE]..[MAX_PAD_SCALE]. */
    val scale: Float = DEFAULT_PAD_SCALE,
    /** Opacity, `0.0..1.0`. */
    val opacity: Float = DEFAULT_PAD_OPACITY,
    val dpadStyle: DpadStyle = DpadStyle.CROSS,
    /** Touch feedback; the device's own haptics setting still applies. */
    val haptics: Boolean = true,
    /**
     * Put the full pad away when a physical controller is used, and bring it
     * back when the controller disconnects. Kotlin-side key, see [PadPresetsFormat].
     */
    val hideOnPhysicalPad: Boolean = true,
    /** Slots past the thirteenth, as JSON text: kept on save, never used. */
    val extraSlots: List<String> = emptyList(),
    /** Top-level fields this version does not know, as JSON text. */
    val unknown: Map<String, String> = emptyMap(),
) {
    init {
        require(presets.size == PRESET_COUNT) { "presets must hold $PRESET_COUNT layouts" }
        require(current in 0 until PRESET_COUNT) { "current must be a preset index" }
    }

    /** The layout of the active preset. */
    fun current(): FreePad = presets[current]

    /** Selects a preset, clamped to the valid range. */
    fun select(index: Int): PadPresets = copy(current = index.coerceIn(0, PRESET_COUNT - 1))

    /** The next preset, wrapping. */
    fun next(): PadPresets = select((current + 1) % PRESET_COUNT)

    /** The previous preset, wrapping. */
    fun previous(): PadPresets = select((current + PRESET_COUNT - 1) % PRESET_COUNT)

    /** Replaces the active preset's layout. */
    fun withCurrentLayout(layout: FreePad): PadPresets =
        copy(presets = presets.toMutableList().also { it[current] = layout })

    /** Replaces the layout of an arbitrary slot (used by undo); out-of-range indices change nothing. */
    fun withLayoutAt(index: Int, layout: FreePad): PadPresets =
        if (index !in presets.indices) this else copy(presets = presets.toMutableList().also { it[index] = layout })

    /** Restores the active preset to the built-in layout of its slot. */
    fun resetCurrent(): PadPresets = withCurrentLayout(PadPresets.defaultSlot(current))

    /** Sets the scale, clamped. */
    fun withScale(value: Float): PadPresets = copy(scale = value.coerceIn(MIN_PAD_SCALE, MAX_PAD_SCALE))

    /** Sets the opacity, clamped. */
    fun withOpacity(value: Float): PadPresets = copy(opacity = value.coerceIn(0f, 1f))

    /**
     * The layout to draw and hit-test in an orientation. An untouched built-in
     * follows the orientation (the built-in pair, and Susanoo's full layout); an
     * edited preset is used as it is.
     */
    fun layoutFor(orientation: Orientation): FreePad {
        val current = current()
        if (this.current == FULL_PRESET_INDEX && current == FreePad.rgssFullLandscape()) {
            return FreePad.rgssFull(orientation)
        }
        if (current == FreePad.defaultLandscape()) return FreePad.forOrientation(orientation)
        return current
    }

    companion object {
        /** The twelve built-in layouts plus Susanoo's full one: what a missing file means. */
        fun defaults(): PadPresets = PadPresets(presets = (0 until PRESET_COUNT).map(::defaultSlot))

        /** The built-in layout a fresh slot starts with. */
        fun defaultSlot(index: Int): FreePad =
            if (index == FULL_PRESET_INDEX) FreePad.rgssFullLandscape() else FreePad.defaultLandscape()
    }
}

/** The file's own shape: the same keys and value types as `pad_presets.rs`. */
internal object PadPresetsFormat {
    private val knownKeys = setOf(
        "version", "current", "presets", "scale", "opacity", "dpad_style", "haptics",
        "hide_on_physical_pad",
    )

    /** Serde's variant names for [PadAction] (the Rust enum has no rename). */
    private val actionVariants = mapOf(
        "ToggleKeyboard" to PadAction.TOGGLE_KEYBOARD,
        "ToggleFastForward" to PadAction.TOGGLE_FAST_FORWARD,
        "ToggleAutoPulse" to PadAction.TOGGLE_AUTO_PULSE,
        "ToggleOnlineTranslation" to PadAction.TOGGLE_ONLINE_TRANSLATION,
    )

    fun decode(json: JSONObject): PadPresets {
        val fields = Fields(json)
        val array = fields.optArray("presets") ?: throw SchemaException("presets: missing")
        val layouts = (0 until array.length()).map { index ->
            decodeLayout(array.opt(index) as? JSONObject ?: throw SchemaException("presets[$index]: expected an object"))
        }
        val slots = layouts.take(PRESET_COUNT).toMutableList()
        while (slots.size < PRESET_COUNT) slots += PadPresets.defaultSlot(slots.size)
        val extra = (PRESET_COUNT until array.length()).map { encodeJsonValue(array.get(it)) }

        return PadPresets(
            presets = slots,
            current = fields.int("current", 0, 0, Int.MAX_VALUE).coerceAtMost(PRESET_COUNT - 1),
            scale = finite(fields.optFloat("scale"), "scale") ?: DEFAULT_PAD_SCALE,
            opacity = finite(fields.optFloat("opacity"), "opacity") ?: DEFAULT_PAD_OPACITY,
            dpadStyle = decodeStyle(fields.optString("dpad_style")),
            haptics = fields.boolean("haptics", true),
            hideOnPhysicalPad = fields.boolean("hide_on_physical_pad", true),
            extraSlots = extra,
            unknown = unknownFields(json, knownKeys),
        ).clamped()
    }

    fun encode(presets: PadPresets): JSONObject {
        val slots = JSONArray()
        presets.presets.forEach { slots.put(encodeLayout(it)) }
        presets.extraSlots.forEach { slots.put(decodeJsonValue(it)) }
        return JSONObject()
            .putUnknown(presets.unknown)
            .put("version", PRESETS_VERSION)
            .put("current", presets.current)
            .put("presets", slots)
            .put("scale", decimal(presets.scale))
            .put("opacity", decimal(presets.opacity))
            .put("dpad_style", presets.dpadStyle.key)
            .put("haptics", presets.haptics)
            .put("hide_on_physical_pad", presets.hideOnPhysicalPad)
    }

    private fun PadPresets.clamped(): PadPresets = withScale(scale).withOpacity(opacity)

    private fun decodeStyle(raw: String?): DpadStyle {
        if (raw == null) return DpadStyle.CROSS
        return DpadStyle.fromKey(raw) ?: throw SchemaException("dpad_style: unknown style '$raw'")
    }

    private fun decodeLayout(json: JSONObject): FreePad {
        val fields = Fields(json)
        val controls = fields.optArray("controls") ?: throw SchemaException("controls: missing")
        return FreePad(
            controls = (0 until controls.length()).map { index ->
                decodeControl(controls.opt(index) as? JSONObject ?: throw SchemaException("controls[$index]: expected an object"))
            },
            dpadX = required(fields, "dpad_x"),
            dpadY = required(fields, "dpad_y"),
            dpadSizeDp = required(fields, "dpad_size_dp"),
        )
    }

    private fun decodeControl(json: JSONObject): FreeControl {
        val fields = Fields(json)
        val key = decodeKey(fields.optObject("key") ?: throw SchemaException("key: missing"))
        return FreeControl(
            key = key,
            label = fields.optString("label") ?: throw SchemaException("label: missing"),
            x = required(fields, "x"),
            y = required(fields, "y"),
            sizeDp = required(fields, "size_dp"),
        )
    }

    /** Serde's externally tagged form: `{"Key": 29}` or `{"Action": "ToggleFastForward"}`. */
    private fun decodeKey(json: JSONObject): PadKey {
        if (json.length() != 1) throw SchemaException("key: expected one variant")
        if (json.has("Key")) {
            val code = Fields(json).optLong("Key", Int.MIN_VALUE.toLong()..Int.MAX_VALUE.toLong())
                ?: throw SchemaException("key: Key is missing")
            return PadKey.Key(code.toInt())
        }
        if (json.has("Action")) {
            val name = json.opt("Action") as? String ?: throw SchemaException("key: Action must be a name")
            val action = actionVariants[name] ?: throw SchemaException("key: unknown action '$name'")
            return PadKey.Action(action)
        }
        throw SchemaException("key: unknown variant")
    }

    private fun encodeLayout(layout: FreePad): JSONObject {
        val controls = JSONArray()
        layout.controls.forEach { controls.put(encodeControl(it)) }
        return JSONObject()
            .put("controls", controls)
            .put("dpad_x", decimal(layout.dpadX))
            .put("dpad_y", decimal(layout.dpadY))
            .put("dpad_size_dp", decimal(layout.dpadSizeDp))
    }

    private fun encodeControl(control: FreeControl): JSONObject = JSONObject()
        .put("key", encodeKey(control.key))
        .put("label", control.label)
        .put("x", decimal(control.x))
        .put("y", decimal(control.y))
        .put("size_dp", decimal(control.sizeDp))

    private fun encodeKey(key: PadKey): JSONObject = when (key) {
        is PadKey.Key -> JSONObject().put("Key", key.keyCode)
        is PadKey.Action -> JSONObject().put("Action", actionVariants.entries.first { it.value == key.action }.key)
    }

    private fun required(fields: Fields, key: String): Float =
        finite(fields.optFloat(key), key) ?: throw SchemaException("$key: missing")

    /** Rust's `f32` fields refuse NaN and infinity; so does this reader. */
    private fun finite(value: Float?, key: String): Float? {
        if (value != null && !value.isFinite()) throw SchemaException("$key: not a finite number")
        return value
    }

    /**
     * A float as the decimal Rust writes (`0.913929`, not the widened double).
     * `Float.toString` is the shortest text that reads back to the same float.
     */
    private fun decimal(value: Float): BigDecimal = BigDecimal(value.toString())
}

/**
 * The pad settings file. [load] reads it; [save] and [update] write it
 * atomically. A missing file is the defaults. A corrupt or newer file throws
 * and is never overwritten (`dev.susanoo.app.data` errors).
 */
class PadPresetsStore(private val file: File) {
    /** Reads the settings, or the defaults when there is no file. */
    @Throws(StoreException::class)
    fun load(): PadPresets {
        val json = JsonFile.read(file, PRESETS_VERSION) ?: return PadPresets.defaults()
        return JsonFile.decode(file) { PadPresetsFormat.decode(json) }
    }

    /** Applies [edit] to the stored settings and writes the result; returns it. */
    @Throws(StoreException::class)
    fun update(edit: (PadPresets) -> PadPresets): PadPresets {
        val updated = edit(load())
        write(updated)
        return updated
    }

    /** Writes [presets]. Refuses (throws) when the file on disk is corrupt or newer. */
    @Throws(StoreException::class)
    fun save(presets: PadPresets) {
        load()
        write(presets)
    }

    private fun write(presets: PadPresets) {
        JsonFile.write(file, PadPresetsFormat.encode(presets))
    }
}
