package dev.susanoo.app.controls

import dev.susanoo.app.data.Fields
import dev.susanoo.app.data.decodeJsonValue
import dev.susanoo.app.data.encodeJsonValue
import dev.susanoo.app.data.JsonFile
import dev.susanoo.app.data.SchemaException
import dev.susanoo.app.data.StoreException
import java.io.File
import org.json.JSONArray
import org.json.JSONObject

/**
 * Per-game keyboard shortcuts: keys a pad does not normally send.
 *
 * Port of `susanoo_core::shortcuts`. A shortcut is a **USB HID usage id**
 * (the engine's scancode, never an Android key code), optionally behind one
 * pad button, and optionally on the Extra Keys bar. A profile belongs to one
 * game and lives in that game's own data directory, in [SHORTCUTS_FILE].
 *
 * The caller passes the directory: which folder is the game's canonical save
 * identity is decided by the Rust side (`engine::game_data_dir`), and this
 * code never writes into a game folder.
 */

/** File name inside a game's data directory. */
const val SHORTCUTS_FILE = "shortcuts.json"

/** Format version written to disk and the newest one read. */
const val SHORTCUTS_VERSION = 1

/** Slots in the engine's raw key state: a scancode at or above it is unreadable. */
const val KEY_STATE_SLOTS = 512

/** Most shortcuts one game's profile keeps (what the editor shows without a scroll). */
const val MAX_SHORTCUTS = 8

/** One keyboard key the editor offers. */
data class KeyChoice(
    /** Name in the binding tables and in the file. */
    val name: String,
    /** Label drawn in the editor and on the Extra Keys bar. */
    val label: String,
    /** USB HID usage id: what the engine's key state is indexed by. */
    val scancode: Int,
)

/** One pad button a shortcut may replace (engine controller numbering). */
data class ButtonChoice(
    /** Name stored in the file. */
    val name: String,
    /** Label drawn in the editor. */
    val label: String,
    /** Index in the engine's controller numbering (`susanoo_input::codes::pad::button`). */
    val button: Int,
)

