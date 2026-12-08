package dev.susanoo.app.launcher

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.testTagsAsResourceId

/**
 * The launcher's root: the pixel theme, the three screens (library, folder
 * picker, settings) and the Back gesture. Back goes one screen up; from the
 * library it leaves the activity, as the system does.
 *
 * The background fills the whole window, under the system bars and the cutout,
 * as the old edge-to-edge launcher did; only the content is inset by
 * `safeDrawing`, in portrait and landscape alike.
 */
@Composable
fun LauncherApp(
    controller: LauncherController,
    onPlay: (String) -> Unit,
    onAllowAccess: () -> Unit,
) {
    LauncherTheme {
        BackHandler(enabled = controller.screen != LauncherScreen.LIBRARY) { controller.back() }
        Box(
            modifier = Modifier
                .fillMaxSize()
                .background(Pixel.Bg)
                .semantics { testTagsAsResourceId = true }
                .testTag(LauncherTags.ROOT),
        ) {
            Box(Modifier.fillMaxSize().windowInsetsPadding(WindowInsets.safeDrawing)) {
                when (controller.screen) {
                    LauncherScreen.LIBRARY -> LibraryScreen(controller, onPlay, onAllowAccess)
                    LauncherScreen.PICKER -> FolderPickerScreen(controller)
                    LauncherScreen.SETTINGS -> SettingsScreen(controller)
                    LauncherScreen.CONTROLS -> ControlsScreen(controller)
                }
            }
        }
    }
}
