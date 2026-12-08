package dev.susanoo.app.launcher

import kotlin.math.min

/** Dimensions of one game case, in dp. */
object LauncherLayout {
    data class CaseSize(val width: Float, val height: Float)

    /** A case is the shape of the box on a shelf, not a wide thumbnail. */
    const val CASE_ASPECT = 0.74f

    /** The narrowest a case ever gets: below it the title stops being readable. */
    const val MIN_WIDTH = 96f

    /**
     * The focused case: as tall as the screen allows, and no wider than a share
     * of it, so the next cases always peek in beside it. Landscape gives the row
     * a third of the width, portrait more (there is no room for a long row).
     */
    fun caseSize(viewportWidth: Float, viewportHeight: Float): CaseSize {
        val landscape = viewportWidth > viewportHeight
        val widthCap = viewportWidth * (if (landscape) 0.34f else 0.50f)
        val heightShare = if (landscape) 0.66f else 0.52f
        val widthByHeight = viewportHeight * heightShare * CASE_ASPECT
        val width = min(widthByHeight, widthCap).coerceAtLeast(MIN_WIDTH)
        return CaseSize(width, width / CASE_ASPECT)
    }
}
