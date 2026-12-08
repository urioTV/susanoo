package dev.susanoo.app.engine

/** A rectangle in dp, from the top-left of the window's safe area. */
data class DpRect(
    val left: Float,
    val top: Float,
    val width: Float,
    val height: Float,
) {
    val right: Float get() = left + width
    val bottom: Float get() = top + height
    val isEmpty: Boolean get() = width <= 0f || height <= 0f

    fun intersects(other: DpRect): Boolean =
        !isEmpty && !other.isEmpty && left < other.right && other.left < right && top < other.bottom && other.top < bottom
}

/**
 * Where the game's picture and the controls go, inside the window's safe area
 * (the caller applies the system insets before it asks).
 *
 * - [picture]: the game's picture, 4:3 (RGSS's own shape), fitted and centred.
 *   The engine draws it.
 * - [extraKeys]: the Extra Keys bar, a strip of [EXTRA_KEYS_HEIGHT] dp, when the
 *   profile has keys on the touch row. Landscape: along the bottom, under the
 *   picture. Portrait: directly under the picture.
 * - [pad]: the surface the on-screen pad is measured on: **the whole safe area**,
 *   exactly as the pre-Compose build measured it (`TouchPad::surface` was the
 *   window in dp). Every stored layout's `x`/`y` are fractions of the gameplay
 *   surface, so measuring them on a smaller box (the strip below the picture)
 *   pulled the authored cluster together in dp while its diameters stayed fixed
 *   and made the buttons overlap. The pad draws over the whole area and claims a
 *   touch only on a drawn zone, so the picture still gets every other touch;
 *   in portrait the built-in layouts keep their controls below the 4:3 picture
 *   because that is where their fractions put them.
 */
data class ControlsRegions(
    val landscape: Boolean,
    val picture: DpRect,
    val pad: DpRect,
    val extraKeys: DpRect?,
)

object GameControlsLayout {
    const val EXTRA_KEYS_HEIGHT = 56f

    /**
     * The room the portrait picture leaves below itself for the pad, whichever
     * surface the pad measures on: the lower part of the window is where the
     * built-in portrait layouts put their controls.
     */
    const val MIN_PAD_HEIGHT = 180f

    /** RGSS's own picture shape (544x416 and 640x480 are both 4:3). */
    const val PICTURE_WIDTH = 4f
    const val PICTURE_HEIGHT = 3f

    fun compute(
        width: Float,
        height: Float,
        extraKeys: Boolean,
    ): ControlsRegions {
        require(width >= 0f && height >= 0f) { "a window has no negative size" }
        val landscape = width >= height
        val strip = if (extraKeys) EXTRA_KEYS_HEIGHT.coerceAtMost(height) else 0f
        // The pad is measured on the whole safe area, in both orientations.
        val surface = DpRect(0f, 0f, width, height)
        return if (landscape) {
            val area = height - strip
            val (pw, ph) = fit(width, area)
            val picture = DpRect((width - pw) / 2f, (area - ph) / 2f, pw, ph)
            val bar = if (extraKeys) DpRect(0f, area, width, strip) else null
            ControlsRegions(true, picture, surface, bar)
        } else {
            // Portrait: the picture takes the top; the pad keeps MIN_PAD_HEIGHT if it can.
            val below = (height - strip).coerceAtLeast(0f)
            val maxPicture = (below - MIN_PAD_HEIGHT).coerceAtLeast(below * 0.4f)
            val (pw, ph) = fit(width, maxPicture)
            val picture = DpRect((width - pw) / 2f, 0f, pw, ph)
            val bar = if (extraKeys) DpRect(0f, ph, width, strip) else null
            ControlsRegions(false, picture, surface, bar)
        }
    }

    /** The largest 4:3 rectangle in a box. */
    private fun fit(
        width: Float,
        height: Float,
    ): Pair<Float, Float> {
        val byWidthH = width * PICTURE_HEIGHT / PICTURE_WIDTH
        return if (byWidthH <= height) {
            width to byWidthH
        } else {
            height * PICTURE_WIDTH / PICTURE_HEIGHT to height
        }
    }
}
