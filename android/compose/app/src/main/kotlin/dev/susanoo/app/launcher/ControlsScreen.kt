package dev.susanoo.app.launcher

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import dev.susanoo.app.controls.ControlsSettingsScreen

/**
 * The on-screen pad editor route. The editor owns its legacy `EDIT PAD` header
 * and DONE button (06/14 in the reference); the launcher adds no second header
 * above it. System Back and the editor's DONE both go through
 * [LauncherController.back], which keeps an unsaved draft.
 */
@Composable
fun ControlsScreen(controller: LauncherController) {
    val editor = controller.padEditor
    if (editor == null) {
        // The file is read off the UI thread; until then there is nothing to edit.
        Column(
            Modifier.fillMaxSize().testTag(LauncherTags.CONTROLS_LOADING),
            verticalArrangement = Arrangement.Center,
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            PixelSpinner()
            Text(
                "Loading on-screen controls",
                style = MaterialTheme.typography.bodyMedium,
                color = Pixel.TextDim,
                modifier = Modifier.padding(top = 12.dp),
            )
        }
    } else {
        ControlsSettingsScreen(
            controller = editor,
            modifier = Modifier.fillMaxSize().testTag(LauncherTags.CONTROLS_SCREEN),
            onDone = controller::back,
        )
    }
}
