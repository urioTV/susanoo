package dev.susanoo.app.controls

import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.setProgress
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import dev.susanoo.app.launcher.Pixel
import dev.susanoo.app.launcher.ShadowOffset
import dev.susanoo.app.launcher.Touch
import dev.susanoo.app.launcher.pixelPanel
import java.util.Locale

/**
 * The one editor widget the launcher's pixel theme does not have: the legacy
 * slider.
 *
 * The Rust editor used an `egui::Slider` with the theme's visuals, which the
 * captures show as a `PANEL` track with a square handle, a bordered value box
 * and the setting's name after it (`1.00 scale`, `0.80 opacity`). Everything
 * else in the editor comes from `launcher/PixelTheme.kt`, so the screen shares
 * the launcher's palette, font and shapes instead of a second copy.
 */
@Composable
fun PadSlider(
    name: String,
    value: Float,
    range: ClosedFloatingPointRange<Float>,
    onChange: (Float) -> Unit,
    tag: String,
    /** The row's height: the launcher's 48 dp by default, the compact editor's 33 dp. */
    height: Dp = Touch,
) {
    val span = (range.endInclusive - range.start).coerceAtLeast(1e-6f)
    val fraction = ((value - range.start) / span).coerceIn(0f, 1f)
    val text = padNumber(value)

    fun valueAt(x: Float, width: Float): Float {
        val f = (x / width.coerceAtLeast(1f)).coerceIn(0f, 1f)
        return range.start + f * span
    }

    Row(
        modifier = Modifier.fillMaxWidth().height(height),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Box(
            modifier = Modifier
                .width(100.dp)
                .height(height)
                .testTag(tag)
                .semantics {
                    contentDescription = name
                    stateDescription = text
                    progressBarRangeInfo = ProgressBarRangeInfo(value, range)
                    setProgress { target ->
                        onChange(target.coerceIn(range.start, range.endInclusive))
                        true
                    }
                }
                .pointerInput(range) { detectTapGestures { valueAt(it.x, size.width.toFloat()).let(onChange) } }
                .pointerInput(range) {
                    detectHorizontalDragGestures { change, _ ->
                        valueAt(change.position.x, size.width.toFloat()).let(onChange)
                    }
                }
                .drawBehind {
                    val trackHeight = height.toPx() * 0.6f
                    val top = (size.height - trackHeight) / 2f
                    drawRect(Pixel.Panel, topLeft = Offset(0f, top), size = Size(size.width, trackHeight))
                    drawRect(Pixel.Border, topLeft = Offset(0f, top), size = Size(size.width * fraction, trackHeight))
                    // The legacy handle: a square with a hard shadow and a 1 dp outline.
                    val handle = minOf(18.dp.toPx(), size.height)
                    val x = (size.width * fraction - handle / 2f).coerceIn(0f, (size.width - handle).coerceAtLeast(0f))
                    val y = (size.height - handle) / 2f
                    val shadow = ShadowOffset.toPx()
                    drawRect(Pixel.Shadow, topLeft = Offset(x + shadow, y + shadow), size = Size(handle, handle))
                    drawRect(Pixel.Text, topLeft = Offset(x, y), size = Size(handle, handle))
                    drawRect(Pixel.Border, topLeft = Offset(x, y), size = Size(handle, handle), style = Stroke(1.dp.toPx()))
                },
        )
        Box(
            modifier = Modifier
                .width(56.dp)
                .height(height)
                .pixelPanel(Pixel.InputBg, Pixel.Border),
            contentAlignment = Alignment.Center,
        ) {
            Text(text = text, style = MaterialTheme.typography.titleSmall, color = Pixel.Text)
        }
        Text(
            text = name,
            style = MaterialTheme.typography.bodyMedium,
            color = Pixel.TextDim,
            modifier = Modifier.padding(end = 4.dp),
        )
    }
}

/** A number as the legacy sliders printed it (`1.00`, `0.80`, `1.35`), dot-separated everywhere. */
fun padNumber(value: Float, decimals: Int = 2): String = String.format(Locale.US, "%.${decimals}f", value)
