package dev.susanoo.app.launcher

import androidx.compose.ui.graphics.Color
import kotlin.math.abs
import kotlin.math.roundToInt

/**
 * The palette of the pixel-art launcher, exactly as the Rust UI's
 * `crates/susanoo-ui/src/theme.rs` at c68799d defines it. Screens never
 * hardcode a colour of their own.
 */
object Pixel {
    /** App background. */
    val Bg = Color(0x0F, 0x12, 0x20)
    /** Panel and card surface. */
    val Panel = Color(0x1A, 0x1F, 0x33)
    /** Raised surface (hover, focus). */
    val PanelHi = Color(0x23, 0x2A, 0x44)
    /** Pressed / selected surface. */
    val PanelActive = Color(0x2C, 0x35, 0x55)
    /** Input field background. */
    val InputBg = Color(0x0A, 0x0D, 0x18)
    /** Default border. */
    val Border = Color(0x3B, 0x44, 0x68)
    /** Border on hover or focus. */
    val BorderHi = Color(0x5A, 0x66, 0x99)
    /** Primary text. */
    val Text = Color(0xE8, 0xE6, 0xD9)
    /** Secondary text. */
    val TextDim = Color(0x9A, 0xA3, 0xC0)
    /** Muted text. */
    val TextFaint = Color(0x6B, 0x74, 0x95)
    /** Accent (primary action, selection). */
    val Accent = Color(0xF2, 0xB3, 0x3D)
    /** Accent on hover. */
    val AccentHi = Color(0xFF, 0xD1, 0x66)
    /** Text drawn on top of the accent. */
    val AccentText = Color(0x1A, 0x14, 0x05)
    /** Error. */
    val Danger = Color(0xE5, 0x48, 0x4D)
    /** Success. */
    val Success = Color(0x4C, 0xC3, 0x8A)
    /** Hard drop shadow. */
    val Shadow = Color(0x05, 0x07, 0x0E)
}

/**
 * The colour a game's cover placeholder gets, derived from its stable id:
 * FNV-1a 32 over the id's bytes, hue from the hash, HSL(0.55, 0.55).
 *
 * Identical to `theme::identity_colour` in the Rust UI, so a game keeps the
 * same placeholder colour before and after the port.
 */
fun identityColor(id: String): Color {
    val hue = (fnv1a(id) % 360u).toFloat()
    val (r, g, b) = hslToRgb(hue, 0.55f, 0.55f)
    return Color(r, g, b)
}

/** The darker companion colour the same identifier gets (`theme::identity_colour_dark`). */
fun identityColorDark(id: String): Color {
    val hue = (fnv1a(id) % 360u).toFloat()
    val (r, g, b) = hslToRgb(hue, 0.60f, 0.22f)
    return Color(r, g, b)
}

/** The first letter of a title, upper-cased: the fallback mark on a cover. */
fun initialOf(title: String): String =
    title.trim().firstOrNull()?.uppercaseChar()?.toString() ?: "?"

private fun fnv1a(text: String): UInt {
    var hash = 0x811C9DC5u
    for (byte in text.toByteArray(Charsets.UTF_8)) {
        hash = (hash xor (byte.toInt() and 0xFF).toUInt()) * 0x01000193u
    }
    return hash
}

private fun hslToRgb(hue: Float, saturation: Float, lightness: Float): Triple<Int, Int, Int> {
    val c = (1.0f - abs(2.0f * lightness - 1.0f)) * saturation
    val h = hue / 60.0f
    val x = c * (1.0f - abs(h % 2.0f - 1.0f))

    val (r, g, b) = when (h.toInt()) {
        0 -> Triple(c, x, 0.0f)
        1 -> Triple(x, c, 0.0f)
        2 -> Triple(0.0f, c, x)
        3 -> Triple(0.0f, x, c)
        4 -> Triple(x, 0.0f, c)
        else -> Triple(c, 0.0f, x)
    }

    val m = lightness - c / 2.0f
    fun channel(value: Float): Int = ((value + m).coerceIn(0.0f, 1.0f) * 255.0f).roundToInt()
    return Triple(channel(r), channel(g), channel(b))
}
