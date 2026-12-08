package dev.susanoo.app.controls

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.susanoo.app.launcher.Pixel
import dev.susanoo.app.launcher.Terminus

/**
 * The pad's shapes, shared by the game's pad and the editor's preview: one
 * D-pad box and one circle per control, drawn with [drawDpad] and the
 * pre-Compose renderer's outline rules (`susanoo-ui/src/gamepad.rs`).
 *
 * Neither composable takes pointer input or sets press semantics of its own:
 * the game layer attaches the press actions and the four direction nodes, and
 * the editor attaches the selection. One drawing, two users, no zone claimed
 * twice.
 */

/** How far outside a selected item's outline the editor draws its ring, in dp. */
const val SELECTION_RING_GAP_DP = 4f

/** The editor's selection ring width, in dp. */
const val SELECTION_RING_WIDTH_DP = 2f

/**
 * The D-pad at [centre] (dp), in a box of `2 * radiusDp` across.
 *
 * [scale] is the drawn scale: strokes thin out with it, as the legacy renderer's
 * do. [selected] draws the editor's accent ring around it. [content] is laid
 * out inside the box, so the caller's direction nodes sit in the box's own
 * coordinates.
 */
@Composable
fun PadDpad(
    centre: Pair<Float, Float>,
    radiusDp: Float,
    directions: Int,
    style: DpadStyle,
    opacity: Float,
    scale: Float,
    modifier: Modifier = Modifier,
    selected: Boolean = false,
    content: @Composable BoxScope.() -> Unit = {},
) {
    Box(
        modifier = Modifier
            .offset(x = (centre.first - radiusDp).dp, y = (centre.second - radiusDp).dp)
            .size((radiusDp * 2f).dp)
            .drawBehind {
                drawDpad(directions, style, Color.White, opacity, scale)
                if (selected) {
                    drawCircle(
                        Pixel.Accent,
                        radius = size.minDimension / 2f + SELECTION_RING_GAP_DP.dp.toPx(),
                        style = Stroke(SELECTION_RING_WIDTH_DP.dp.toPx()),
                    )
                }
            }
            .then(modifier),
        content = content,
    )
}

/**
 * One control's circle: the inset outline, the faint fill while it is held and
 * its label, in the app's own font (Terminus, as the legacy pad drew it) at the
 * renderer's label size.
 *
 * [selected] adds the editor's accent ring. [content] is laid out inside the
 * circle (the label is drawn after it, centred).
 */
@Composable
fun PadButton(
    centre: Pair<Float, Float>,
    radiusDp: Float,
    label: String,
    labelSizeDp: Float,
    held: Boolean,
    opacity: Float,
    scale: Float,
    modifier: Modifier = Modifier,
    selected: Boolean = false,
    content: @Composable BoxScope.() -> Unit = {},
) {
    val ink = padInk(opacity, if (held) 1f else 0.92f)
    Box(
        modifier = Modifier
            .offset(x = (centre.first - radiusDp).dp, y = (centre.second - radiusDp).dp)
            .size((radiusDp * 2f).dp)
            .drawBehind {
                val radius = size.minDimension / 2f
                if (held) {
                    drawCircle(Color.White.copy(alpha = (opacity * 0.15f).coerceIn(0f, 1f)), radius = radius)
                }
                // dp, converted here: `DrawScope` measures in pixels (see `PadRender`).
                drawCircle(ink, radius = radius, style = Stroke(width = controlStroke(scale, held).dp.toPx()))
                if (selected) {
                    drawCircle(
                        Pixel.Accent,
                        radius = radius + SELECTION_RING_GAP_DP.dp.toPx(),
                        style = Stroke(SELECTION_RING_WIDTH_DP.dp.toPx()),
                    )
                }
            }
            .then(modifier),
        contentAlignment = Alignment.Center,
    ) {
        content()
        Text(text = label, fontFamily = Terminus, fontSize = labelSizeDp.sp, color = ink)
    }
}
