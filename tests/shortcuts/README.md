# Shortcut probe game

A one-scene RGSS1 game whose script is `probe.rb`. It exists to check the
per-game keyboard shortcuts (`docs/shortcuts.md`) on the emulator, with a game
that really reads the key it is given.

```sh
tests/shortcuts/make.sh /tmp/ShortcutProbe   # needs nix: ruby
```

The game reads D (USB HID scancode 7, which no RGSS binding uses) through both
public paths — `Input.raw_key_states[7]` and `Input.pressex?(:D)` — and the
pad's own A button (`Input::Controller.pressex?(0)`), and prints one line per
edge, plus `SHORTCUT: D held 10 frames` once a hold is long enough to tell from
a tap:

```
SHORTCUT: D raw=down pressex=down
SHORTCUT: D held 10 frames
SHORTCUT: D raw=up pressex=up
SHORTCUT: pad_a down
SHORTCUT: tick 200 D=up
SHORTCUT: DONE 1600 frames
```

It runs 1600 frames (about 40 s at 40 fps) and then ends the game.

## The check

```sh
android/dev/install.sh          # the Compose APK (debug build, debug extra)
adb -s emulator-5554 root       # /dev/uinput is root-only
tests/pad/build.sh              # the virtual gamepad
nix develop .#default --option builders '' -c tests/shortcuts/check.sh
```

The shortcut profile and its editor are Kotlin now (`Shortcuts.kt`,
`ShortcutsStore`; the Rust `shortcuts.rs` module is gone), and the in-game
application of a profile — a pad button sending the shortcut's key — is the game
host wiring, in progress. `check.sh` writes the game's profile
(`saves/ShortcutProbe-<id8>/shortcuts.json`, one shortcut: keyboard D, sent by
the pad's A, on the Extra Keys bar; the same schema as
`tests/compat/android-controls/shortcuts-v1-rust.json`), starts the game through
the launcher's debug extra (no library entry, no card) with the engine's
explicit debug-mode Boolean, which the launcher forwards to the private engine
activity and only a debuggable build honours:

```sh
adb shell am start -n "$TEST_APP/dev.susanoo.app.launcher.LauncherActivity" \
  --es dev.susanoo.app.extra.DEBUG_GAME_DIR '<game folder>' \
  --ez dev.susanoo.app.engine.extra.DEBUG_CONTROLS true
```

The contract lines go to logcat under the tag `SusanooControls` and carry
metadata only: `shortcuts: loaded <N> for <leaf>` (the game data directory's
leaf name) and `shortcuts: pad button <B> sends key <scancode>` (0 and 7 for
pad A and D's USB HID usage). `check.sh` sends the Boolean through
`tests/android-ui/game.sh` (`COMPOSE_DEBUG_CONTROLS=1`), which quotes it like
every other intent argument, and asserts those lines as the host's own
statement of the profile it loaded.

The assertions:

1. the profile was loaded for this game and no other
   (`shortcuts: loaded 1 for ShortcutProbe-<id8>`,
   `shortcuts: pad button 0 sends key 7`), and it is visible in the game: the
   Extra Keys bar (`game-controls-extra-keys`) shows `Key D`, and the pause
   menu's SHORTCUTS (`engine-pause-shortcuts`) opens the editor
   (`engine-shortcuts`) with the `Key D` / `Pad: A` row;
2. `input keyevent 32` (the virtual keyboard's D) still reaches the game, down
   and up, with a shortcut assigned;
3. a virtual pad's A — created through `/dev/uinput`, so it is a real Android
   input device — sends keyboard D: one down, a hold (`D held 10 frames`), one
   up, and **no** `pad_a` edge, because the button replaced its own action;
4. a keyboard tap in the middle of the pad's hold does not lift it: the pad's
   release is the only up, and it comes after the marker (`pad: button 1 down`,
   the unassigned B).

## Known product issue on 8ebb8c0 (reported, not a harness failure)

The physical keyboard's D never reaches the game: with the game running and no
keyboard shown, pressing D shows the soft keyboard
(`SHOW_SOFT_INPUT_FROM_IME`) and the key is lost — the engine's `ImeRelay` field
holds the input connection. The suite reports
`shortcuts/keyboard-ime-steals` with the minimum reproduction. Everything the
pad does itself passes: the profile loads (`SusanooControls` contract line), the
Extra Keys bar shows `Key D`, the pause menu's editor shows the D-from-A row,
pad A sends D with its hold, and the two-source latch holds.

The script stops the app at the end; it does not kill the emulator (the Compose
build owns it).

Nothing here touches a real game, its saves or the user's phone.
