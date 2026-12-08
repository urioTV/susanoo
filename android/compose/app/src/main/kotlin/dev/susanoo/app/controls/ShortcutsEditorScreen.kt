package dev.susanoo.app.controls

import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.Button
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.error
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.dp

/**
 * The per-game keyboard shortcut editor, as a reusable Compose screen.
 *
 * It edits the draft held by [controller], which is bound to one game's
 * `shortcuts.json` (see [ShortcutsStore.inGameDataDir]). The Rust editor has the
 * same functions (`susanoo-ui/src/shortcuts.rs`): add a key from the list, a pad
 * button per row, Extra Keys on or off per row, remove, and restore defaults.
 *
 * The Extra Keys section shows the touch row as the bar will show it. Rows the
 * file holds but this version cannot show are kept and written back; the screen
 * says how many there are.
 */
@Composable
fun ShortcutsEditorScreen(
    controller: ShortcutsEditorController,
    modifier: Modifier = Modifier,
    onDone: (() -> Unit)? = null,
) {
    val state = controller.state
    val profile = state.profile
    var picker by remember { mutableStateOf<ShortcutPicker?>(null) }

    Column(
        modifier = modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Text("Keyboard shortcuts", style = MaterialTheme.typography.headlineSmall)
        Text(
            "Keys a pad does not send, for this game only. Each key can have one pad button, and can sit on the Extra Keys bar.",
            style = MaterialTheme.typography.bodyMedium,
        )

        ShortcutStatus(state.error, state.notice, state.dirty, state.writable)

        Text("Extra Keys bar", style = MaterialTheme.typography.labelLarge)
        val bar = profile.touchRows()
        if (bar.isEmpty()) {
            Text("Nothing on the bar.", style = MaterialTheme.typography.bodyMedium)
        } else {
            Row(
                Modifier.horizontalScroll(rememberScrollState()),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                for (shortcut in bar) {
                    Text(
                        text = shortcut.label,
                        style = MaterialTheme.typography.labelLarge,
                        modifier = Modifier
                            .defaultMinSize(minWidth = 48.dp, minHeight = 48.dp)
                            .background(MaterialTheme.colorScheme.surfaceVariant, RoundedCornerShape(8.dp))
                            .padding(horizontal = 12.dp, vertical = 14.dp)
                            .semantics { contentDescription = "Extra Keys: ${shortcut.label}" },
                    )
                }
            }
        }
        HorizontalDivider()

        profile.shortcuts.forEachIndexed { index, shortcut ->
            ShortcutRow(
                shortcut = shortcut,
                onKey = { picker = ShortcutPicker.ChangeKey(index) },
                onPadButton = { picker = ShortcutPicker.PadButton(index) },
                onTouch = { on -> controller.update { ShortcutsEditing.setTouch(it, index, on) } },
                onRemove = { controller.update { ShortcutsEditing.remove(it, index) } },
            )
            HorizontalDivider()
        }

        val full = profile.shortcuts.size >= MAX_SHORTCUTS
        OutlinedButton(
            onClick = { picker = ShortcutPicker.AddKey },
            enabled = !full,
            modifier = Modifier.defaultMinSize(minWidth = 48.dp, minHeight = 48.dp),
        ) {
            Text(if (full) "At most $MAX_SHORTCUTS keys" else "Add a key")
        }

        if (profile.kept.isNotEmpty()) {
            Text(
                "${profile.kept.size} row(s) from the file are kept as they are: this version does not show them.",
                style = MaterialTheme.typography.bodySmall,
            )
        }

        HorizontalDivider()
        Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            Button(
                onClick = { controller.save() },
                enabled = state.dirty && state.writable,
                modifier = Modifier.defaultMinSize(minWidth = 48.dp, minHeight = 48.dp),
            ) { Text("Save") }
            OutlinedButton(
                onClick = { controller.revert() },
                enabled = state.dirty,
                modifier = Modifier.defaultMinSize(minWidth = 48.dp, minHeight = 48.dp),
            ) { Text("Revert") }
            OutlinedButton(
                onClick = { controller.update { ShortcutsEditing.restoreDefaults(it) } },
                enabled = profile.shortcuts.isNotEmpty(),
                modifier = Modifier.defaultMinSize(minWidth = 48.dp, minHeight = 48.dp),
            ) { Text("Clear all") }
            if (onDone != null) {
                OutlinedButton(
                    onClick = onDone,
                    modifier = Modifier.defaultMinSize(minWidth = 48.dp, minHeight = 48.dp),
                ) { Text("Done") }
            }
        }
    }

    when (val open = picker) {
        null -> Unit
        ShortcutPicker.AddKey -> KeyChoiceDialog(
            title = "Add a key",
            onPick = { scancode ->
                controller.update { ShortcutsEditing.addKey(it, scancode) }
                picker = null
            },
            onDismiss = { picker = null },
        )
        is ShortcutPicker.ChangeKey -> KeyChoiceDialog(
            title = "Key for this row",
            onPick = { scancode ->
                controller.update { ShortcutsEditing.setKey(it, open.index, scancode) }
                picker = null
            },
            onDismiss = { picker = null },
        )
        is ShortcutPicker.PadButton -> PadButtonDialog(
            onPick = { button ->
                controller.update { ShortcutsEditing.setPadButton(it, open.index, button) }
                picker = null
            },
            onDismiss = { picker = null },
        )
    }
}

