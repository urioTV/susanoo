package dev.susanoo.app.launcher

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.susanoo.app.controls.PadSettingsSection
import dev.susanoo.app.data.DisplayMode
import dev.susanoo.app.data.LaunchSettings
import java.io.File

/** The side margin the old settings screen used on every width. */
private val SettingsMargin = 14.dp

/**
 * Settings: the engine's launch options and the scan. Every value is saved as
 * it changes, through the repository, which keeps the keys it does not know.
 *
 * The screen is the old phone settings screen: a sticky SETTINGS header with
 * CLOSE, a scrolling body of uppercase section labels, whole-row tick boxes
 * and 48 dp steppers.
 *
 * A settings file that is damaged or from a newer Susanoo is shown with its
 * reason and every control is disabled: changes would overwrite it, and the
 * repository refuses to.
 */
@Composable
fun SettingsScreen(controller: LauncherController) {
    val settings = controller.effectiveSettings
    val launch: LaunchSettings = settings.launch
    val locked = controller.settingsError != null
    val pickerStart = FolderBrowser.startDirectory(File("/storage"))
    var soundfont by remember(launch.soundfont) { mutableStateOf(launch.soundfont.orEmpty()) }

    // The inline gamepad section reads the same editor the EDIT PAD route uses.
    LaunchedEffect(Unit) { controller.ensureSettingsPadEditor() }

    // What an empty SoundFont field means: the bank packed into Susanoo, or silence.
    val context = LocalContext.current
    val soundfontHint = remember(context) {
        runCatching {
            context.assets.open("soundfonts/GeneralUser-GS.sf2").close()
        }.fold(
            onSuccess = { "bundled: GeneralUser-GS.sf2" },
            onFailure = { "none: MIDI stays silent" },
        )
    }

    Column(Modifier.fillMaxSize().testTag(LauncherTags.SETTINGS_SCREEN)) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            modifier = Modifier.fillMaxWidth().height(LargeTouch).padding(horizontal = SettingsMargin),
        ) {
            Text(
                "SETTINGS",
                style = MaterialTheme.typography.titleLarge,
                color = Pixel.Text,
                modifier = Modifier.weight(1f),
            )
            PixelButton(
                label = "CLOSE",
                tag = LauncherTags.SETTINGS_BACK,
                onClick = controller::back,
                primary = true,
                shadow = true,
                height = Touch,
            )
        }
        PixelSeparator()

        LazyColumn(
            contentPadding = PaddingValues(start = SettingsMargin, end = SettingsMargin, top = 2.dp, bottom = 24.dp),
            modifier = Modifier.fillMaxSize(),
        ) {
                controller.settingsError?.let { reason ->
                    item {
                        ErrorPanel(
                            title = "Settings not saved",
                            message = "$reason. The values below are defaults; changes are refused so the file is not overwritten.",
                            tag = LauncherTags.SETTINGS_ERROR,
                            modifier = Modifier.padding(vertical = 8.dp),
                        )
                    }
                }

                item { SectionLabel("Engine") }
                item {
                    Text(
                        "Built into Susanoo.",
                        style = MaterialTheme.typography.bodySmall,
                        color = Pixel.TextDim,
                    )
                }

                item { SectionLabel("Launching") }
                item {
                    PixelToggleRow(
                        title = "Debug mode",
                        hint = "Verbose engine log.",
                        checked = launch.debug,
                        enabled = !locked,
                        tag = LauncherTags.SETTING_DEBUG,
                    ) { value -> controller.updateLaunch { it.copy(debug = value) } }
                }
                item {
                    PixelToggleRow(
                        title = "FPS counter",
                        hint = "Show the frame rate in the game window.",
                        checked = launch.displayFps,
                        enabled = !locked,
                        tag = LauncherTags.SETTING_FPS,
                    ) { value -> controller.updateLaunch { it.copy(displayFps = value) } }
                }
                item {
                    PixelToggleRow(
                        title = "VSync",
                        hint = "Sync to the display refresh rate.",
                        checked = launch.vsync,
                        enabled = !locked,
                        tag = LauncherTags.SETTING_VSYNC,
                    ) { value -> controller.updateLaunch { it.copy(vsync = value) } }
                }

                item { SectionLabel("Graphics") }
                item {
                    PixelToggleRow(
                        title = "Keep aspect ratio",
                        hint = "Letterbox instead of stretching the picture.",
                        checked = launch.fixedAspectRatio,
                        enabled = !locked,
                        tag = LauncherTags.SETTING_ASPECT,
                    ) { value -> controller.updateLaunch { it.copy(fixedAspectRatio = value) } }
                }
                item {
                    PixelToggleRow(
                        title = "Pixel-perfect scaling",
                        hint = "Whole-number scaling: square pixels, no shimmer. Needs a window several times the game size.",
                        checked = launch.pixelPerfect,
                        enabled = !locked,
                        tag = LauncherTags.SETTING_PIXEL_PERFECT,
                    ) { value -> controller.updateLaunch { it.copy(pixelPerfect = value) } }
                }
                item {
                    PixelToggleRow(
                        title = "Smooth scaling",
                        hint = "Blur the upscale instead of keeping hard pixel edges.",
                        checked = launch.smoothScaling,
                        enabled = !locked,
                        tag = LauncherTags.SETTING_SMOOTH,
                    ) { value -> controller.updateLaunch { it.copy(smoothScaling = value) } }
                }
                item {
                    PixelToggleRow(
                        title = "Ambilight in the bars",
                        hint = "Fill the letterbox and pillarbox bars with a soft glow in the game's own colours. Off keeps them black.",
                        checked = launch.ambilight,
                        enabled = !locked,
                        tag = LauncherTags.SETTING_AMBILIGHT,
                    ) { value -> controller.updateLaunch { it.copy(ambilight = value) } }
                }

                item { SectionLabel("Audio") }
                item {
                    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        PixelSlider(
                            name = "music",
                            value = launch.musicVolume,
                            range = 0..100,
                            tag = LauncherTags.SETTING_MUSIC,
                            enabled = !locked,
                            onChange = controller::setMusicVolume,
                        )
                        PixelSlider(
                            name = "effects",
                            value = launch.effectsVolume,
                            range = 0..100,
                            tag = LauncherTags.SETTING_EFFECTS,
                            enabled = !locked,
                            onChange = controller::setEffectsVolume,
                        )
                    }
                }
                item {
                    Column(Modifier.padding(top = 8.dp)) {
                        Text(
                            "SOUNDFONT (.sf2) FOR MIDI MUSIC",
                            style = MaterialTheme.typography.labelLarge,
                            color = Pixel.TextFaint,
                            modifier = Modifier.padding(bottom = 4.dp),
                        )
                        PixelTextField(
                            value = soundfont,
                            onValueChange = {
                                soundfont = it
                                controller.setSoundfont(it.trim().ifEmpty { null })
                            },
                            tag = LauncherTags.SETTING_SOUNDFONT,
                            placeholder = soundfontHint,
                            enabled = !locked,
                            height = Touch,
                            imeAction = ImeAction.Done,
                            onImeAction = { controller.setSoundfont(soundfont.trim().ifEmpty { null }) },
                            modifier = Modifier.fillMaxWidth(),
                        )
                    }
                }

                item { SectionLabel("Second screen") }
                item {
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.fillMaxWidth()) {
                        val mode = settings.displayMode
                        PixelChip(
                            label = "Auto",
                            tag = LauncherTags.SETTING_DISPLAY_AUTO,
                            selected = mode == DisplayMode.AUTO,
                            onClick = { controller.setDisplayMode(DisplayMode.AUTO) },
                            enabled = !locked,
                            modifier = Modifier.weight(1f),
                        )
                        PixelChip(
                            label = "Single",
                            tag = LauncherTags.SETTING_DISPLAY_SINGLE,
                            selected = mode == DisplayMode.SINGLE,
                            onClick = { controller.setDisplayMode(DisplayMode.SINGLE) },
                            enabled = !locked,
                            modifier = Modifier.weight(1f),
                        )
                    }
                    Text(
                        if (settings.displayMode == DisplayMode.AUTO) {
                            "Use the device's second screen: a background in the library, the controls in a game."
                        } else {
                            "One screen only; the second panel is left alone."
                        },
                        style = MaterialTheme.typography.bodySmall,
                        color = Pixel.TextFaint,
                        modifier = Modifier.padding(top = 4.dp),
                    )
                }

                item { SectionLabel("Window") }
                item {
                    PixelToggleRow(
                        title = "Fullscreen",
                        hint = "Start games fullscreen.",
                        checked = launch.fullscreen,
                        enabled = !locked,
                        tag = LauncherTags.SETTING_FULLSCREEN,
                    ) { value -> controller.updateLaunch { it.copy(fullscreen = value) } }
                }

                item { SectionLabel("Scanning") }
                item {
                    PixelSlider(
                        name = "depth",
                        value = settings.scanDepth,
                        range = SCAN_DEPTH_RANGE,
                        tag = LauncherTags.SETTING_DEPTH,
                        enabled = !locked,
                        onChange = controller::setScanDepth,
                    )
                }

                item { SectionLabel("Extra folders") }
                if (settings.scanRoots.isEmpty()) {
                    item {
                        Text(
                            "None. Games are found in the usual folders.",
                            style = MaterialTheme.typography.bodySmall,
                            color = Pixel.TextFaint,
                        )
                    }
                }
                items(settings.scanRoots, key = { it }) { root ->
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(vertical = 4.dp)
                            .testTag(LauncherTags.ROOT_PREFIX + root),
                    ) {
                        Text(
                            root,
                            style = MaterialTheme.typography.bodySmall,
                            color = Pixel.TextDim,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f),
                        )
                        PixelButton(
                            label = "X",
                            tag = LauncherTags.ROOT_REMOVE_PREFIX + root,
                            onClick = { controller.removeScanRoot(root) },
                            contentDescription = "Remove $root",
                            enabled = !locked,
                            shadow = true,
                            minWidth = Touch,
                            height = Touch,
                        )
                    }
                }
                item {
                    PixelButton(
                        label = "ADD FOLDER",
                        tag = LauncherTags.SETTINGS_ADD_FOLDER,
                        onClick = { controller.openPicker(LauncherScreen.SETTINGS, pickerStart) },
                        enabled = !locked,
                        shadow = true,
                        modifier = Modifier.padding(top = 8.dp),
                    )
                }
                item { SectionLabel("On-screen gamepad") }
                item {
                    val editor = controller.settingsPadEditor
                    if (editor == null) {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            modifier = Modifier.fillMaxWidth().padding(vertical = 8.dp),
                        ) {
                            PixelSpinner(dimension = 16.dp)
                            Text(
                                "Loading on-screen controls",
                                style = MaterialTheme.typography.bodySmall,
                                color = Pixel.TextFaint,
                                modifier = Modifier.padding(start = 8.dp),
                            )
                        }
                    } else {
                        Column {
                            editor.state.error?.let { reason ->
                                Text(
                                    reason,
                                    style = MaterialTheme.typography.bodySmall,
                                    color = Pixel.Danger,
                                    modifier = Modifier.padding(bottom = 6.dp),
                                )
                            }
                            // The section is inert vertically: Settings' own list scrolls.
                            PadSettingsSection(
                                controller = editor,
                                onEditLayout = controller::openControls,
                                modifier = Modifier.padding(top = 2.dp),
                            )
                        }
                    }
                }

            }
        }
    }
