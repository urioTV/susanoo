# On-screen controls (`dev.susanoo.app.controls`)

The player's on-screen pad and per-game shortcuts, in Kotlin with Compose. It
ports the behaviour of `susanoo_core::gamepad`, `pad_state`, `pad_visibility`,
`pad_presets` and `shortcuts`, and reads and writes the same v1 files as the
Rust app. Compose draws the pad and collects the pointers; the pure classes
decide what each touch means, and every key leaves through a callback.

Status: JVM-tested (see `android/compose/README.md`). **Not verified on a device
or an emulator, and no UI has been looked at.** The game host that forwards the
events to the engine is not wired yet.

## Layers

| File | What it is | Rust original |
|---|---|---|
| `PadKeys.kt` | `PadKey`, `PadAction`, key names, labels, `AndroidKeyCode` | `gamepad.rs` (`PadKey`, `PadAction`, `key_label`) |
| `PadLayout.kt` | `FreePad`, `FreeControl`, the built-in layouts, hit tests, directions | `gamepad.rs` (`FreePad`, `direction_at_held`, …) |
| `PadState.kt` | multi-touch state machine: `PadEvent`s out | `pad_state.rs` |
| `PadVisibility.kt` | show/hide rule, `PhysicalPadMonitor` (edge detection) | `pad_visibility.rs`, `pad_source.rs` (edges) |
| `PadPresets.kt` | `PadPresets` (immutable), `PadPresetsStore` (v1 file) | `pad_presets.rs` |
| `Shortcuts.kt` | `ShortcutProfile` (immutable), `ShortcutsStore` (v1 file) | `shortcuts.rs` (core) |
| `ControlsSession.kt` | one running game's controls: every input in, `ControlsEvent`s out | `shortcuts.rs`, `key_latch.rs` (app), `pad_source.rs` |
| `OnScreenControls.kt` | Compose: the pad, the Extra Keys bar, pointers, lifecycle, semantics | `overlay.rs`, `dual_screen.rs` |
| `PadRender.kt` | drawing geometry: the inset outline, the rounded cross, chevrons, grid, stick | `susanoo-ui/src/gamepad.rs` |
| `PadShapes.kt` | the pad's two shapes (a D-pad box, a control circle) shared by the game and the editor | `gamepad.rs` (draw) |
| `PadPreviewGeometry.kt` | the editor preview: a miniature of a virtual 415x923 dp phone | `app.rs` (`pad_preview`) |
| `PadEditorWidgets.kt` | the legacy slider (track, square handle, value box, name) | egui `Slider` + `theme.rs` |
| `PadTags.kt` | the pad's and the editor's stable test tags | — |
| `PadSnap.kt` | snapping to guides and the grid, overlap rules for the editor | `pad_snap.rs` |
| `PadEditor.kt` | the editor's state and transitions (slots, settings, layout edits, undo) | `susanoo-ui/src/app.rs` (`pad_controls`, `add_control`, `undo_pad`) |
| `ShortcutsEditor.kt` | the shortcut editor's state and transitions | `susanoo-ui/src/shortcuts.rs` |
| `EditorControllers.kt` | `PadEditorController`, `ShortcutsEditorController`: hold the state, save, surface failures | — |
| `ControlsSettingsScreen.kt` | Compose: the settings and layout editor, `PadPreview` | `app.rs` (`pad_controls`) |
| `ShortcutsEditorScreen.kt` | Compose: the per-game shortcut editor with the Extra Keys section | `shortcuts.rs` |
| `ControlsEditorSample.kt` | wiring example: both editors for one app and one game | — |

## Host API

```kotlin
val presets = PadPresetsStore(paths.padPresetsFile).load()        // throws StoreException
val profile = ShortcutsStore.inGameDataDir(gameDataDir).load()   // gameDataDir: caller's
val session = ControlsSession(presets, profile)                   // one per running game

// Compose (UI thread):
OnScreenControls(session, onEvents = { events -> /* forward to the engine */ })
ExtraKeysBar(session, onEvents = { events -> /* forward */ })

// Physical pad, from the host's key and motion handlers (the host decides
// which device is a pad; a keyboard's arrows are not):
session.physicalButton(deviceId, keyCode, down)
session.physicalAxis(deviceId, x, y)
session.padDeviceAdded(deviceId) / session.padDeviceRemoved(deviceId)
if (session.ownsButton(keyCode)) { /* do not send the button's own action */ }

// Lifecycle: call on pause, stop and focus loss; once per new game:
session.releaseAll()
session.startGame()
```

`ControlsEvent` has three cases:

- `Pad(PadEvent)`: `Down`/`Up` of an **Android key code** (`PadKey.Key`) or of a
  launcher action (`PadKey.Action`, wire codes `-1001`, `-1002`, `-1003`,
  `-1007`), and `Analog(x, y)` in `-1000..1000`.
- `Shortcut(scancode, down)`: a **USB HID usage id**, the engine's own
  numbering, passed on unchanged.
