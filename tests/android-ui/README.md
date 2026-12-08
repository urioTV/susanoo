# The Compose launcher's UI acceptance

This directory is also the Android suites' UI and game-session harness:
`uia.sh`/`uia.py` (accessibility tree, taps by tag or text), `game.sh`
(starting a game through the launcher's debug extra, and coming back to a
running engine after HOME), and the sample dumps and stub `adb` that
`selftest.sh` runs them against. `tests/pause`, `tests/speed`, `tests/pad` and
`tests/shortcuts` source them.

`check.sh` drives the Compose launcher on `emulator-5554` the way a player does
— the launcher icon, taps, the search field, Back — and reads every screen back
from the accessibility tree. No display coordinate is written down: the handles
are the launcher's stable test tags (`LauncherTags.kt`, exposed as resource ids
by `testTagsAsResourceId`), and a tap is the centre of that node's own
`bounds` in a fresh `uiautomator dump`.

```sh
# build, install in place and smoke-check the Compose APK (compose-build owns it)
nix develop .#android --option builders '' -c ./android/compose/build-smoke.sh --install

# the acceptance run
nix develop .#android --option builders '' -c tests/android-ui/check.sh

# no device: the dump reader, the taps, the tag contract and the script's
# refusals and cleanup, against the sample dumps and a stub adb
tests/android-ui/selftest.sh
```