/** Every key the editor offers, in its order (`KEY_CHOICES`). */
val KEY_CHOICES: List<KeyChoice> = listOf(
    KeyChoice("A", "A", 4),
    KeyChoice("B", "B", 5),
    KeyChoice("C", "C", 6),
    KeyChoice("D", "D", 7),
    KeyChoice("E", "E", 8),
    KeyChoice("F", "F", 9),
    KeyChoice("G", "G", 10),
    KeyChoice("H", "H", 11),
    KeyChoice("I", "I", 12),
    KeyChoice("J", "J", 13),
    KeyChoice("K", "K", 14),
    KeyChoice("L", "L", 15),
    KeyChoice("M", "M", 16),
    KeyChoice("N", "N", 17),
    KeyChoice("O", "O", 18),
    KeyChoice("P", "P", 19),
    KeyChoice("Q", "Q", 20),
    KeyChoice("R", "R", 21),
    KeyChoice("S", "S", 22),
    KeyChoice("T", "T", 23),
    KeyChoice("U", "U", 24),
    KeyChoice("V", "V", 25),
    KeyChoice("W", "W", 26),
    KeyChoice("X", "X", 27),
    KeyChoice("Y", "Y", 28),
    KeyChoice("Z", "Z", 29),
    KeyChoice("NUMBER_0", "0", 39),
    KeyChoice("NUMBER_1", "1", 30),
    KeyChoice("NUMBER_2", "2", 31),
    KeyChoice("NUMBER_3", "3", 32),
    KeyChoice("NUMBER_4", "4", 33),
    KeyChoice("NUMBER_5", "5", 34),
    KeyChoice("NUMBER_6", "6", 35),
    KeyChoice("NUMBER_7", "7", 36),
    KeyChoice("NUMBER_8", "8", 37),
    KeyChoice("NUMBER_9", "9", 38),
    KeyChoice("UP", "Up", 82),
    KeyChoice("DOWN", "Down", 81),
    KeyChoice("LEFT", "Left", 80),
    KeyChoice("RIGHT", "Right", 79),
    KeyChoice("RETURN", "Enter", 40),
    KeyChoice("ESCAPE", "Esc", 41),
    KeyChoice("SPACE", "Space", 44),
    KeyChoice("TAB", "Tab", 43),
    KeyChoice("LSHIFT", "Shift", 225),
    KeyChoice("LCTRL", "Ctrl", 224),
    KeyChoice("LALT", "Alt", 226),
    KeyChoice("BACKSPACE", "Backspace", 42),
    KeyChoice("DELETE", "Del", 76),
    KeyChoice("INSERT", "Ins", 73),
    KeyChoice("HOME", "Home", 74),
    KeyChoice("END", "End", 77),
    KeyChoice("PAGEUP", "PgUp", 75),
    KeyChoice("PAGEDOWN", "PgDn", 78),
    KeyChoice("MINUS", "-", 45),
    KeyChoice("EQUALS", "=", 46),
    KeyChoice("LEFTBRACKET", "[", 47),
    KeyChoice("RIGHTBRACKET", "]", 48),
    KeyChoice("BACKSLASH", "\\\\", 49),
    KeyChoice("SEMICOLON", ";", 51),
    KeyChoice("APOSTROPHE", "'", 52),
    KeyChoice("GRAVE", "`", 53),
    KeyChoice("COMMA", ",", 54),
    KeyChoice("PERIOD", ".", 55),
    KeyChoice("SLASH", "/", 56),
    KeyChoice("F1", "F1", 58),
    KeyChoice("F2", "F2", 59),
    KeyChoice("F3", "F3", 60),
    KeyChoice("F4", "F4", 61),
    KeyChoice("F5", "F5", 62),
    KeyChoice("F6", "F6", 63),
    KeyChoice("F7", "F7", 64),
    KeyChoice("F8", "F8", 65),
    KeyChoice("F9", "F9", 66),
    KeyChoice("F10", "F10", 67),
    KeyChoice("F11", "F11", 68),
    KeyChoice("F12", "F12", 69),
    KeyChoice("KP_0", "KP0", 98),
    KeyChoice("KP_1", "KP1", 89),
    KeyChoice("KP_2", "KP2", 90),
    KeyChoice("KP_3", "KP3", 91),
    KeyChoice("KP_4", "KP4", 92),
    KeyChoice("KP_5", "KP5", 93),
    KeyChoice("KP_6", "KP6", 94),
    KeyChoice("KP_7", "KP7", 95),
    KeyChoice("KP_8", "KP8", 96),
    KeyChoice("KP_9", "KP9", 97),
)

/**
 * The pad buttons a shortcut may replace (`BUTTON_CHOICES`). The D-pad is not
 * offered: it is how a game moves and how the launcher is navigated.
 */
val BUTTON_CHOICES: List<ButtonChoice> = listOf(
    ButtonChoice("A", "A", 0),
    ButtonChoice("B", "B", 1),
    ButtonChoice("X", "X", 2),
    ButtonChoice("Y", "Y", 3),
    ButtonChoice("BACK", "Select", 4),
    ButtonChoice("START", "Start", 6),
    ButtonChoice("LEFTSTICK", "L3", 7),
    ButtonChoice("RIGHTSTICK", "R3", 8),
    ButtonChoice("LEFTSHOULDER", "LB", 9),
    ButtonChoice("RIGHTSHOULDER", "RB", 10),
)

/** The choice for a scancode, if the editor offers it. */
fun keyChoice(scancode: Int): KeyChoice? = KEY_CHOICES.firstOrNull { it.scancode == scancode }

/** The choice with a stored name. */
fun keyChoiceByName(name: String): KeyChoice? = KEY_CHOICES.firstOrNull { it.name == name }

/** A label for a scancode, or its number when the editor does not offer it. */
fun shortcutLabel(scancode: Int): String = keyChoice(scancode)?.label ?: "#$scancode"

/** The choice for an engine button index, if the editor offers it. */
fun buttonChoice(button: Int): ButtonChoice? = BUTTON_CHOICES.firstOrNull { it.button == button }

