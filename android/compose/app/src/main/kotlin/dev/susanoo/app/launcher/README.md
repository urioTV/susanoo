# The Compose launcher (`dev.susanoo.app.launcher`)

The launcher's screens: the library (browse, search, sort, shelf or list,
favorites, play, scan), the folder picker for extra scan roots, and the
settings. It is one Activity, `LauncherActivity`, that renders everything in
Compose and starts a game only by an explicit intent to the engine. The data
comes from `dev.susanoo.app.data` (see its README); nothing here writes into a
game folder.

## Files

| File | What it is |
|---|---|
| `LauncherActivity.kt` | Start-up (session restore, debug path), lifecycle, storage access, the pad's A/B keys |
| `LauncherController.kt` | State and actions. Repository calls run on `Dispatchers.IO`; failures are routed (see below) |
| `LauncherRules.kt` | Pure rules (scan roots, steps, empty-state reason, scan summary); unit tested |
| `LauncherLayout.kt` | Responsive shelf case dimensions; unit tested |
| `LauncherApp.kt` | Root: screen switch, Back, system-bar and cutout insets |
| `PixelTheme.kt` | The pixel-art theme: palette, Terminus, 2 dp panels, hard shadows, tick boxes, steppers, text fields and the focus ring |
| `PixelColors.kt` | The palette and the FNV-1a/HSL cover-placeholder colours (pure, unit tested) |
| `PixelArt.kt` | The logo, play triangle, star, chevron and empty-state marks, drawn as polygons |
| `PixelSlider.kt` | The legacy integer slider (volumes, scan depth) with touch, key and TalkBack input; its pure arithmetic is unit tested |
| `LibraryScreen.kt`, `GameCards.kt` | The library, its states, the MENU sheet, the game actions sheet, shelf cases and list rows |
| `FolderPickerScreen.kt`, `FolderBrowser.kt` | Read-only folder picker and its listing |
| `SettingsScreen.kt` | Launch, graphics, window, audio, second screen, scan depth, extra folders, and the entry to Controls |
| `ControlsScreen.kt` | The on-screen pad editor (`dev.susanoo.app.controls.ControlsSettingsScreen`) with its BACK button |
| `EngineIntent.kt` | The explicit intent to `dev.susanoo.app.engine.GameActivity` and its extras |
| `DebugGameDir.kt` | The debug-only direct game path (see below) |
| `StorageAccess.kt` | Permission state and the request (All files access on 11+, READ on 9-10) |
| `LauncherTags.kt` | Stable `testTag` names; automated checks read these as resource ids |

## Contracts

**Engine intent** (`EngineIntent`): `setClassName(packageName, "dev.susanoo.app.engine.GameActivity")`
with `GAME_DIR` (absolute path, required) and `GAME_TITLE` (optional), the
engine's own constants. No result is expected. `FAST_FORWARD` is not sent.

**Debug direct path**: `LauncherActivity` reads `dev.susanoo.app.extra.DEBUG_GAME_DIR`
only when `ApplicationInfo.FLAG_DEBUGGABLE` is set. The path is canonicalised and
must be a readable directory; otherwise a notice says why. A release build
ignores both extras.

**Debug controls** (`dev.susanoo.app.engine.extra.DEBUG_CONTROLS`, Boolean): read
from the same debug intent, and forwarded to the engine only when the folder was
accepted in a debuggable build (`EngineGuard.forwardDebugControls`). A normal
PLAY, a pending launch and a release intent never carry it.

**Engine guard**: before every engine start the launcher asks `PackageManager`
whether `GameActivity` is exported and refuses if it is; it also refuses when the
activity is missing, and the debug flag outside a debuggable build. The start
returns the message to show.

**Stale extras**: both debug extras are removed from the intent once read, so a
re-delivered intent cannot start a game again; the debug path does not run when
the activity is recreated with saved state.
**Session**: saved on every stop and before a game starts (`library-session.json`);
restored once at start-up. Scroll is stored as the index of the first visible
game (Compose lists scroll by item), not in points as the Rust side does.

**Failures**: a damaged or newer `settings.json` or `game-library.json` is shown
in its own panel with its reason. Its controls are disabled and the file is
never overwritten. Other failures are notices; errors stay until dismissed.

**Storage**: scanning is refused while shared storage is not accessible, because
a scan of unreadable roots would drop every game. The access state is re-read on
resume, so returning from the system page updates the screens.

**On-screen controls**: Settings opens `LauncherController.openControls()`. The
`PadEditorController` is opened over the app's private `PadPresetsStore`
(`SusanooPaths.padPresetsFile`) on `Dispatchers.IO`; until then the screen shows
a loading state. A draft with unsaved changes is kept in the controller: leaving
the screen (BACK, Done or system Back) keeps it and says so, and opening Controls
again shows the same draft. A clean editor is reopened so it shows what is on
disk. An unreadable pad file gives a read-only editor with its reason; nothing is
written over it. The editor's Save still writes on the calling (UI) thread: that
is inside `PadEditorController.save()` (controls slice), not here.

