package dev.susanoo.app.display

/**
 * Which display the panel may use, decided on plain values so the rule is
 * testable on the JVM. The adapter maps each `android.view.Display` to a
 * [DisplayCandidate] and asks here.
 *
 * The rule is the one `SecondaryPanel.java` had: a display that is not the
 * default one, valid, and flagged `FLAG_PRESENTATION` (the flag that makes a
 * `Presentation` legal). The system's order is kept; no display id and no
 * physical position is assumed. A display without the flag is refused, not
 * forced.
 */

/** A display as the policy sees it. */
data class DisplayCandidate(
    val id: Int,
    /** `Display.DEFAULT_DISPLAY`: the main window's screen, never the panel. */
    val isDefault: Boolean,
    /** `Display.isValid()`. */
    val isValid: Boolean,
    /** `Display.getFlags()`. */
    val flags: Int,
)

object DisplayChoice {
    /** `android.view.Display.FLAG_PRESENTATION`, spelled out so JVM tests need no Android. */
    const val FLAG_PRESENTATION: Int = 0x8

    /** The first display the panel may present on, in the system's order; `null` if none. */
    fun pick(displays: List<DisplayCandidate>): DisplayCandidate? =
        displays.firstOrNull { usable(it) }

    /** Displays beside the default one, usable or not (for the log). */
    fun othersCount(displays: List<DisplayCandidate>): Int = displays.count { !it.isDefault }

    fun usable(display: DisplayCandidate): Boolean =
        !display.isDefault && display.isValid && (display.flags and FLAG_PRESENTATION) != 0
}