- `Haptic`: a touch made a new key down and haptics are on. Compose plays it;
  `OnScreenControls` never passes it to the host.

## Rules

- **Multi-touch.** Each finger is a pointer id. A key goes down with its first
  finger and up with its last. A direction slides with the finger and does not
  release. A second finger on a held direction keeps it when the first lifts.
- **Surface.** The pad's `x`/`y` are fractions of the whole gameplay surface
  (the window's safe area in dp), as the presets were authored and as the old
  build measured them. A pad measured on a smaller box (the strip below the
  picture in portrait) keeps its diameters but compresses the distances, and the
  portrait cluster overlaps: `engine/GameControlsLayout.kt` keeps the whole area.
- **Fitting.** Positions are the layout's own and are never changed. When a
  layout does not fit its surface (small window, second screen, a stored layout
  authored on a bigger screen), every item is drawn *uniformly smaller* by the
  smallest factor that keeps all drawn circles apart (`FreePad.fitFactor`,
  `PadGeometry.drawnScale`, computed at 100 % so it never caps the scale
  slider). A stored layout is never rewritten or migrated; the editor keeps
  working on the authored sizes and Reset brings the built-in one back.
- **Drawing.** The `transparent` style, as the pre-Compose renderer drew it
  (`susanoo-ui/src/gamepad.rs`): the outline inset by `max(4 % of the diameter,
  0.75 x stroke)` at `0.75 dp` (`0.9 dp` pressed, never under a pixel), a label of
  `min(30 % of the diameter, diameter / (0.55 x length))` never under 8 dp, and a
  rounded-cross D-pad with outlined chevrons (grid cells and the stick as
  `PadRender.kt` draws them). Labels use the app's font, Terminus
  (`launcher/PixelTheme.kt`), as the legacy pad did.
- **Direction nodes.** Each D-pad direction is also a semantic node
  (`game-controls-dpad-up`, `-down`, `-left`, `-right`) whose bounds are the
  stable square that states it truthfully: a quarter-diameter square centred half
  a radius out along the direction's axis, so its centre resolves to exactly that
  direction and the four never overlap. They take no pointer input of their own
  (a finger still goes through the pad layer), and the parent node keeps the
  `Directional pad, <style>` description the harness waits for.
- **SHOW PAD** keeps `SHOW_PAD_INSET_DP` (24 dp) from the bottom-right corner of
  the safe area: a touch margin expressed in dp, so it is `24 x density` pixels
  on every screen.
- **Inert under the pause overlay.** The pad can be drawn *inert*
  (`OnScreenControls(inert = …)`, `GameControlsOverlay(inert = …)`): the pause
  host keeps it on screen, at `padDrawnOpacity` (the player's opacity x
  `INERT_OPACITY`), and it claims no touch (`padClaimsTouch`) and is hidden from
  accessibility. The legacy captures show the pad dimmed under the pause window;
  a screen reader must not reach controls that cannot be pressed, and a test must
  not take the inactive nodes for the live ones. The paused app's
  `game-controls-*` nodes disappearing from a dump is the modal pause window, not
  something to fix by unhiding them.
- **Hit testing.** A drawn circle wins over a grown touch zone of a neighbour;
  touch zones are at least 48 dp where there is room. Hysteresis: a held
  pointer leaves its zone at 1.35 times the entry radius. The D-pad's zone may
  surround a button, never beat it. Only a touch no sibling (the Extra Keys bar)
  already took is claimed.
- **Release.** `releaseAll()` lifts every pad key, the stick, and every shortcut
  key. The Compose layer calls it on pause, stop and leaving the composition;
  a cancelled pointer lifts its own fingers. A disconnect lifts what that pad
  held.
- **Hide.** A *new* use of a physical pad hides the on-screen pad, if
  `hideOnPhysicalPad` is on: a mapped button not already held on that device,
  the D-pad, or the stick crossing its 0x4000 dead zone. A repeat, a held button,
  a stick that is still pushed and drift inside the dead zone are not uses; a
  hot-plug is not a use. `showPad()` brings it back, and the next new use hides
  it again.
- **Show after disconnect (Kotlin-only).** When the last physical pad
  disconnects and `hideOnPhysicalPad` is on, the pad comes back.
- **Shortcuts.** A pad button that a shortcut holds sends the shortcut's key
  instead of its own action (`ownsButton`). The same key from the Extra Keys bar
  and from a pad button is one press: it goes down with its first holder and up
  with its last. A release lifts the key that button pressed, even if the
  profile changed meanwhile.
- **Haptics.** One tap per touch event that made a new key down, if `haptics`
  is on. The device's own setting still applies.

## Files and formats (v1)

| Path | Format | Written by |
|---|---|---|
| `filesDir/data/susanoo/pad-presets.json` (`SusanooPaths.padPresetsFile`) | `PadPresets`: `version`, `current`, `presets` (13 layouts), `scale`, `opacity`, `dpad_style`, `haptics`, plus the Kotlin key `hide_on_physical_pad` | `PadPresetsStore` |
| `<game data dir>/shortcuts.json` | `ShortcutProfile`: `version`, `shortcuts` (`key`, optional `pad_button`, `touch`) | `ShortcutsStore` |

The game data directory is the one the Rust side computes
(`engine::game_data_dir`); the Kotlin side only takes it as a parameter and
never writes into a game folder.

### Migration and refusal

- **Twelve slots to thirteen.** A file with fewer than thirteen layouts gets the
  missing slots as built-ins; no existing slot moves. Slot 12 is Susanoo's full
  layout. The migrated file is written with thirteen slots.
- **No loss.** Slots past the thirteenth (the Rust reader drops them) and
  unknown top-level fields are kept as JSON text and written back.
- **Refused, never overwritten.** A file with a newer `version` throws
  `UnsupportedVersionException`; invalid JSON, wrong types, an unknown
  `dpad_style` or action, a missing layout key, or a negative `current` throws
  `CorruptStoreException`. Both leave the file as it is.
- **Shortcut rows this version cannot represent are kept.** A row whose key name
  is unknown (it must not send another key), a duplicate key, or a row past the
  eight-key limit is kept as JSON text in `ShortcutProfile.kept`, and written back
  after the editable rows. A pad-button name this version does not know stays on
  its row (`Shortcut.rawPadButton`) until the player picks a button. Rust still
  drops these rows on its own load (checked: `tests/compat/android-controls`).

## Editor (Compose screens)

`PadSettingsSection(controller, onEditLayout, modifier)` is the inline section the
launcher's settings list shows (`/tmp/susanoo-ui-reference` 05/12): the framed
210 dp legacy settings preview, then the compact preset stepper and reset, the
D-pad style, scale, opacity and the haptics toggle, and an `EDIT LAYOUT` button
that opens the editor. It has no scrolling of its own (the settings list
scrolls), no title of its own (the list supplies `ON-SCREEN GAMEPAD`), and it
edits the controller's draft without writing: the launcher saves, the editor
saves, `state.dirty` says whether anything changed.

`ControlsSettingsScreen(controller, modifier, onDone)` is the pad's settings in
the legacy editor's look (`EDIT PAD` + DONE, then the framed preview and single
rows), built from the launcher's pixel theme (`PixelButton`, `PixelChip`,
`PixelToggleRow`, `PixelSeparator`, `pixelPanel`, `Terminus`) plus the one widget
the theme has no analogue for, the slider in `PadEditorWidgets.kt`. It has
preset step, reset, D-pad style, scale, opacity, haptics, the hide rule, edit
mode (add, remove, undo, copy, paste, key picker) and `PadPreview`. Its rows
carry `PadEditorTags`. Drag a
button or the D-pad in edit mode: it snaps (D-pad, centre, neighbours' lines, a
grid of 1/24), is nudged clear of its neighbours, and a drop that still
overlaps is refused with a notice naming the button it would touch. Keyboard on
the preview: arrows move the selected item one step (Shift: a fine step, no
snap), Delete removes it, Escape clears the selection. Every button has
accessibility actions (move, select, remove).