/** The choice with a stored name. */
fun buttonChoiceByName(name: String): ButtonChoice? = BUTTON_CHOICES.firstOrNull { it.name == name }

/** A label for an engine button index. */
fun buttonLabel(button: Int): String = buttonChoice(button)?.label ?: "Button $button"

/**
 * One shortcut: a keyboard key, and where it can be pressed from.
 *
 * [rawPadButton] is a pad-button name the file holds that this version does not
 * know, or one a row already owns. It is written back unchanged, so a button
 * that means something to a newer Susanoo is not lost on save.
 */
data class Shortcut(
    /** USB HID usage id of the key this shortcut sends. */
    val scancode: Int,
    /** Engine button that sends this key instead of its own action. */
    val padButton: Int? = null,
    /** Shown on the Extra Keys bar. */
    val touch: Boolean = true,
    val rawPadButton: String? = null,
) {
    /** Label for the Extra Keys bar and the editor's key column. */
    val label: String get() = shortcutLabel(scancode)

    /** The name the file stores the key under. */
    val keyName: String get() = keyChoice(scancode)?.name ?: "SCANCODE_$scancode"
}

/**
 * One game's shortcuts, as an immutable value. Every edit returns a new
 * profile; [ShortcutsStore] writes it.
 *
 * [kept] holds the file's rows this version cannot represent (a key name it does
 * not know, a duplicate key, a row past [MAX_SHORTCUTS]), as JSON text. They are
 * not shown as editable rows, but a save writes them back after the editable
 * ones, so nothing a newer or hand-edited file holds is lost.
 */
data class ShortcutProfile(
    val shortcuts: List<Shortcut> = emptyList(),
    val kept: List<String> = emptyList(),
) {
    /** Whether the profile has no editable row (kept rows do not count). */
    val isEmpty: Boolean get() = shortcuts.isEmpty()

    /** Index of the shortcut for a scancode. */
    fun indexOf(scancode: Int): Int? = shortcuts.indexOfFirst { it.scancode == scancode }.takeIf { it >= 0 }

    /**
     * Adds a key, or answers the index of the row that already has it. `null`
     * when the profile is full: the editor stops offering "add" there.
     */
    fun add(scancode: Int): Pair<ShortcutProfile, Int?> {
        indexOf(scancode)?.let { return this to it }
        if (shortcuts.size >= MAX_SHORTCUTS) return this to null
        return copy(shortcuts = shortcuts + Shortcut(scancode)) to shortcuts.size
    }

    /** Removes a row; out-of-range indices are ignored. */
    fun remove(index: Int): ShortcutProfile =
        if (index !in shortcuts.indices) this else copy(shortcuts = shortcuts.filterIndexed { i, _ -> i != index })

    /**
     * Gives a row another key. A key another row already sends is that row's no
     * longer: a profile never sends the same key from two places.
     */
    fun setKey(index: Int, scancode: Int): ShortcutProfile {
        if (index !in shortcuts.indices) return this
        val other = indexOf(scancode)
        var rows = shortcuts
        if (other != null && other != index) rows = rows.filterIndexed { i, _ -> i != other }
        val target = if (other != null && other < index) index - 1 else index
        return copy(
            shortcuts = rows.mapIndexed { i, row ->
                if (i == target) row.copy(scancode = scancode, rawPadButton = row.rawPadButton) else row
            },
        )
    }

    /**
     * Gives a row a pad button, or takes it away. One button sends one key: the
     * row that held the button before loses it.
     */
    fun setPadButton(index: Int, button: Int?): ShortcutProfile {
        if (index !in shortcuts.indices) return this
        return copy(
            shortcuts = shortcuts.mapIndexed { i, row ->
                when {
                    i == index -> row.copy(padButton = button, rawPadButton = null)
                    button != null && row.padButton == button -> row.copy(padButton = null)
                    else -> row
                }
            },
        )
    }

    /** Shows or hides a row on the Extra Keys bar. */
    fun setTouch(index: Int, touch: Boolean): ShortcutProfile =
        if (index !in shortcuts.indices) this
        else copy(shortcuts = shortcuts.mapIndexed { i, row -> if (i == index) row.copy(touch = touch) else row })

    /** The key a pad button sends, if a shortcut was given it. */
    fun keyForButton(button: Int): Int? = shortcuts.firstOrNull { it.padButton == button }?.scancode

    /** The shortcuts the Extra Keys bar shows. */
    fun touchRows(): List<Shortcut> = shortcuts.filter { it.touch }

    /** Back to no editable rows: the player's "restore defaults". Kept rows stay. */
    fun restoreDefaults(): ShortcutProfile = copy(shortcuts = emptyList())
}

