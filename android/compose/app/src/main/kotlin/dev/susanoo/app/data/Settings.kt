package dev.susanoo.app.data

import java.io.File
import java.util.Locale
import org.json.JSONArray
import org.json.JSONObject

/** Settings format version, as `settings.rs` writes it. */
const val SETTINGS_VERSION = 1

/** Scan depth when the file has none, as `settings::default_scan_depth`. */
const val DEFAULT_SCAN_DEPTH = 4

/** Fast-forward multiplier when the file has none, as `speed::DEFAULT_MULTIPLIER`. */
const val DEFAULT_FAST_FORWARD_MULTIPLIER = 3

/** Where a game's picture goes on a device with two screens. */
enum class DisplayMode(val key: String, val label: String) {
    /** The second screen when the platform offers one (the default). */
    AUTO("auto", "Auto"),

    /** One screen only. */
    SINGLE("single", "Single"),
}

/**
 * Engine launch parameters shared by all games (`LaunchSettings` in
 * `crates/susanoo-core/src/engine.rs`). [unknown] keeps the fields this
 * version does not know, as their JSON text.
 */
data class LaunchSettings(
    val debug: Boolean = false,
    val displayFps: Boolean = false,
    val vsync: Boolean = true,
    val fullscreen: Boolean = false,
    val fixedAspectRatio: Boolean = true,
    val pixelPerfect: Boolean = false,
    val smoothScaling: Boolean = false,
    val ambilight: Boolean = true,
    /** Path to a `.sf2` SoundFont, or `null` for none. */
    val soundfont: String? = null,
    /** Music volume, 0..255 as the Rust `u8`; the UI offers 0..100. */
    val musicVolume: Int = 100,
    /** Sound effect volume, 0..255 as the Rust `u8`; the UI offers 0..100. */
    val effectsVolume: Int = 100,
    val unknown: Map<String, String> = emptyMap(),
)

/**
 * The application settings (`settings.json`, format version
 * [SETTINGS_VERSION]). [unknown] keeps the top-level fields this version does
 * not know, as their JSON text.
 */
data class Settings(
    val launch: LaunchSettings = LaunchSettings(),
    /** Extra scan roots the user added, as absolute paths. */
    val scanRoots: List<String> = emptyList(),
    val scanDepth: Int = DEFAULT_SCAN_DEPTH,
    /** Library ordering by its stable name, for example `title_asc`. */
    val sort: String = "title_asc",
    /** `grid` or `list`. */
    val view: String = "grid",
    val displayMode: DisplayMode = DisplayMode.AUTO,
    /** 2, 3, 4 or 5 in practice; any value 0..255 is kept as the Rust reader keeps it. */
    val fastForwardMultiplier: Int = DEFAULT_FAST_FORWARD_MULTIPLIER,
    val unknown: Map<String, String> = emptyMap(),
)

/**
 * The settings file. [load] reads it; [save] and [update] write it atomically.
 *
 * A missing file is the defaults. A corrupt or newer file throws and is never
 * overwritten. [update] re-reads the file before it writes, so a change made by
 * another part of the app since this copy was read is not undone.
 */
class SettingsStore(private val file: File) {
    @Throws(StoreException::class)
    fun load(): Settings {
        val json = JsonFile.read(file, SETTINGS_VERSION) ?: return Settings()
        return JsonFile.decode(file) { SettingsFormat.decode(json) }
    }

    /** Applies [edit] to the settings on disk and writes the result. Returns what is now stored. */
    @Throws(StoreException::class)
    fun update(edit: (Settings) -> Settings): Settings {
        val updated = edit(load())
        JsonFile.write(file, SettingsFormat.encode(updated))
        return updated
    }

    /** Writes [settings]. Refuses (throws) when the file on disk is corrupt or newer. */
    @Throws(StoreException::class)
    fun save(settings: Settings) {
        load()
        JsonFile.write(file, SettingsFormat.encode(settings))
    }
}

/** The JSON form of [Settings]: the same keys and value types as `settings.rs`. */
internal object SettingsFormat {
    private val knownKeys = setOf(
        "version", "launch", "scan_roots", "scan_depth", "sort", "view",
        "display_mode", "fast_forward_multiplier",
    )
    private val knownLaunchKeys = setOf(
        "debug", "display_fps", "vsync", "fullscreen", "fixed_aspect_ratio",
        "pixel_perfect", "smooth_scaling", "ambilight", "soundfont",
        "music_volume", "effects_volume",
    )

