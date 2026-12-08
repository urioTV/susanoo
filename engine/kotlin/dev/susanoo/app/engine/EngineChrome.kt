package dev.susanoo.app.engine

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Shapes
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.susanoo.app.launcher.LauncherTheme
import dev.susanoo.app.launcher.Pixel
import dev.susanoo.app.launcher.PixelControl
import dev.susanoo.app.launcher.pixelPanel

/**
 * The in-game chrome, on the launcher's pixel theme ([Pixel], [LauncherTheme]
 * and the Terminus family, `dev.susanoo.app.launcher.PixelTheme.kt`): one source
 * of truth for colour and type. This file adds only what the game screens need:
 * the legacy pause window's geometry ([ChromeMetrics]), the square shapes of the
 * theme, the start-up indicator and the overlays' scrim.
 *
 * The geometry is the legacy egui one, measured from the captures at 390 dpi
 * (2.4375 px per dp, so one egui point is one dp).
 */
object ChromeMetrics {
    /** A menu button's height (the legacy `MENU_ROW_HEIGHT`). */
    val RowHeight = 48.dp

    /** A menu button's width, and the pause window's content width. */
    val ButtonWidth = 200.dp

    /** The pause window's width: 244 dp, centred. */
    val WindowWidth = 244.dp

    /** The gap between two rows: 8 dp of spacing plus 6 dp of item spacing. */
    val RowGap = 14.dp

    /** Cells of the start-up indicator, and their size and gap. */
    const val INDICATOR_CELLS = 9
    val CellSize = 18.dp
    val CellGap = 4.dp
}

/** The pause overlay's dimming of the picture: black at 170/255, as the legacy scrim. */
val ChromeScrim = Color(0xAA000000)

/** Square corners everywhere: the theme has no rounded edge. */
private val SquareShape = RoundedCornerShape(0.dp)

private val ChromeShapes =
    Shapes(
        extraSmall = SquareShape,
        small = SquareShape,
        medium = SquareShape,
        large = SquareShape,
        extraLarge = SquareShape,
    )

/**
 * The overlays' theme: the launcher's theme (palette and Terminus), with the
 * Material roles the launcher leaves at Material's own defaults (the surface
 * containers, the inverse roles) set to the same palette, and square shapes. No
 * purple tonal default is left under the game's overlays or the pad.
 */
@Composable
fun ChromeTheme(content: @Composable () -> Unit) {
    LauncherTheme {
        MaterialTheme(
            colorScheme =
                MaterialTheme.colorScheme.copy(
                    surfaceDim = Pixel.Bg,
                    surfaceBright = Pixel.PanelActive,
                    surfaceContainerLowest = Pixel.InputBg,
                    surfaceContainerLow = Pixel.Bg,
                    surfaceContainer = Pixel.Panel,
                    surfaceContainerHigh = Pixel.PanelHi,
                    surfaceContainerHighest = Pixel.PanelActive,
                    inverseSurface = Pixel.Text,
                    inverseOnSurface = Pixel.Bg,
                    inversePrimary = Pixel.Accent,
                    scrim = Pixel.Shadow,
                ),
            typography = MaterialTheme.typography,
            shapes = ChromeShapes,
            content = content,
        )
    }
}

/**
 * A menu button: the launcher's [PixelControl] (fill, border, focus ring and
 * press states of the shared theme), at 200 x 48 dp in the pause window. [primary]
 * is the accent button (Continue, the error's LEAVE). The tag and the click are
 * the control's own.
 */
@Composable
fun ChromeButton(
    text: String,
    tag: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    primary: Boolean = false,
) {
    PixelControl(
        tag = tag,
        onClick = onClick,
        enabled = enabled,
        primary = primary,
        modifier = modifier.height(ChromeMetrics.RowHeight),
    ) {
        Text(
            text = text,
            style = MaterialTheme.typography.titleMedium,
            color = when {
                !enabled -> Pixel.TextFaint
                primary -> Pixel.AccentText
                else -> Pixel.Text
            },
            textAlign = TextAlign.Center,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

/**
 * One fast-forward choice: a [PixelControl] that shows whether its multiplier is
 * the one in force (`selected`, which the Android harness reads). It is a single
 * choice in the speed row, so it fills its share of the row's width.
 */
@Composable
fun ChromeChip(
    label: String,
    selected: Boolean,
    tag: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    PixelControl(
        tag = tag,
        onClick = onClick,
        primary = selected,
        selected = selected,
        modifier = modifier.height(ChromeMetrics.RowHeight),
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.titleMedium,
            color = if (selected) Pixel.AccentText else Pixel.Text,
            textAlign = TextAlign.Center,
            maxLines = 1,
        )
    }
}

/**
 * Which cells of the start-up indicator are lit after [elapsedSeconds]: a bar
 * three cells wide that runs right, then left, six cells a second. It is the
 * pure form of `susanoo-ui`'s `starting::indicator`, so a slow start reads as
 * working, and it never claims a measured progress.
 */
fun indicatorLitCells(elapsedSeconds: Float): BooleanArray {
    val span = ChromeMetrics.INDICATOR_CELLS - 3
    val travelled = (maxOf(elapsedSeconds, 0f) * 6f).toInt()
    val phase = travelled % (span * 2)
    val position = if (phase <= span) phase else span * 2 - phase
    return BooleanArray(ChromeMetrics.INDICATOR_CELLS) { it >= position && it < position + 3 }
}

/**
 * The start-up indicator: [ChromeMetrics.INDICATOR_CELLS] square cells in a flat
 * panel, lit by [indicatorLitCells]. The lit cells are the accent, the others the
 * raised panel colour.
 */
@Composable
fun ChromeIndicator(
    elapsedSeconds: Float,
    modifier: Modifier = Modifier,
) {
    val lit = indicatorLitCells(elapsedSeconds)
    Box(
        modifier =
            modifier
                .pixelPanel(Pixel.Panel, Pixel.Border)
                .padding(horizontal = 8.dp, vertical = 4.dp),
    ) {
        Row {
            lit.forEachIndexed { index, on ->
                if (index > 0) Spacer(Modifier.width(ChromeMetrics.CellGap))
                Box(
                    Modifier
                        .size(ChromeMetrics.CellSize)
                        .drawBehind {
                            drawRect(if (on) Pixel.Accent else Pixel.PanelActive, size = size)
                        },
                )
            }
        }
    }
}