Needs: adb, python3 (host side), the emulator, and the Compose debug APK
installed (`dev.susanoo.app`, `run-as` allowed). The script never builds,
installs or uninstalls anything and never touches another package. It confirms
the emulator's immersive-mode confirmation (`settings put secure
immersive_mode_confirmations confirmed`) before any Back is sent: that one-off
dialog would otherwise take the next Back, which is the pause.

## What it checks

| id | what the screen has to do |
|---|---|
| `preflight/*` | the emulator is there, `dev.susanoo.app` is installed, its LAUNCHER intent resolves to `LauncherActivity`, `run-as` works (a debuggable APK), and the launcher's files are backed up |
| `fixtures/*` | two fixture games are in the app's data directory, `scan_roots` names their root, and the library file starts empty |
| `launch/root` | the LAUNCHER intent (sent through `monkey`, the icon's own path) opens `dev.susanoo.app.launcher.LauncherActivity` and `launcher-root` / `library-screen` are drawn |
| `storage/banner`, `storage/request-page` | with `MANAGE_EXTERNAL_STORAGE` denied: `storage-banner` and `storage-allow-access`, and ALLOW ACCESS opens the system "all files access" page (there is no empty-state assertion: a cached library may still be shown, and the banner is the storage fact) |
| `storage/granted` | granted again and relaunched, the banner is gone |
| `scan/menu`, `scan/fixture-root` | MENU → SCAN LIBRARY (`menu-scan`; the sheet is its own Compose window and declares `testTagsAsResourceId` itself since bcd8feb) walks the fixture root, and `files/data/susanoo/game-library.json` holds the fixture with the id `GameEntry.stableId` gives it, title from its `Game.ini`, engine `rgss1` |
| `search/narrows`, `search/clears` | typing the fixture's title into `library-search` leaves exactly its `game-card-<id>` (the other fixture card is gone), `library-search-clear` empties it again |
| `favourite/button`, `favourite/tab`, `favourite/saved` | the favourite button changes its label, the card is in `library-tab-favorites` (and the un-favourited one is not), and the library file records it |
| `settings/open`, `settings/toggle`, `settings/back` | MENU → SETTINGS draws `settings-screen`, the debug switch writes `launch.debug` to `settings.json`, BACK returns to the library |
| `play/card`, `play/session` | tapping the card hands the game to `dev.susanoo.app.engine.GameActivity` (the fixture is a runnable game: a `Game.ini` and a `Data/Scripts.rxdata`, so the engine reaches its frame loop), or the launcher's notice says this build has no engine; `files/data/susanoo/library-session.json` holds the search text either way |
| `play/pause`, `play/parked` | in the running game Back opens the Compose pause overlay (`engine-pause`) and the engine logs `pause: the host parked the game at its next frame boundary` |
| `play/leave` | the overlay's concrete LEAVE node (`engine-pause-leave`, Back to library) ends the game and the launcher is the resumed activity again, with `library-screen` drawn (skipped, named, when this build has no engine activity) |
| `launch/debug-extra` | `am start … --es dev.susanoo.app.extra.DEBUG_GAME_DIR <folder>` makes the launcher log `debug: direct game <canonical folder>` and start it, or report the missing engine. The folder is the canonical one (`/data/data/…` for an app data path): the launcher resolves it with `File.canonicalFile`, and the log names that spelling |
| `cleanup/appdata`, `cleanup/appops`, `cleanup/fixture` | the launcher's files and the storage app-op are back as they were and the fixture root is gone, whatever the outcome |

## Isolation

- The fixtures are two **runnable** minimal games (`Game.ini` with
  `Library=RGSS104E.dll`, a `Title=`, and a `Data/Scripts.rxdata` built with
  Ruby) under the **app's own data directory** (`files/android-ui/<run>/games`),
  never into shared storage. No other test's or player's game folder is read,
  written or deleted. A game with only `Game.ini` reaches the engine's error
  overlay instead of a running game, so the fixture carries its script.
- The player's library is left as it is (backed up and restored anyway): with
  cached games there is no empty state to assert, and the search narrows to the
  fixtures whatever else the library holds.
- The app's own files are under `files/` (`SusanooPaths(filesDir)`):
  `files/.config/susanoo/settings.json`, `files/data/susanoo/game-library.json`
  and `…/library-session.json`. The backups, the fixture writes and the
  assertions all use that spelling.
- Reading, backing up and restoring an app file goes through
  `compose_app_has/read/write/backup/restore` (`game.sh`). On this platform
  `adb exec-out run-as <app> cat <missing>` exits 0 and prints its
  `cat: …: No such file or directory` line on stdout, so a bare `cat > backup`
  records that error as the file's content — a 68-byte "settings.json" with
  shell-token-like text. A backup is accepted only when the device's `md5sum`
  matches the bytes that arrived, a missing file is reported as absent (no
  backup is written), and a restore is read back and compared byte for byte
  before the run is called clean.
- The activity on screen is read from the component inside the dumpsys line
  (`topResumedActivity=ActivityRecord{ecc495b u0 dev.susanoo.app/.launcher.
  LauncherActivity t48}`), parsed and expanded to
  `dev.susanoo.app.launcher.LauncherActivity`, not by comparing the whole
  line.
- The scan is pointed at that root by the settings' own optional
  `scan_roots` (with `scan_depth` 1), so the feature under test is the one the
  settings screen offers; shared storage is still scanned by the app, but
  nothing is asserted about its games.
- Before anything is changed, `settings.json`, `game-library.json` and
  `library-session.json` are copied to the artifacts directory and the
  `MANAGE_EXTERNAL_STORAGE` app-op is read. The teardown restores all four byte
  for byte (or removes a file that did not exist) and removes the fixture root;
  every step is a check of its own, so a half-cleaned device is visible.
- Nothing is uninstalled and `pm clear` is never used.

## Output

One line per check, greppable and stable:

```
PASS search/narrows: the search shows exactly the fixture (1 shown)
FAIL launch/debug-extra: the launcher did not log 'debug: direct game …'
  evidence: /tmp/android-ui-AbC123/debug-intent.txt
SKIP play/return: no engine activity in this build, so there is no return to check
```

and `result.json` in the artifacts directory with the same records
(`ok`, `checks[]`, `failed`, `skipped`). Exit codes: **0** every check passed
(skips are allowed and named), **1** a check failed, **2** the run could not
start (no emulator, app not installed, APK not debuggable). The dumps, the
logcat and the debug intent's output stay in the artifacts directory printed at
the end; nothing is written into the repository.

## The Compose host's markers

The regression suites (pause, speed, pad, shortcuts) were written against the
egui host; on the Compose application the markers and handles are these. Kept
here, in the harness's README, because all of them read it.

| what | where it is now |
|---|---|
| the game screen | `EngineTags` (agent/game-controls `d065404`): `engine-root`, `engine-surface`, `engine-starting(-stage)`, `engine-pause`, `engine-pause-continue`, `engine-pause-speeds`, `engine-pause-speed-1x`…`-5x` (the one in force selected), `engine-pause-shortcuts`, `engine-pause-leave`, `engine-error(-message,-leave)`, `engine-ime` |
| the pause | `nativeSetGamePaused` → `pause: the host parked the game at its next frame boundary` / `pause: the host continued the game` (the old `pause: the game waits` / `... continues` are gone) |
| the app's lifecycle | `engine: the app went to the background` / `engine: the app came back to the foreground` (the old `app: will enter the background` / `... did enter the foreground` belonged to the winit host) |
| the physical pad | unchanged: `pad: a controller's input arrived ...`, `pad: button <n> down|up`, `pad: the left stick went past its deadzone ...`, `pad: <name> connected ...` |
| starting a game | the launcher's debug extra (`debug: direct game <path>`), tests/android-ui/game.sh |
| the on-screen pad | not in the engine screen yet: the announced `game-controls-root`, `game-controls-pad`, `game-controls-pad-show`, `game-controls-extra-keys`, `game-controls-key-<scancode>`, `game-controls-speed-toggle`, `game-controls-speed-picker` |
| per-game shortcuts | the profile is Kotlin (`ShortcutsStore`); the host-side `shortcuts: ...` logs are gone until the game host applies a profile, and the suites ask for `shortcuts: loaded` (see tests/shortcuts/README.md) |

A `grep -q` at the end of a pipeline is avoided in the suites: under
`pipefail`, the SIGPIPE of a grep that *found* its line would read as "not
found"; the log is captured before it is matched.

## The tag contract

The test only uses names the launcher declares:

- `LauncherTags.kt` and `EngineTags` (in `EngineScreen.kt`) are the sources;
  `sample/LauncherTags.kt`, `sample/EngineTags.kt` and
  `sample/GameControlsTags.kt` are snapshots (the last one of the announced
  GameControls tags, which have no production file yet).
- `selftest.sh` reads every `ui_… <tag>` call and every tag assignment
  (`PAUSE_TAG="engine-pause"`, `SPEED_TAG_PREFIX="engine-pause-speed-"`) in all
  the suites and checks each name (and each per-game prefix such as
  `game-card-`) against the snapshots, and against the real declarations when
  the Compose sources are in the tree. A renamed tag fails the selftest with the
  tag named, before an emulator run; that is the coordination point with the
  Compose slices.
- The debug extra's name is checked the same way against `DebugGameDir.kt` when
  it is present.

## The engine screen's Back, the IME and presentation

Two things must be told apart before Back is sent, or the test would lie about
the product:

- **Presentation.** `GameActivity` ignores Back during the start-up ("back: the
  start-up cannot be cancelled"), so the helper waits for the game's controls
  (`game-controls-root`, or the start-up overlay leaving) before Back.
- **The soft keyboard.** After a launcher search the IME can still be up when
  the engine starts (or be re-shown by a key press). The first Back then only
  hides the keyboard. `compose_pause_game` checks `dumpsys input_method`
  (`mInputShown`), sends that Back, verifies the game kept running, and reports
  whether the IME owned it; a Back that hides the keyboard **and** parks the
  game is reported as a product bug, not papered over.

## What this does not cover

- **No run on the emulator yet**: the Compose build owns the emulator; this
  slice is verified against the sample dumps and a stub `adb`
  (`tests/android-ui/selftest.sh`) and is ready for the integration agent to
  run after `build-smoke.sh --install`.
- Typing into `library-search` uses `input text` (a virtual keyboard's key
  events) into the focused Compose field. If a platform routes that
  differently, `search/narrows` fails with the dump, rather than passing
  silently.
- The engine activity's own behaviour (its Back policy, what it draws) belongs
  to the engine slice; the launcher's half is the intent and the return.
- The on-screen pad, the second screen and the folder picker are the Kotlin
  slices' own tests; this one stops at the launcher's screens.
- A release APK (which must ignore the debug extra) is not tested: only the
  debuggable build used on the emulator exists here.

## Layout and pictures (offline-tested; device run pending)

- `layout.py overlap|hit` reads the on-screen pad's buttons from the dump:
  drawn circles (a semantics box is the circle's bounds), no overlap, D-pad
  direction nodes nested, safe margin, preset, and drawing-order hits. See
  `tests/pad/LAYOUT-PROTOCOL.md` for the protocol and what is still not run.
- `visual.py compare` compares a screenshot with a reference, side by side, with a
  tolerance (block averages), and refuses another size or orientation.
  `visual/README.md` says which references exist: none committed for the device
  checks yet; the legacy captures are in `visual/legacy/` as a baseline.

## Package and target (SUSANOO_TEST_PACKAGE)

The device suites drive one package, chosen by `SUSANOO_TEST_PACKAGE` (read by
`tests/android-ui/package.sh`, sourced by `game.sh`):

| variable | rule |
|---|---|
| `SUSANOO_TEST_PACKAGE` | default `dev.susanoo.app` (production, unchanged). Allowed: `dev.susanoo.app.parity` (emulator-only validation clone). Anything else exits 2 before adb. |
| `SERIAL` | must be `emulator-<n>`. Physical serials and `host:port` exit 2 in every suite. |
| derived | `TEST_APP` = the package; components are `TEST_APP/dev.susanoo.app.launcher.LauncherActivity` and `TEST_APP/dev.susanoo.app.engine.GameActivity` (the classes keep the namespace). Extras keep their names. |
| `PAD_DENSITY` / `PAD_SAFE_MARGIN_DP` | the pad's 24 dp inset in pixels: `wm density` on the device, or `PAD_DENSITY` offline. |

Nothing clears, installs or uninstalls a package. `isolation.py` checks a run's
adb calls: they name the selected package only, never `dev.susanoo.app` as an
application id when the clone is selected, and no `pm clear`/install/uninstall.
The clone must be installed by a build that sets its application id (the tree
has no `applicationIdSuffix` yet); until then a clone run is refused by the
preflight ("not installed").
