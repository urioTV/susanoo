# Legacy Susanoo UI reference captures

Real screen captures of the **pre-Compose** product, taken on `emulator-5554`.
They are the visual baseline for preserving the old look while the Compose
launcher is reworked.

## Provenance

| Item | Value |
|---|---|
| Product captured | legacy revision `c68799db45310ffb97ba73394494887071c9c684` (`c68799d`, egui host UI) |
| Current product for comparison | `c0f6277` (Jetpack Compose), **not modified** |
| Source tree used for the build | disposable clone `/tmp/susanoo-legacy-c68799d`, checked out at `c68799d` |
| APK | `/tmp/susanoo-legacy-c68799d/android/out/susanoo.apk` |
| APK SHA-256 | `94732e90fe8169c157ec4d67c4dd05935c6fe7f7a91127f10cb39e3ab0325212` |
| Package | `dev.susanoo.app.legacy` (test-only identity) |
| Version | `0.1.0` (`versionCode` 1001), debuggable |
| Built with | `ABIS=x86_64 DEBUGGABLE=1 CARGO_TARGET_DIR=/tmp/legacy-target ./android/build-apk.sh` in `nix develop .#default --option builders ''` |
| Signing | local test debug key (`~/.android/debug.keystore`); the original `dev.susanoo.app` key was no longer available |
| Device | Android emulator `emulator-5554`, API 35, `sdk_gphone64_x86_64`, 1080×2404 @ 390 dpi |
| Renderer | Vulkan on SwiftShader (`render: presenting with Vulkan` in the log) |
| Runtime log | `evidence/runtime-log.txt` |
| Build/package evidence | `evidence/build.txt` |
| Device evidence | `evidence/device.txt` |

The installed Compose app was never replaced: before and after the captures it
kept its original `firstInstallTime` (2026-12-06 14:09:07), `lastUpdateTime`
(2026-12-06 18:21:00) and signature (`ea5425e`). The legacy build is a second,
separate package.

## What was changed for the test build (and what was not)

The only source change in the disposable tree is the application identity in
`android/app/AndroidManifest.xml`:

* `package="dev.susanoo.app"` → `package="dev.susanoo.app.legacy"`;
* the two activity names are written fully qualified
  (`dev.susanoo.app.MainActivity`, `dev.susanoo.app.RestartActivity`) so the
  Java package stays `dev.susanoo.app`.

No UI, theme, layout, resource, engine or fixture source was changed. The theme
is still the legacy manifest's `@android:style/Theme.Black.NoTitleBar.Fullscreen`
and every pixel is drawn by the same `susanoo-ui` egui code at `c68799d`.
A local test keystore was copied into the disposable tree only for signing.

The full test patch is in `evidence/build.txt`.

## Fixtures and settings

* Library: the same three games the installed Compose app had in
  `files/data/susanoo/game-library.json` — `Alfa Title`, `Béta Gra`,
  `Gamma Sub`. The JSON was copied verbatim into the test package's private
  data directory (`files/data/susanoo/game-library.json`), so the cards and
  metadata match the current product's fixtures.
* Settings: the legacy defaults (no settings file was written). Screens show
  the legacy settings exactly as opened from MENU → SETTINGS.
* Game / pad / pause: `tests/pause/`'s `PauseProbe` (same `probe.rb` at both
  revisions; installed under `/storage/emulated/0/Games/PauseProbe`). It was
  the only library entry for those captures. The engine logged
  `pause: the game waits at its next frame boundary` when the pause menu opened.
* Shared storage access: `appops set dev.susanoo.app.legacy
  MANAGE_EXTERNAL_STORAGE allow`.

## Orientation

Portrait is 1080×2404. Landscape is 2404×1080 at display rotation
`ROTATION_270`; it was reached with the emulator console (`adb -s emulator-5554
emu rotate`), not by resizing the window or editing the app. The emulator was
restored to portrait after the captures.

## Captures

| File | Screen | Orientation |
|---|---|---|
| `01-library-portrait.png` | library, same three fixtures | portrait |
| `02-menu-portrait.png` | library MENU sheet | portrait |
| `03-settings-portrait.png` | settings, top (engine/launch/graphics/audio/second screen/window) | portrait |
| `04-settings-scrolled-portrait.png` | settings, scrolled (audio/soundfont/second screen/window/scanning/gamepad) | portrait |
| `05-settings-gamepad-portrait.png` | settings, on-screen gamepad section | portrait |
| `06-controls-editor-portrait.png` | controls editor ("EDIT PAD") | portrait |
| `07-game-pad-portrait.png` | game with on-screen pad | portrait |
| `08-pause-portrait.png` | pause menu over the game | portrait |
| `09-library-landscape.png` | library, same three fixtures | landscape |
| `10-menu-landscape.png` | library MENU sheet | landscape |
| `11-settings-landscape.png` | settings, top | landscape |
| `12-settings-gamepad-landscape.png` | settings, on-screen gamepad preview | landscape |
| `13-settings-controls-landscape.png` | settings, gamepad controls lower half | landscape |
| `14-controls-editor-landscape.png` | controls editor ("EDIT PAD") | landscape |
| `15-game-pad-landscape.png` | game with on-screen pad | landscape |
| `16-pause-landscape.png` | pause menu over the game | landscape |
