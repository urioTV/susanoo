package dev.susanoo.app.companion

import org.json.JSONArray
import org.json.JSONObject

/**
 * What the game told Susanoo about itself, for the second screen.
 *
 * The engine publishes a plain Hash from an Essentials-based game (party, bag,
 * dex, money, badges, map) and carries it here as JSON. Everything is optional:
 * a game that is not Essentials publishes nothing, and a field an old version of
 * a game does not have simply arrives empty.
 */
data class Companion(
    val game: String? = null,
    /** Where the game's own party icons were written, or null when it has none. */
    val iconDir: String? = null,
    val party: List<PartyMon> = emptyList(),
    val bag: List<BagItem> = emptyList(),
    val map: String? = null,
    val mapId: Int? = null,
    val money: Int? = null,
    val badges: Int? = null,
    val frames: Int? = null,
    /** `Graphics.frame_rate`, which turns `frames` into time. */
    val frameRate: Int? = null,
    /** The game's own pocket names, indexed like [BagItem.pocket]; may hold gaps. */
    val pocketNames: List<String?> = emptyList(),
    val dexSeen: Int? = null,
    val dexOwned: Int? = null,
    /** The question the game is waiting on, or null when it is not the panel's turn. */
    val battle: Battle? = null,
) {
    /** Whether the game published anything at all. */
    val isKnown: Boolean get() = game != null || party.isNotEmpty() || map != null

    /**
     * The play timer, as the game's trainer card shows it (`H:MM`). Essentials
     * keeps it as `Graphics.frame_count`; the frame rate is the game's own (40
     * in Essentials when the game does not say).
     */
    val playtime: String?
        get() = frames?.let { frame ->
            val minutes = frame.toLong() / (frameRate?.takeIf { it > 0 } ?: 40) / 60
            "%d:%02d".format(minutes / 60, minutes % 60)
        }

    /** The pocket's name: the game's own, else Essentials' standard eight. */
    fun pocketName(pocket: Int): String =
        pocketNames.getOrNull(pocket)
            ?: when (pocket) {
                1 -> "Items"
                2 -> "Medicine"
                3 -> "Poké Balls"
                4 -> "TMs & HMs"
                5 -> "Berries"
                6 -> "Mail"
                7 -> "Battle Items"
                8 -> "Key Items"
                else -> "Pocket $pocket"
            }
}

/** A snapshot from the engine's JSON, or `null` when there is none. */
fun parseCompanion(json: String?): Companion? {
    if (json.isNullOrBlank()) return null
    return runCatching {
        val root = JSONObject(json)
        Companion(
            game = root.text("game"),
            iconDir = root.text("iconDir"),
            party = root.list("party").mapNotNull { entry ->
                val mon = entry as? JSONObject ?: return@mapNotNull null
                PartyMon(
                    icon = mon.text("icon"),
                    iconFrame = mon.number("iconFrame"),
                    iconFrames = mon.number("iconFrames"),
                    name = mon.text("name"),
                    level = mon.number("level"),
                    hp = mon.number("hp"),
                    total = mon.number("total"),
                    // Essentials spells "healthy" as the status NONE.
                    status = mon.text("status")?.takeUnless { it.equals("NONE", ignoreCase = true) },
                    item = mon.text("item"),
                    egg = mon.optBoolean("egg", false),
                    gender = mon.text("gender"),
                )
            },
            bag = root.list("bag").mapNotNull { entry ->
                val item = entry as? JSONObject ?: return@mapNotNull null
                BagItem(
                    name = item.text("name"),
                    quantity = item.number("quantity") ?: 0,
                    pocket = item.number("pocket") ?: 0,
                )
            },
            map = root.text("map"),
            mapId = root.number("mapId"),
            money = root.number("money"),
            badges = root.number("badges"),
            frames = root.number("frames"),
            frameRate = root.number("frameRate"),
            pocketNames = root.list("pocketNames").map { (it as? String)?.takeIf(String::isNotBlank) },
            dexSeen = root.number("dexSeen"),
            dexOwned = root.number("dexOwned"),
            battle = root.optJSONObject("battle")?.let { readBattle(it) },
        )
    }.getOrNull()
}

/** A string field, or `null` when it is absent or JSON null. */
private fun JSONObject.text(name: String): String? =
    if (isNull(name)) null else optString(name).takeIf { it.isNotEmpty() }

/** A number field, or `null` when it is absent or JSON null. */
private fun JSONObject.number(name: String): Int? =
    if (isNull(name) || !has(name)) null else optInt(name).takeIf { opt(name) is Number }

/** An array field, or an empty list when it is absent. */
private fun JSONObject.list(name: String): List<Any?> {
    val array = optJSONArray(name) ?: return emptyList()
    return (0 until array.length()).map { index -> array.opt(index) }
}

/**
 * The battle question the game is waiting on: its command menu (FIGHT / BAG /
 * POKéMON / RUN) or the moves of the active Pokémon.
 */
data class Battle(
    val kind: String,
    val battler: String?,
    val commands: List<String>,
    /** Whether this battler may mega evolve right now: the panel offers it. */
    val mega: Boolean,
    val moves: List<BattleMove>,
) {
    val isCommand: Boolean get() = kind == "command"
    val isMove: Boolean get() = kind == "move"
}

/** One move of the active Pokémon, as the game's own fight window shows it. */
data class BattleMove(
    val name: String?,
    val pp: Int?,
    val ppMax: Int?,
    val type: String?,
    val usable: Boolean,
)

private fun readBattle(root: JSONObject): Battle =
    Battle(
        kind = root.optString("kind"),
        battler = root.text("battler"),
        commands = root.list("commands").map { it?.toString() ?: "" },
        mega = root.optBoolean("mega", false),
        moves = root.list("moves").mapNotNull { entry ->
            val move = entry as? JSONObject ?: return@mapNotNull null
            BattleMove(
                name = move.text("name"),
                pp = move.number("pp"),
                ppMax = move.number("ppMax"),
                type = move.text("type"),
                usable = move.optBoolean("usable", true),
            )
        },
    )

/** One party slot. */
data class PartyMon(
    /** The game's own icon sheet, as a file name inside [Companion.iconDir]. */
    val icon: String? = null,
    /** One frame's edge, in pixels, and how many frames the sheet holds. */
    val iconFrame: Int? = null,
    val iconFrames: Int? = null,
    val name: String?,
    val level: Int?,
    val hp: Int?,
    val total: Int?,
    val status: String?,
    val item: String?,
    val egg: Boolean,
    val gender: String?,
) {
    /** The health a bar draws, 0..1. */
    val fraction: Float
        get() {
            val total = total ?: return 0f
            if (total <= 0) return 0f
            return ((hp ?: 0).toFloat() / total).coerceIn(0f, 1f)
        }

    val isFainted: Boolean get() = (hp ?: 0) <= 0
}

/** One bag entry. */
data class BagItem(val name: String?, val quantity: Int, val pocket: Int)
