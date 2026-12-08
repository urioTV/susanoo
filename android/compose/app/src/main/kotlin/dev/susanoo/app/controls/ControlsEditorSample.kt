package dev.susanoo.app.controls

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.susanoo.app.data.SusanooPaths
import java.io.File

/**
 * How a host wires the controls editor: the pad settings from the app's data
 * directory, the shortcuts of one game from that game's own data directory (the
 * one the Rust side computes; this code never writes into the game folder).
 *
 * The two screens are full-height and scroll themselves, so the sample shows one
 * at a time, switched by two chips. A host usually opens them as two routes.
 *
 * ```
 * ControlsEditorSample(filesDir = context.filesDir, gameDataDir = gameDataDir, onDone = { close() })
 * ```
 *
 * Controllers are created once per composition: leaving and re-entering the
 * screen reloads the files.
 */
@Composable
fun ControlsEditorSample(
    filesDir: File,
    gameDataDir: File,
    modifier: Modifier = Modifier,
    onDone: (() -> Unit)? = null,
) {
    val pad = remember(filesDir) {
        PadEditorController.open(PadPresetsStore(SusanooPaths(filesDir).padPresetsFile))
    }
    val shortcuts = remember(gameDataDir) {
        ShortcutsEditorController.open(ShortcutsStore.inGameDataDir(gameDataDir))
    }
    var showShortcuts by remember { mutableStateOf(false) }
    Column(modifier.fillMaxSize()) {
        Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp)) {
            FilterChip(
                selected = !showShortcuts,
                onClick = { showShortcuts = false },
                label = { Text("Pad") },
                modifier = Modifier.defaultMinSize(minHeight = 48.dp),
            )
            FilterChip(
                selected = showShortcuts,
                onClick = { showShortcuts = true },
                label = { Text("Shortcuts") },
                modifier = Modifier.defaultMinSize(minHeight = 48.dp).padding(start = 8.dp),
            )
        }
        if (showShortcuts) {
            ShortcutsEditorScreen(controller = shortcuts, onDone = onDone)
        } else {
            ControlsSettingsScreen(controller = pad, onDone = onDone)
        }
    }
}
