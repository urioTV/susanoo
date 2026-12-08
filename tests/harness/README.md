# Harness tests

Unit tests for `android/dev/harness.sh`, the helper the Android suites use to
start a game. No device and no emulator: a stub `adb` on `PATH` records every
call (one file per call, one argument per line) and answers from files, so the
suite runs anywhere bash does.

```sh
tests/harness/check.sh
```

| # | what is pinned |
|---|---|
| 1 | a game path is canonicalised the way the library spells it (`/sdcard` → `/storage/emulated/0`, no trailing slash, no `.`/`..`, no glob expansion) |
| 2 | what cannot be a game folder is refused with a reason (relative, empty, the storage root, climbing above it) |
| 3 | quoting for the device shell: spaces stay inside one argument, an apostrophe becomes `'\''` |
| 4 | only `emulator-5554` is ever used: another serial (the phone) is refused before `adb` is called, and so is an unset one |
| 5 | the launch intent is exactly `am start -W -n <component> -a MAIN --es dev.susanoo.app.extra.DEBUG_GAME_DIR <canonical path>`, and the folder's `Game.ini` is checked at that path; intent mode taps and types nothing |
| 6 | the intent names `dev.susanoo.app/.launcher.LauncherActivity`, and `SUSANOO_LAUNCH_COMPONENT` / `SUSANOO_DEBUG_GAME_EXTRA` still override the component and the extra |
| 7 | an intent Android refuses (`Error: Activity class … does not exist`) fails the launch and reports `am`'s own message |
| 8 | an intent that only opens the library (`Status: ok`, no start) fails after `SUSANOO_LAUNCH_TIMEOUT` and names the extra and the temporary adapter |
| 9 | a folder without `Game.ini` is caught before anything is started |
| 10 | `SUSANOO_START_MODE=ui` sends the taps and the search text, no debug extra, and still verifies the engine's line for the path |
| 11 | that adapter cannot pass when the tapped card opens another game |
| 12 | an unknown start mode, and a `SUSANOO_LAUNCH_TIMEOUT` that is not a number, are refused |
| 13 | `android/dev/launch.sh` starts the path it is given, and refuses the phone |

## What this cannot prove

That a real launcher honours the extra. That belongs to the launcher (the
Compose one) and its own test; until it does, the harness fails every launch
with the reason instead of quietly tapping the screen
(`docs/android.md`, *Starting a game for tests*). The stub also cannot prove
what `adb shell` does with quoting on a real platform-tools: the harness sends
the whole device command as **one** argument, which both the old (concatenating)
and the new (escaping) `adb shell` deliver to the device shell unchanged, and
the tests pin that one argument.
