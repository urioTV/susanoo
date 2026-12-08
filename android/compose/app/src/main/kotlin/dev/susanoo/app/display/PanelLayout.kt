package dev.susanoo.app.display

import kotlin.math.floor

/**
 * Layout rules for the panel, as plain numbers (density-independent points).
 * The composables read these; the tests pin them without a device.
 */
object PanelLayout {
    /** Which parts of the panel a view shows. */
    data class Regions(
        /** The static background (library, start-up). Never interactive. */
        val background: Boolean,
        /** The game's controls: the host's content. */
        val controls: Boolean,
        /** The pad-placement switch, within the controls. */
        val padSwitch: Boolean,
    )

    fun regions(view: PanelView, padSwitchVisible: Boolean): Regions =
        when (view) {
            PanelView.OFF -> Regions(background = false, controls = false, padSwitch = false)
            PanelView.BACKGROUND -> Regions(background = true, controls = false, padSwitch = false)
            PanelView.CONTROLS -> Regions(background = false, controls = true, padSwitch = padSwitchVisible)
        }

    data class Split(val sideBySide: Boolean, val controlsExtent: Float)

    /** The legacy arrangement: a left column on wide panels, a top strip on tall panels. */
    fun split(width: Float, height: Float): Split {
        val wide = width >= height
        val extent = if (wide) (width * 0.34f).coerceIn(300f, 560f) else (height * 0.28f).coerceIn(250f, 430f)
        val available = (if (wide) width else height) - 28f - 12f
        // Keep usable pad space even on compact displays.
        return Split(wide, extent.coerceAtMost((available * 0.68f).coerceAtLeast(0f)))
    }

    /** How a row of buttons is laid out: its columns and rows. */
    data class RowPlan(val columns: Int, val rows: Int)

    /**
     * A row of [items] buttons in [widthDp], each at least [minTouchDp] wide
     * with [gapDp] between them: as many columns as fit (at least one, at most
     * [items]), wrapping onto more rows instead of squeezing a button below its
     * touch target. The speed row on a narrow panel uses this rule.
     */
    fun rowPlan(
        widthDp: Float,
        items: Int,
        minTouchDp: Float = 48f,
        gapDp: Float = 8f,
    ): RowPlan {
        require(items >= 0) { "items must not be negative" }
        if (items == 0) return RowPlan(columns = 0, rows = 0)
        val width = if (widthDp.isNaN()) 0f else widthDp
        val fit = floor((width + gapDp) / (minTouchDp + gapDp)).toInt()
        val columns = fit.coerceIn(1, items)
        return RowPlan(columns = columns, rows = (items + columns - 1) / columns)
    }
}
