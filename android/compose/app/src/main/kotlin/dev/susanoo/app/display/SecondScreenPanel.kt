package dev.susanoo.app.display

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.width
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import dev.susanoo.app.launcher.LauncherTheme
import dev.susanoo.app.launcher.Pixel
import dev.susanoo.app.launcher.PixelSeparator

/** Compose content the host supplies. */
typealias PanelContent = @Composable () -> Unit

/** The policy's current view and pad placement, without input state. */
data class PanelSnapshot(
    val view: PanelView = PanelView.OFF,
    val padOnSecondScreen: Boolean = false,
    val padOnMainScreen: Boolean = false,
    val padSwitchVisible: Boolean = false,
)

/** Pad placement and the switch offered in the running game's controls. */
data class PanelControls(
    val padOnSecondScreen: Boolean,
    val onTogglePad: () -> Unit,
    val padSwitchVisible: Boolean,
)

@Composable
fun SecondScreenPanel(
    snapshot: PanelSnapshot,
    background: PanelContent,
    controls: @Composable (PanelControls) -> Unit,
    onTogglePad: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val regions = PanelLayout.regions(snapshot.view, snapshot.padSwitchVisible)
    // Presentation has its own composition; it does not inherit the Activity's theme.
    LauncherTheme {
        Box(modifier.fillMaxSize().background(Pixel.Bg).testTag(PanelTags.ROOT)) {
            if (regions.background) {
                Box(Modifier.fillMaxSize().testTag(PanelTags.BACKGROUND)) { background() }
            }
            if (regions.controls) {
                controls(PanelControls(snapshot.padOnSecondScreen, onTogglePad, regions.padSwitch))
            }
        }
    }
}

/** The passive library/start-up picture: no widgets, gesture handlers or focus targets. */
@Composable
internal fun SecondScreenBackdrop() {
    BoxWithConstraints(
        Modifier.fillMaxSize().background(Brush.verticalGradient(listOf(Pixel.Bg, lerp(Pixel.Bg, Pixel.Shadow, 0.7f)))),
    ) {
        val rule = (maxWidth * 0.5f).coerceAtMost(420.dp)
        Text(
            "SUSANOO",
            modifier = Modifier.align(Alignment.Center).offset(y = (-23).dp),
            style = MaterialTheme.typography.headlineLarge,
            color = Pixel.TextFaint,
        )
        PixelSeparator(Modifier.align(Alignment.Center).offset(y = 4.dp).width(rule))
    }
}

object PanelTags {
    const val ROOT = "panel-root"
    const val BACKGROUND = "panel-background"
    const val PAD_SWITCH = "panel-pad-switch"
    const val PAUSE = "panel-pause"
    const val SHOW_PAD = "panel-show-pad"
    const val EXTRA_KEYS = "panel-extra-keys"
    fun key(code: Int): String = "panel-key-$code"
    fun shortcut(code: Int): String = "panel-shortcut-$code"
}
