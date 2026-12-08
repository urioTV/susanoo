package dev.susanoo.app.launcher

import androidx.compose.foundation.focusable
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
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.setProgress
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.dp
import kotlin.math.roundToInt

/**
 * The legacy integer slider: a 100 dp [Pixel.Panel] track, an 18 dp outlined
 * handle, a 44 dp bordered value box and the setting's name after it — the
 * `egui::Slider` the old Settings used for music, effects and scan depth.
 *
 * Input is touch (tap and horizontal drag), the D-pad or arrow keys when the
 * slider has focus, and TalkBack's set-progress plus explicit Increase and
 * Decrease actions, so replacing the steppers does not remove an accessible
 * way to change the value. The 48 dp row is the touch target; the visible
 * track stays the legacy 100 dp wide.
 */
@Composable
fun PixelSlider(
    name: String,
    value: Int,
    range: IntRange,
    tag: String,
    onChange: (Int) -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    step: Int = 1,
) {
    val span = (range.last - range.first).coerceAtLeast(1)
    val fraction = ((value - range.first).toFloat() / span).coerceIn(0f, 1f)
    var focused by remember { mutableStateOf(false) }

    fun set(target: Int) {
        if (enabled) onChange(target.coerceIn(range.first, range.last))
    }

    Row(
        modifier = modifier.fillMaxWidth().height(Touch),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Box(
            modifier = Modifier
                .width(100.dp)
                .height(Touch)
                .testTag(tag)
                .onFocusChanged { focused = it.isFocused }
                .pixelFocusOutline(focused)
                .semantics {
                    contentDescription = name
                    stateDescription = value.toString()
                    progressBarRangeInfo = ProgressBarRangeInfo(value.toFloat(), range.first.toFloat()..range.last.toFloat())
                    if (enabled) {
                        setProgress { target -> onChange(target.roundToInt().coerceIn(range.first, range.last)); true }
                        customActions = listOf(
                            CustomAccessibilityAction("Decrease $name") {
                                set(value - step)
                                true
                            },
                            CustomAccessibilityAction("Increase $name") {
                                set(value + step)
                                true
                            },
                        )
                    }
                }
                .onKeyEvent { event ->
                    if (!enabled || event.type != KeyEventType.KeyDown) return@onKeyEvent false
                    when (event.key) {
                        Key.DirectionLeft, Key.DirectionDown -> {
                            set(value - step)
                            true
                        }
                        Key.DirectionRight, Key.DirectionUp -> {
                            set(value + step)
                            true
                        }
                        else -> false
                    }
                }
                .focusable(enabled)
                .pointerInput(enabled, range) {
                    if (!enabled) return@pointerInput
                    detectTapGestures { position ->
                        set(SliderMath.valueAt(position.x, size.width.toFloat(), range, step))
                    }
                }
                .pointerInput(enabled, range) {
                    if (!enabled) return@pointerInput
                    detectHorizontalDragGestures { change, _ ->
                        set(SliderMath.valueAt(change.position.x, size.width.toFloat(), range, step))
                    }
                }
                .drawBehind {
                    val track = 8.dp.toPx()
                    val top = (size.height - track) / 2f
                    drawRect(
                        color = if (enabled) Pixel.Panel else Pixel.InputBg,
                        topLeft = Offset(0f, top),
                        size = Size(size.width, track),
                    )

                    val handle = 18.dp.toPx()
                    val x = (size.width * fraction - handle / 2f)
                        .coerceIn(0f, (size.width - handle).coerceAtLeast(0f))
                    val y = (size.height - handle) / 2f
                    drawRect(
                        color = Pixel.Panel,
                        topLeft = Offset(x, y),
                        size = Size(handle, handle),
                    )
                    drawRect(
                        color = if (enabled) Pixel.Text else Pixel.TextFaint,
                        topLeft = Offset(x, y),
                        size = Size(handle, handle),
                        style = Stroke(1.dp.toPx()),
                    )
                },
        )
        Box(
            modifier = Modifier
                .width(44.dp)
                .height(30.dp)
                .pixelPanel(Pixel.Panel, Pixel.Border),
            contentAlignment = Alignment.Center,
        ) {
            Text(
                value.toString(),
                style = MaterialTheme.typography.bodyMedium,
                color = if (enabled) Pixel.Text else Pixel.TextFaint,
                maxLines = 1,
            )
        }
        Text(
            name,
            style = MaterialTheme.typography.bodyMedium,
            color = if (enabled) Pixel.Text else Pixel.TextFaint,
            maxLines = 1,
            modifier = Modifier.padding(end = 4.dp),
        )
    }
}

/** The slider's arithmetic, pure so the touch mapping can be unit tested. */
object SliderMath {
    /** The value a touch at [x] in a track [width] dp wide selects, snapped to [step]. */
    fun valueAt(x: Float, width: Float, range: IntRange, step: Int = 1): Int {
        val fraction = (x / width.coerceAtLeast(1f)).coerceIn(0f, 1f)
        val raw = range.first + fraction * (range.last - range.first)
        val snapped = ((raw / step).roundToInt() * step)
        return snapped.coerceIn(range.first, range.last)
    }

    /** Where [value] sits on the track, from 0 at [range]'s first to 1 at its last. */
    fun fraction(value: Int, range: IntRange): Float {
        val span = (range.last - range.first).coerceAtLeast(1)
        return ((value - range.first).toFloat() / span).coerceIn(0f, 1f)
    }
}