    fun decode(json: JSONObject): Settings {
        val fields = Fields(json)
        val launch = fields.optObject("launch")?.let(::decodeLaunch) ?: LaunchSettings()
        return Settings(
            launch = launch,
            scanRoots = fields.strings("scan_roots"),
            scanDepth = fields.int("scan_depth", DEFAULT_SCAN_DEPTH, 0, Int.MAX_VALUE),
            sort = fields.string("sort", "title_asc"),
            view = fields.string("view", "grid"),
            displayMode = decodeDisplayMode(json),
            fastForwardMultiplier = decodeFastForward(json),
            unknown = unknownFields(json, knownKeys),
        )
    }

    fun encode(settings: Settings): JSONObject {
        val roots = JSONArray()
        for (root in settings.scanRoots) roots.put(root)
        return JSONObject()
            .putUnknown(settings.unknown)
            .put("version", SETTINGS_VERSION)
            .put("launch", encodeLaunch(settings.launch))
            .put("scan_roots", roots)
            .put("scan_depth", settings.scanDepth)
            .put("sort", settings.sort)
            .put("view", settings.view)
            .put("display_mode", settings.displayMode.key)
            .put("fast_forward_multiplier", settings.fastForwardMultiplier)
    }

    private fun decodeLaunch(json: JSONObject): LaunchSettings {
        val fields = Fields(json)
        return LaunchSettings(
            debug = fields.boolean("debug", false),
            displayFps = fields.boolean("display_fps", false),
            vsync = fields.boolean("vsync", true),
            fullscreen = fields.boolean("fullscreen", false),
            fixedAspectRatio = fields.boolean("fixed_aspect_ratio", true),
            pixelPerfect = fields.boolean("pixel_perfect", false),
            smoothScaling = fields.boolean("smooth_scaling", false),
            ambilight = fields.boolean("ambilight", true),
            soundfont = fields.optString("soundfont"),
            musicVolume = fields.int("music_volume", 100, 0, 255),
            effectsVolume = fields.int("effects_volume", 100, 0, 255),
            unknown = unknownFields(json, knownLaunchKeys),
        )
    }

    private fun encodeLaunch(launch: LaunchSettings): JSONObject = JSONObject()
        .putUnknown(launch.unknown)
        .put("debug", launch.debug)
        .put("display_fps", launch.displayFps)
        .put("vsync", launch.vsync)
        .put("fullscreen", launch.fullscreen)
        .put("fixed_aspect_ratio", launch.fixedAspectRatio)
        .put("pixel_perfect", launch.pixelPerfect)
        .put("smooth_scaling", launch.smoothScaling)
        .put("ambilight", launch.ambilight)
        .put("soundfont", launch.soundfont ?: JSONObject.NULL)
        .put("music_volume", launch.musicVolume)
        .put("effects_volume", launch.effectsVolume)

    /**
     * Tolerant, as `settings.rs`'s `display_mode`: the two names, a boolean
     * (`true` is auto), a number (`1` is single) or anything else, which is
     * auto. A display setting must never cost the player the other settings.
     */
    private fun decodeDisplayMode(json: JSONObject): DisplayMode = when (val raw = json.opt("display_mode")) {
        is String -> if (raw.trim().lowercase(Locale.ROOT) in setOf("single", "one", "off")) {
            DisplayMode.SINGLE
        } else {
            DisplayMode.AUTO
        }
        is Boolean -> if (raw) DisplayMode.AUTO else DisplayMode.SINGLE
        is Int, is Long -> if ((raw as Number).toLong() == 1L) DisplayMode.SINGLE else DisplayMode.AUTO
        else -> DisplayMode.AUTO
    }

    /**
     * Tolerant, as `settings.rs`'s `fast_forward_multiplier`: a number, or a
     * string holding one, truncated to 0..255; anything else is the default.
     */
    private fun decodeFastForward(json: JSONObject): Int {
        val number: Double? = when (val raw = json.opt("fast_forward_multiplier")) {
            is Number -> raw.toDouble()
            is String -> raw.trim().toDoubleOrNull()
            else -> null
        }
        return number
            ?.takeIf { it.isFinite() && it >= 0.0 && it <= 255.0 }
            ?.toInt()
            ?: DEFAULT_FAST_FORWARD_MULTIPLIER
    }
}
