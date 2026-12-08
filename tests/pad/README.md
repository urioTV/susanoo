# Physical pad on the emulator

A gamepad's support cannot be checked with `adb shell input keyevent` alone: an
injected key is the *virtual keyboard's*, so it never carries
`SOURCE_GAMEPAD`/`SOURCE_JOYSTICK`, and `input` sends no gamepad motion at all.
This directory holds the one thing that makes the real pipeline testable: a
small tool that creates a virtual gamepad through `/dev/uinput`, so Android's
own input reader sees a controller and hands its buttons and stick to the
application the way a real pad's are handed over.

```sh
# once, in the devshell with the NDK (x86_64 for the project AVD)
nix develop .#default --option builders '' -c tests/pad/build.sh

# the emulator grants /dev/uinput only to root
adb -s emulator-5554 root

# press A, then push the left stick, then a hat D-pad, then let go
adb -s emulator-5554 shell '/data/local/tmp/uinput-pad \
    sleep 500 btn south 1 sleep 200 btn south 0 \
    axis x 30000 sleep 300 axis x 0 \
    axis hatx -1 sleep 300 axis hatx 0 \
    sleep 1500 quit'
```

`uinput-pad` takes a script on its command line (`btn`, `axis`, `sleep`,
`quit`, `wait <path>`); `tests/pad/uinput-pad.c` lists the names. The device is
destroyed when the script ends, so a test that must keep it attached ends with a
long `sleep`. `wait <path>` blocks until the test writes a file there, then runs
the file's script: the focus-loss scenario releases and presses the held
direction only once the game is running again, without a guessed sleep.

## The regression run

```sh
nix develop .#default --option builders '' -c tests/pad/build.sh
adb -s emulator-5554 root
android/dev/build-apk.sh --install          # the Compose APK (debug build, debug extra)
nix develop .#default --option builders '' -c tests/pad/check.sh
```

The pad source lives in the engine process, so `check.sh` builds and pushes the
fixture game `tests/pad/make.sh` (an RGSS1 probe that just keeps ticking),
starts it through the launcher's debug extra, waits for its first `PAD: tick`,
and only then drives the virtual pad. The old egui host ran the pad in the
library as well; the Compose launcher has no pad routing of its own, so the
library is not where this is checked any more.

It creates a fresh gamepad per scenario and asserts the `susanoo:I` lines: the
D-pad as keys with the *first* press and no A before it; the D-pad as
`ABS_HAT0X`/`ABS_HAT0Y`; D-pad and stick on one device; keyboard arrows and
system Back staying outside the pad (Back opens the Compose pause overlay,
`engine-pause`, not a pad button); and a lost focus while a direction is held
(no stuck button, the next press is a new one).

## Known product issue on 8ebb8c0 (reported, not a harness failure)

The virtual gamepad is `KEYBOARD | GAMEPAD | JOYSTICK` (as many real pads are).
Its gamepad buttons (`A`) and stick reach the engine (`pad: button 0`,
`pad: the left stick …`), but its D-pad keys do not become pad buttons: the
event arrives with the KEYBOARD source, `GameActivity.dispatchToEngine` routes
by `event.isFromSource(GAMEPAD|JOYSTICK)`, and the key goes down the keyboard
path instead (`KEY_UP`/`KEY_RIGHT`). The D-pad scenarios report that with the
probe's own `pad:` lines and the pad's visibility; the A/stick scenarios pass.
Minimum reproduction: launch a game, connect the tool, `btn up 1/0` → no
`pad: button 11`, while `btn south 1/0` logs `pad: button 0`. The routing
should use the device's pad classification (`InputDevice.sources`,
`SourceMask.isPad`, the same rule the engine's `pad_source` uses), not the
event's source.

## What the emulator can and cannot show

It shows the whole host path, because the events are real Android input events:

- hot-plug: `pad: <name> connected (device N, sources 0x…)` from the
  activity's input device listener, and `pad: device N disconnected` after;
- the buttons: `pad: button <n> down|up` with the engine's numbering
  (`docs/gamepad.md`), including the D-pad, both when Android reports it as
  `KEYCODE_DPAD_*` and when it reports it as a hat axis (the backend patch in
  `vendor/winit` turns the hat into the same D-pad keys);
- the first D-pad press routing as the *pad's*, without an A/B press first:
  a pad's D-pad key arrives as an Android code, a keyboard's arrow does not;
- the stick: `pad: the left stick went past its deadzone (axis 0 at 30000)`,
  and never a line for a value inside the deadzone;
- the on-screen pad going away: the Compose controls (`GameControlsTags`)
  draw the pad (`game-controls-pad`) and its controls; a *new* use of the
  physical pad hides the pad and leaves its `SHOW PAD` control (content
  description `Show the on-screen pad`) instead of the D-pad. Drift inside the
  deadzone and a held button do not hide it, and SHOW PAD brings it back — the
  script asserts each on the screen (`Directional pad, …` / `Show the
  on-screen pad`) and the engine's own `pad:` lines for the same presses;
- the pause keeps the on-screen pad drawn, dimmed under the scrim, and makes it
  inert (bb1e720): the script checks that the pad is still on the screen while
  paused (when it was shown before the pause) and that the pause offers
  `Hide pad`; a D-pad press and a touch on the pad while paused add nothing to
  the game's input count (`inputs=` in the probe's `PAD: tick` lines, read
  after CONTINUE); a D-pad press while running moves that count (the positive
  control). Nothing is checked for the pad's look under the scrim (no reference
  yet, see `tests/android-ui/visual/README.md`);
- the panel's speed row and SHOW PAD (`game-controls-panel-*`) need a
  presentation display the AVD does not have, so they are a named SKIP
  (`pad/panel`) with the manual steps:
  `settings put global overlay_display_devices 1280x720/213`, start a game,
  press a pad button, tap SHOW PAD, then press a *new* direction.

It cannot show a *real* controller's quirks: a vendor's odd key layout,
bluetooth latency, a pad that is attached before the app starts, a pad that
reports the same press through two channels in a way Android does not dedup,
and the panel's touch on real glass. Those are the checks the user has to run
on the phone with the pad they own (`docs/android.md`, *Game controller*).

## Why the tool's vendor and product are not a console's

Android chooses a key layout file by vendor and product. A well-known pad's
layout file maps its own keys, not the generic `KEY_UP`/`KEY_DOWN`/`BTN_SOUTH`
this tool reports, and the framework then delivers `KEYCODE_UNKNOWN` — the
tool's D-pad stops working while the buttons still do, which is a confusing
afternoon. With a vendor and product no layout file names, the platform uses
Generic.kl, which is what a real pad's D-pad keys follow too.