/**
 * The file of one game's profile: [SHORTCUTS_FILE] in the directory the caller
 * gives (the game's own data directory, next to its saves). Missing file is the
 * empty profile. A corrupt or newer file throws and is never overwritten.
 */
class ShortcutsStore(private val file: File) {
    /** Reads the profile, or the empty one when there is no file. */
    @Throws(StoreException::class)
    fun load(): ShortcutProfile {
        val json = JsonFile.read(file, SHORTCUTS_VERSION) ?: return ShortcutProfile()
        return JsonFile.decode(file) { ShortcutsFormat.decode(json) }
    }

    /** Writes [profile]. Refuses (throws) when the file on disk is corrupt or newer. */
    @Throws(StoreException::class)
    fun save(profile: ShortcutProfile) {
        load()
        JsonFile.write(file, ShortcutsFormat.encode(profile))
    }

    /** The file this store reads and writes. */
    val path: File get() = file

    companion object {
        /** The profile file of a game, given its own data directory. */
        fun inGameDataDir(gameDataDir: File): ShortcutsStore = ShortcutsStore(File(gameDataDir, SHORTCUTS_FILE))
    }
}

/** The JSON form of a profile, the same keys and names as `shortcuts.rs`. */
internal object ShortcutsFormat {
    fun decode(json: JSONObject): ShortcutProfile {
        val rows = Fields(json).optArray("shortcuts") ?: return ShortcutProfile()
        val result = mutableListOf<Shortcut>()
        val kept = mutableListOf<String>()
        for (index in 0 until rows.length()) {
            val row = rows.opt(index) as? JSONObject ?: throw SchemaException("shortcuts[$index]: expected an object")
            val fields = Fields(row)
            val key = fields.optString("key") ?: throw SchemaException("shortcuts[$index].key: missing")
            val touch = fields.boolean("touch", true)
            val padName = fields.optString("pad_button")
            // Rows this version cannot represent are kept as they are, not dropped:
            // a key name it does not know (it must not send another key), a
            // duplicate key, or a row past the editor's limit.
            val scancode = scancodeOf(key)
            if (scancode == null || result.any { it.scancode == scancode } || result.size >= MAX_SHORTCUTS) {
                kept += encodeJsonValue(row)
                continue
            }
            val button = padName?.let { buttonChoiceByName(it)?.button }
            val padButton = button?.takeIf { b -> result.none { it.padButton == b } }
            val raw = padName?.takeIf { padButton == null }
            result += Shortcut(scancode, padButton, touch, raw)
        }
        return ShortcutProfile(result, kept)
    }

    fun encode(profile: ShortcutProfile): JSONObject {
        val rows = JSONArray()
        for (shortcut in profile.shortcuts) {
            val row = JSONObject().put("key", shortcut.keyName)
            val name = shortcut.padButton?.let { buttonChoice(it)?.name } ?: shortcut.rawPadButton
            if (name != null) row.put("pad_button", name)
            row.put("touch", shortcut.touch)
            rows.put(row)
        }
        for (text in profile.kept) rows.put(decodeJsonValue(text))
        return JSONObject()
            .put("version", SHORTCUTS_VERSION)
            .put("shortcuts", rows)
    }

    /** A stored key name as a scancode: an editor name, or `SCANCODE_<n>` for a key the editor lacks. */
    private fun scancodeOf(name: String): Int? {
        keyChoiceByName(name)?.let { return it.scancode }
        val number = name.removePrefix("SCANCODE_").takeIf { it != name }?.toIntOrNull() ?: return null
        return number.takeIf { it in 1 until KEY_STATE_SLOTS }
    }
}