/** Which picker is open. */
private sealed class ShortcutPicker {
    data object AddKey : ShortcutPicker()
    data class ChangeKey(val index: Int) : ShortcutPicker()
    data class PadButton(val index: Int) : ShortcutPicker()
}

@Composable
private fun ShortcutRow(
    shortcut: Shortcut,
    onKey: () -> Unit,
    onPadButton: () -> Unit,
    onTouch: (Boolean) -> Unit,
    onRemove: () -> Unit,
) {
    val padText = shortcut.padButton?.let { buttonLabel(it) } ?: shortcut.rawPadButton ?: "None"
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            OutlinedButton(
                onClick = onKey,
                modifier = Modifier
                    .defaultMinSize(minWidth = 48.dp, minHeight = 48.dp)
                    .semantics { contentDescription = "Key ${shortcut.label}, change" },
            ) { Text("Key ${shortcut.label}") }
            OutlinedButton(
                onClick = onPadButton,
                modifier = Modifier
                    .defaultMinSize(minWidth = 48.dp, minHeight = 48.dp)
                    .semantics { contentDescription = "Pad button for ${shortcut.label}: $padText, change" },
            ) { Text("Pad: $padText") }
        }
        Row(
            Modifier
                .fillMaxWidth()
                .defaultMinSize(minHeight = 48.dp)
                .clickable(role = Role.Switch, onClick = { onTouch(!shortcut.touch) }),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text("On the Extra Keys bar", modifier = Modifier.weight(1f))
            Switch(checked = shortcut.touch, onCheckedChange = null)
        }
        TextButton(
            onClick = onRemove,
            modifier = Modifier.defaultMinSize(minWidth = 48.dp, minHeight = 48.dp),
        ) { Text("Remove ${shortcut.label}") }
    }
}

@Composable
private fun ShortcutStatus(error: String?, notice: String?, dirty: Boolean, writable: Boolean) {
    if (error != null) {
        Text(
            error,
            color = MaterialTheme.colorScheme.error,
            style = MaterialTheme.typography.bodyMedium,
            modifier = Modifier.semantics {
                liveRegion = LiveRegionMode.Assertive
                error(error)
            },
        )
    }
    if (notice != null) {
        Text(notice, style = MaterialTheme.typography.bodyMedium, modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite })
    }
    Text(
        when {
            !writable -> "Read-only: the shortcut file could not be read"
            dirty -> "Unsaved changes"
            else -> "Saved"
        },
        style = MaterialTheme.typography.bodySmall,
        modifier = Modifier.semantics { stateDescription = if (dirty) "unsaved" else "saved" },
    )
}

/** Lists the keys the editor offers, in its order, one tap each. */
@Composable
private fun KeyChoiceDialog(title: String, onPick: (Int) -> Unit, onDismiss: () -> Unit) {
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(title) },
        text = {
            Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState())) {
                for (choice in KEY_CHOICES) {
                    TextButton(
                        onClick = { onPick(choice.scancode) },
                        modifier = Modifier.fillMaxWidth().defaultMinSize(minHeight = 48.dp),
                    ) { Text(choice.label) }
                }
            }
        },
        confirmButton = {},
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}

/** Lists "no pad button" and the pad buttons a shortcut may take. */
@Composable
private fun PadButtonDialog(onPick: (Int?) -> Unit, onDismiss: () -> Unit) {
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Pad button") },
        text = {
            Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState())) {
                TextButton(
                    onClick = { onPick(null) },
                    modifier = Modifier.fillMaxWidth().defaultMinSize(minHeight = 48.dp),
                ) { Text("No pad button") }
                for (choice in BUTTON_CHOICES) {
                    TextButton(
                        onClick = { onPick(choice.button) },
                        modifier = Modifier.fillMaxWidth().defaultMinSize(minHeight = 48.dp),
                    ) { Text(choice.label) }
                }
            }
        },
        confirmButton = {},
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}
