package dev.susanoo.app.controls

import kotlin.math.min

/**
 * The pad editor's preview, as the pre-Compose editor drew it.
 *
 * The legacy editor (`crates/susanoo-ui/src/app.rs`, `pad_preview` at c68799d)
 * never measured the layout on the preview box: it drew a **miniature of a
 * phone surface** — a fixed virtual surface of 415x923 dp in portrait and
 * 923x415 dp in landscape — on a box that kept the screen's aspect ratio, with
 * `draw_scale = presets.scale * fit`, `fit = min(box / virtual)`. The pad in the
 * preview therefore sat exactly where it sits in a game on a phone of that
 * shape, only smaller, instead of overflowing the window or growing buttons the
 * size of the box.
 *
 * Everything here is pure and in dp, so the JVM tests pin the numbers and the
 * Compose preview only draws them.
 */
object PadPreviewGeometry {
    /** The virtual phone the preview is a miniature of, portrait (the legacy numbers). */
    const val VIRTUAL_PORTRAIT_WIDTH_DP = 415f

    /** The virtual phone the preview is a miniature of, portrait. */
    const val VIRTUAL_PORTRAIT_HEIGHT_DP = 923f

    /** Share of the screen's height the editor gives the preview, portrait (the legacy area). */
    const val PORTRAIT_AREA_SHARE = 0.62f

    /** Share of the screen's height the editor gives the preview, landscape. */
    const val LANDSCAPE_AREA_SHARE = 0.36f

    /** The smallest preview area, in dp (the legacy `preview_height.max(160.0)`). */
    const val MIN_AREA_HEIGHT_DP = 160f

    /** The virtual surface a preview of [orientation] is a miniature of. */
    fun virtualSurface(orientation: Orientation): PadSurface = when (orientation) {
        Orientation.PORTRAIT -> PadSurface(VIRTUAL_PORTRAIT_WIDTH_DP, VIRTUAL_PORTRAIT_HEIGHT_DP)
        Orientation.LANDSCAPE -> PadSurface(VIRTUAL_PORTRAIT_HEIGHT_DP, VIRTUAL_PORTRAIT_WIDTH_DP)
    }

    /** The screen as the player holds it in [orientation]: the longer side is its width. */
    fun screenSurface(screen: PadSurface, orientation: Orientation): PadSurface = when (orientation) {
        Orientation.PORTRAIT -> PadSurface(min(screen.width, screen.height), maxSurfaceSide(screen))
        Orientation.LANDSCAPE -> PadSurface(maxSurfaceSide(screen), min(screen.width, screen.height))
    }

    /**
     * The preview box inside [area]: the largest box of [aspect] that fits,
     * centred (the legacy `letterbox`).
     */
    fun letterbox(area: PadSurface, aspect: Float): PadSurface {
        if (area.width <= 0f || area.height <= 0f) return PadSurface(0f, 0f)
        if (aspect <= 0f) return PadSurface(0f, 0f)
        val byWidth = PadSurface(area.width, area.width / aspect)
        return if (byWidth.height <= area.height) byWidth else PadSurface(area.height * aspect, area.height)
    }

    /** The height the editor gives the preview's area in [orientation]. */
    fun areaHeight(screen: PadSurface, orientation: Orientation): Float {
        val share = if (orientation == Orientation.LANDSCAPE) LANDSCAPE_AREA_SHARE else PORTRAIT_AREA_SHARE
        return (screenSurface(screen, orientation).height * share).coerceAtLeast(MIN_AREA_HEIGHT_DP)
    }

    /**
     * How much the pad is reduced inside [box] for a preview of [orientation]:
     * the smallest of the box's two sides against the virtual phone's, so the
     * whole virtual surface fits (the legacy `fit`).
     */
    fun fit(box: PadSurface, orientation: Orientation): Float {
        val virtual = virtualSurface(orientation)
        if (box.width <= 0f || box.height <= 0f) return 0f
        return min(box.width / virtual.width, box.height / virtual.height)
    }

    /**
     * The geometry the preview draws and edits with: the layout on [box], at
     * the player's scale times [fit], and without the surface's own overlap fit
     * (the box is a window onto the virtual phone, not the phone).
     */
    fun geometry(layout: FreePad, box: PadSurface, orientation: Orientation, scale: Float): PadGeometry =
        PadGeometry(layout, box, scale * fit(box, orientation), fit = 1f)
}

private fun maxSurfaceSide(surface: PadSurface): Float = maxOf(surface.width, surface.height)
