package dev.susanoo.app.launcher

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.sin

/**
 * The launcher's own marks, drawn as filled polygons at hard pixel edges —
 * the same shapes `app.rs` paints at c68799d. No icon font and no image asset
 * is involved, so they scale with the card and never blur.
 */

/** Paints a solid play triangle inside a square of [dimension]. */
@Composable
fun PlayTriangle(modifier: Modifier = Modifier, dimension: Dp = 14.dp, colour: Color = Pixel.Text) {
    Canvas(modifier.size(dimension)) {
        drawPlay(this, size.width / 2f, size.height / 2f, size.height / 2f, colour)
    }
}

/** Paints a solid star of [radius] points; [inner] is the usual 0.42 waist. */
@Composable
fun StarIcon(modifier: Modifier = Modifier, dimension: Dp = 18.dp, colour: Color = Pixel.Accent) {
    Canvas(modifier.size(dimension)) {
        drawStar(this, size.width / 2f, size.height / 2f, size.minDimension / 2f, colour)
    }
}

/** Paints a solid arrow head pointing left or right. */
@Composable
fun Chevron(modifier: Modifier = Modifier, left: Boolean, dimension: Dp = 12.dp, colour: Color = Pixel.Text) {
    Canvas(modifier.size(dimension)) {
        val direction = if (left) -1f else 1f
        val half = size.width / 2f
        val path = Path().apply {
            moveTo(half + direction * half * 0.9f, half)
            lineTo(half - direction * half * 0.4f, half - half * 0.9f)
            lineTo(half - direction * half * 0.4f, half + half * 0.9f)
            close()
        }
        drawPath(path, colour)
    }
}

/** The app's brand mark: an accent square with a play triangle, 26 dp as on the old phone header. */
@Composable
fun LogoMark(modifier: Modifier = Modifier, dimension: Dp = 26.dp) {
    Box(modifier.size(dimension).pixelPanel(Pixel.Accent, Pixel.AccentHi)) {
        Canvas(Modifier.fillMaxSize()) {
            drawPlay(this, size.width / 2f, size.height / 2f, size.height * 0.30f, Pixel.AccentText)
        }
    }
}

/** The empty library's mark: a framed play triangle. */
@Composable
fun EmptyArt(modifier: Modifier = Modifier, dimension: Dp = 56.dp) {
    Box(modifier.size(dimension).pixelPanel(Pixel.Panel, Pixel.Border)) {
        Canvas(Modifier.fillMaxSize().padding(6.dp)) {
            drawPlay(this, size.width / 2f, size.height / 2f, size.height * 0.45f, Pixel.TextFaint)
        }
    }
}

private fun drawPlay(scope: DrawScope, cx: Float, cy: Float, halfHeight: Float, colour: Color) {
    val path = Path().apply {
        moveTo(cx - halfHeight * 0.5f, cy - halfHeight * 0.85f)
        lineTo(cx + halfHeight * 0.95f, cy)
        lineTo(cx - halfHeight * 0.5f, cy + halfHeight * 0.85f)
        close()
    }
    scope.drawPath(path, colour)
}

private fun drawStar(scope: DrawScope, cx: Float, cy: Float, radius: Float, colour: Color) {
    val path = Path()
    for (index in 0 until 10) {
        val angle = -PI / 2.0 + index * PI / 5.0
        val r = if (index % 2 == 0) radius else radius * 0.42f
        val x = cx + (cos(angle) * r).toFloat()
        val y = cy + (sin(angle) * r).toFloat()
        if (index == 0) path.moveTo(x, y) else path.lineTo(x, y)
    }
    path.close()
    scope.drawPath(path, colour)
}

/** A hard shadow under a cover's controls: a translucent black square. */
/** The shadow rectangle behind a card's own covering box. */
internal val ControlScrim = Color.Black.copy(alpha = 196f / 255f)

/** The star's background on a cover. */
internal val StarScrim = Color.Black.copy(alpha = 120f / 255f)