`ShortcutsEditorScreen(controller, modifier, onDone)` is the per-game shortcut
editor: add a key from the list (at most eight), a key per row, a pad button per
row (taking a button from another row says so), Extra Keys on or off per row,
remove, clear. The Extra Keys section shows the bar as it will look.

Saving: the controllers hold the draft. Save writes through the store, which
refuses a corrupt or newer file. A failed save keeps the draft and shows its
message in the screen (assertive live region); a file that cannot be read makes
the editor read-only, so nothing is written over it. Revert throws the draft
away.

`ControlsEditorSample` shows both wired for one app and one game.

## Known gaps

- Create: Rust has thirteen fixed slots. "New" here is the built-in layout of the
  slot (Reset), and "Add" is a new button in the layout. No slot is created.
- The D-pad style drawing in the preview is the same as in play, but the editor's
  layout is a preview at the panel's size, not the device's; the snap distances
  are fractions of the preview.
- Compose screens are compiled but not run: no UI test runs on the JVM here.
- Stick vectors are reported (`Analog`) but the Kotlin side does not decide
  whether a game reads them.
- Physical keyboards are not matched to shortcuts: the engine already gets their
  keys.
- The drawing geometry is ported from the Rust renderer and pinned by
  `PadRenderTest`/`PadPreviewGeometryTest`; the *numbers* were checked against
  the legacy captures (`/tmp/susanoo-ui-reference`), but no screen of this
  Compose host has been looked at yet: no emulator ran for this change.
- The editor's preview is a miniature of a *fixed* virtual phone (415x923 dp, the
  legacy number), not of the device's real dp size, so on a phone whose
  short side is not ~415 dp its buttons are a few per cent off the game's.
