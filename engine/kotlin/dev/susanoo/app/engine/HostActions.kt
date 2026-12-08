package dev.susanoo.app.engine

/**
 * What the Compose overlay — and, later, the Kotlin pad and its editor — can ask
 * of the host. Deliberately small: the pad is a separate slice and reaches the
 * engine through these actions and the [EngineScreen] slot, never by touching
 * the bridge itself.
 */
interface HostActions {
    fun resumeGame()

    fun pauseGame()

    fun setSpeed(multiplier: Float)

    /** Ends this game: stops the engine, then finishes the activity. */
    fun leaveGame()

    /** The player dismissed the keyboard (Back) or the game asked for it to go. */
    fun hideIme()

    /** The UI carried out the pending keyboard request; it is not carried out again. */
    fun imeConsumed()

    /** The soft keyboard, on or off (the Extra Keys bar's KEY, the panel's KEY). */
    fun toggleKeyboard()

    /** The pause menu's SHORTCUTS: the per-game shortcut editor, paused only. */
    fun openShortcuts()

    /** Done in the shortcut editor: the saved profile is what the controls use from now on. */
    fun closeShortcuts()

    fun sendText(text: String)

    /** A key of a physical keyboard (or any non-pad device), with the device it came from. */
    fun sendKey(
        deviceId: Int,
        keyCode: Int,
        pressed: Boolean,
        repeat: Boolean,
        metaState: Int,
    )

    fun padButton(
        deviceId: Int,
        keyCode: Int,
        pressed: Boolean,
    )

    /** The physical left stick, both components in -1..1. */
    fun padStick(
        deviceId: Int,
        x: Float,
        y: Float,
    )

    /** The pad's hat (the D-pad as motion), both components in -1..1. */
    fun padHat(
        deviceId: Int,
        x: Float,
        y: Float,
    )

    /** `phase` is 0 down, 1 move, 2 up; x and y are pixels. */
    fun touch(
        id: Long,
        phase: Int,
        x: Float,
        y: Float,
    )
}

/** One speed the pause menu offers. */
data class FastForwardOption(
    val multiplier: Float,
    val label: String,
)

/**
 * The fast-forward speeds the pause menu offers.
 *
 * The list is the game's own when the launcher passes it
 * ([GameActivity.EXTRA_FAST_FORWARD], for example `"1,2,4"`); otherwise
 * [DEFAULT], which is 1x through 5x. Values are filtered (finite, > 0, at most [MAX]), de-duplicated and
 * sorted, and 1x is always present, so a bad extra cannot ask the engine for an
 * absurd speed and the menu can always go back to normal speed.
 */
object FastForwardPolicy {
    const val MAX = 16f

    val DEFAULT: List<FastForwardOption> = listOf(1f, 2f, 3f, 4f, 5f).map(::optionOf)

    fun fromExtra(raw: String?): List<FastForwardOption> {
        if (raw.isNullOrBlank()) return DEFAULT
        val parsed =
            raw
                .split(',')
                .mapNotNull { it.trim().toFloatOrNull() }
                .filter { it.isFinite() && it > 0f && it <= MAX }
                .distinct()
                .sorted()
        if (parsed.isEmpty()) return DEFAULT
        val withNormalSpeed = if (parsed.first() == 1f) parsed else listOf(1f) + parsed
        return withNormalSpeed.map(::optionOf)
    }

    private fun optionOf(multiplier: Float): FastForwardOption = FastForwardOption(multiplier, "${trimmed(multiplier)}x")

    private fun trimmed(multiplier: Float): String =
        if (multiplier == multiplier.toInt().toFloat()) multiplier.toInt().toString() else multiplier.toString()
}