The launcher has no fast-forward multiplier setting. Game-level speed controls stay
with the game host; the launcher does not duplicate the shortcut editor either.

## Look

The launcher keeps the visual identity of the Rust UI at c68799d
(`crates/susanoo-ui/src/{theme,mobile,app,picker}.rs`), not a Material redesign:
no rounded corners, 2 dp borders, solid 3 dp offset shadows, Terminus at its
12 / 16 / 24 / 32 design sizes (`res/font/terminus*.ttf`, OFL-1.1, licence in
`res/raw/terminus_license.txt`) and the exact palette in `PixelColors.kt`.

The library is a console-style shelf (`LibraryShelf.kt`). The focused game is
large at the left, the following cases step down in size to the right, and the
row slides on one spring when the selection moves. The focused game's cover,
blurred, is the screen's backdrop and its title heads the row. Each case has an
uncropped cover and, without art, a designed title plate. One case is one pad
stop: Down from the tabs (or out of the search field) enters the shelf, Up
returns to the tab, Left/Right moves one game, A plays and Y opens the game's
actions (favourites, removal, manual order). A favourite star is touch-only and
never a second stop. The MENU sheet holds scanning, folder management,
sort, shelf/list view and settings. The saved `grid` key now opens the shelf.
Settings and the folder
picker are the old full-screen pixel screens (SETTINGS + CLOSE, full-width
section labels, 14 dp tick boxes, the legacy music/effects/depth sliders, and
the inline ON-SCREEN GAMEPAD block with its preview and EDIT LAYOUT; picker with
UP/REFRESH, `[D] name` rows and SELECT THIS FOLDER / CANCEL). The editor route
shows only the editor's own legacy EDIT PAD header and DONE, never a second
launcher header above it.

Surfaces have no rounded corners. Cases use the shared hard shadow for depth;
other library surfaces and menu buttons stay flat. The settings and picker buttons keep the old
desktop pixel button's 3 dp hard shadow, and separators are 2 dp. The system
bars are hidden (a swipe brings them back), as the legacy full-screen app. The
two deliberate accessibility deviations from the 30 dp desktop controls are
48 dp touch targets for those buttons and 48 dp text fields.

## Input

Touch targets are at least 48 dp; main actions 52-56 dp. Compose focus
traversal handles the D-pad; the focused control draws a 2 dp accent ring. On a
game pad, A is mapped to DPAD_CENTER (click), and B normally maps to BACK.
A focused text field handles controller B first: it exits the editor without
leaving the screen. Controller D-pad directions move focus out of the editor;
physical keyboard arrows still move the text cursor. IME Search/Done also
end editing without clearing the typed text. Text uses `sp`, so the system font scale is respected and
the layout adapts (case size from the available area, the settings full width
as in the legacy screen, the search inline in landscape).

## Test tags

The stable tags are unchanged, with these semantics to note for the UI suite
(`tests/android-ui`):

- `game-favorite-<id>` is now an icon button (no `★ FAVORITE` text): it has the
  content description `Add to favorites` / `Remove from favorites`, a selected
  state, and the `game-favorite-<id>` tag.
- `library-sort`, `library-view` and `library-count` are not toolbar nodes any
  more. Sort and view are the `menu-sort-*` / `menu-view-*` chips in the MENU
  sheet; `library-count` exists only while a search is active and reads
  `<n> shown for "<query>"`.
- New tags: `menu-close`, `picker-close`, `picker-refresh`, `game-menu-<id>`,
  `game-run-<id>`, `game-favorite-menu-<id>`. `game-remove-<id>` is the button
  inside the long-press game menu.
- The volume/depth steppers became legacy sliders: `setting-music`,
  `setting-effects` and `setting-depth` are the slider nodes (`progressBarRangeInfo`,
  `stateDescription`, TalkBack set-progress and Increase/Decrease actions, D-pad
  left/right). The old `setting-*-down/up` constants stay declared but have no
  visible nodes.
- `settings-on-screen-controls` is replaced by the inline gamepad section:
  `pad-settings-section`, `pad-settings-preview`, `pad-settings-edit-layout`
  (plus the editor's `pad-editor-*` tags). The route no longer has a
  `controls-back` node; the editor's DONE and system Back leave it.

## Manifest (owned by the Gradle/manifest slice, not here)

To run this screen the manifest must declare `LauncherActivity` as the LAUNCHER
activity (today `SmokeActivity` is). It needs `configChanges` for orientation,
screen size and keyboard, as `SmokeActivity` has, so a rotation keeps the
state. Shared-storage access needs `MANAGE_EXTERNAL_STORAGE` and, for API 28-29,
`READ_EXTERNAL_STORAGE` (maxSdkVersion 32); the Compose manifest declares neither
yet. Without them the library reports no access.

## Not done

Icons (the `Game.exe` icon), pad presets, shortcuts, the engine itself (no `GameActivity`
exists in this build; the launcher reports that), and the rest of the Rust
settings (the second-screen and volume controls are as the Rust UI has them).
