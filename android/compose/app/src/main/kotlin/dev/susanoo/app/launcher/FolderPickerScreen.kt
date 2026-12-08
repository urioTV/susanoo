package dev.susanoo.app.launcher

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp

/**
 * Chooses a folder to scan as an extra root, in the old picker's full-screen
 * presentation: a title with a close control, UP and REFRESH beside the path,
 * `[D] name` rows and SELECT THIS FOLDER / CANCEL at the bottom.
 *
 * It only reads: the folder is added to the settings, never written into, and
 * an unreadable folder cannot be selected (the error says why, UP returns to a
 * readable one).
 */
@Composable
fun FolderPickerScreen(controller: LauncherController) {
    val state = controller.picker
    val listing = state?.listing
    val readable = listing != null && listing.error == null
    val busy = state?.loading == true

    Column(Modifier.fillMaxSize().testTag(LauncherTags.PICKER_SCREEN)) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            modifier = Modifier.fillMaxWidth().height(LargeTouch).padding(start = 14.dp, end = 10.dp),
        ) {
            Text(
                "ADD FOLDER",
                style = MaterialTheme.typography.titleLarge,
                color = Pixel.Text,
                modifier = Modifier.weight(1f),
            )
            PixelButton(
                label = "X",
                tag = LauncherTags.PICKER_CLOSE,
                onClick = controller::back,
                contentDescription = "Close the folder picker",
                shadow = true,
                minWidth = Touch,
                height = Touch,
            )
        }
        PixelSeparator()

        Row(
            verticalAlignment = Alignment.CenterVertically,
            modifier = Modifier.fillMaxWidth().padding(start = 14.dp, end = 14.dp, top = 8.dp),
        ) {
            PixelButton(
                label = "UP",
                tag = LauncherTags.PICKER_UP,
                onClick = controller::pickerUp,
                enabled = !busy && listing?.parent != null,
                shadow = true,
                minWidth = 76.dp,
                height = Touch,
            )
            Spacer(Modifier.width(8.dp))
            PixelButton(
                label = "REFRESH",
                tag = LauncherTags.PICKER_REFRESH,
                onClick = controller::pickerRefresh,
                enabled = !busy,
                shadow = true,
                minWidth = 96.dp,
                height = Touch,
            )
            Spacer(Modifier.width(10.dp))
            Text(
                text = listing?.dir?.path ?: "Opening folder",
                style = MaterialTheme.typography.bodySmall,
                color = Pixel.TextDim,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f).testTag(LauncherTags.PICKER_PATH),
            )
        }
        Spacer(Modifier.height(8.dp))
        PixelSeparator()

        if (busy) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                modifier = Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 8.dp),
            ) {
                PixelSpinner(dimension = 16.dp)
                Spacer(Modifier.width(8.dp))
                Text(
                    "Reading the folder...",
                    style = MaterialTheme.typography.bodySmall,
                    color = Pixel.TextFaint,
                )
            }
        }

        listing?.error?.let { reason ->
            ErrorPanel(
                title = "Cannot read this folder",
                message = reason,
                tag = LauncherTags.PICKER_ERROR,
                footnote = "Use UP to open a folder Susanoo can read; this one cannot be added.",
                modifier = Modifier.padding(horizontal = 14.dp, vertical = 8.dp),
            )
        }

        LazyColumn(
            modifier = Modifier.weight(1f).fillMaxWidth().testTag(LauncherTags.PICKER_LIST),
            contentPadding = androidx.compose.foundation.layout.PaddingValues(vertical = 4.dp),
        ) {
            items(listing?.folders.orEmpty(), key = { it }) { name ->
                PickerRow(
                    name = name,
                    enabled = !busy,
                    onClick = { controller.pickerEnter(name) },
                )
            }
            if (readable && listing?.folders.isNullOrEmpty()) {
                item {
                    Text(
                        "No subfolders here. SELECT THIS FOLDER scans it, or UP goes back.",
                        style = MaterialTheme.typography.bodySmall,
                        color = Pixel.TextFaint,
                        modifier = Modifier.padding(14.dp),
                    )
                }
            }
        }

        PixelSeparator()
        Row(
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            modifier = Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 8.dp),
        ) {
            PixelButton(
                label = "SELECT THIS FOLDER",
                tag = LauncherTags.PICKER_SELECT,
                onClick = controller::pickerSelect,
                enabled = !busy && readable,
                primary = true,
                shadow = true,
                modifier = Modifier.weight(2f),
            )
            PixelButton(
                label = "CANCEL",
                tag = LauncherTags.PICKER_CANCEL,
                onClick = controller::back,
                shadow = true,
                modifier = Modifier.weight(1f),
            )
        }
    }
}

/** One `[D] name` folder row: a 52 dp target that fills with the raised panel when pressed. */
@Composable
private fun PickerRow(name: String, enabled: Boolean, onClick: () -> Unit) {
    val source = remember { MutableInteractionSource() }
    val pressed by source.collectIsPressedAsState()
    Row(
        verticalAlignment = Alignment.CenterVertically,
        modifier = Modifier
            .fillMaxWidth()
            .height(52.dp)
            .background(if (pressed && enabled) Pixel.PanelHi else Pixel.Bg)
            .clickable(
                enabled = enabled,
                interactionSource = source,
                indication = null,
                onClick = onClick,
            )
            .testTag(LauncherTags.PICKER_FOLDER_PREFIX + name)
            .padding(horizontal = 14.dp),
    ) {
        Text(
            "[D] $name",
            style = MaterialTheme.typography.bodyMedium,
            color = if (enabled) Pixel.Text else Pixel.TextFaint,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f),
        )
    }
}
