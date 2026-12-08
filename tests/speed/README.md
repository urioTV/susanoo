# Fast-forward's pace, on the emulator

Fast-forward multiplies the engine's frame budget. The question this fixture
answers is *what the multiplier buys*: the steps of the game, the pictures, or
the clock the game reads — and which of them must not move at all.

One fixture game, `probe.rb`, makes that visible from `logcat` without a real
game and without a save:

| file | what it is |
|---|---|
| `probe.rb` | an RGSS1 loop of `Graphics.update` + `Input.update` that walks forever the way Infinite Fusion's `Game_Character#update_move` walks — a fixed number of quarter-pixels per **frame** (`move_speed_real`, 12.8 at `Graphics.frame_rate` 40; a tile is 128) — and counts two more movers by `Graphics.delta`, one per unit (`mu`: the game's own `delta_s`, `Graphics.delta / 1_000_000`; `sec`: the same value read as seconds). A line every 25 frames: `SPEED: tick fc=… now=… up=… step=… tiles=… mu=… sec=… fps=… d=… taps=…` |
| `make.sh` | builds it into a folder: `Game.ini` and `Data/Scripts.rxdata` (needs Ruby only — no assets, no audio) |
| `check.sh` | the scenarios below, driving the app on the emulator |

A line carries three clocks on purpose, and the differences are the point:

- `now` — `Time.now`, Ruby's own: the **host's** real clock. Fast-forward must
  not touch it (saves, network, logs, the RTC are timed by it).
- `up` — `System.uptime`, the **game's** clock: seconds of game, so at 3× it
  runs three times faster than `now`.
- `d` — `Graphics.delta`, the same game clock in **microseconds** (the unit
  upstream `mkxp-z` answers: `Graphics::getDelta` is an `unsigned long long` of
  microseconds, which is why games divide by a million), plus the two counters
  it drives.

`fc` counts *steps*, `fps` (`Graphics.average_frame_rate`) counts *pictures*, so
a window in which the two differ is a window in which the frame was stepped and
not presented.

```sh
tests/speed/make.sh /tmp/SpeedProbe    # needs Ruby (runtime/ruby-host/install/bin/ruby)
android/dev/install.sh                 # the Compose APK (debug build, debug extra)
tests/speed/check.sh                   # SPEEDS="2 4" by default
```

## The checks

`check.sh` pushes the fixture and starts it by its device path through the
launcher's debug extra (`tests/android-ui/game.sh`), so it writes no library and
taps no card. It writes the player's `fast_forward_multiplier` into the app's
settings first. Then, with the pad's own controls (`GameControlsTags`):

- a tap on the pad's `>>` control (found by its content description, held for a
  long press only when the picker is wanted) turns fast-forward on at the
  **remembered** multiplier, which the game host reads from the settings
  (`GameControlsSetup`/`SpeedPolicy`); a second tap turns it off;
- a long press on `>>` opens the picker (`game-controls-speed-picker`, choices
  `2x`..`5x`), and the chosen multiplier is the speed in force;
- the pause overlay's chips are `1x`..`5x` (`engine-pause-speed-<n>x`), and the
  one in force is the **selected** chip; choosing one continues the game at that
  speed. Every pause is entered with BACK, whose overlay is `engine-pause`.

Every rate is per second of **host** time (`now`), so a fixture that only
counted frames could not tell a faster game from a slower clock. The default
`MULTIPLIER` is 3 (the setting `>>` uses) and `PICKER_MULTIPLIER` is 5; the
pause-chip check uses `PAUSE_CHIP_MULTIPLIER=2`. The old egui pad's `>>` and its
fixed display coordinates are gone: the Compose pad's control is found and
tapped by its accessibility description, never by a point.

| # | scenario | criterion |
|---|---|---|
| 1 | 1× | the game's steps are its pictures (`steps/s ÷ drawn/s ≥ 0.7`: nothing is skipped), the game runs at its frame rate, and `System.uptime` is the host clock (`clock ≈ 1.00×`) |
| 2 | the multiplier | the steps and the walk per host second rise by at least 0.7 × the multiplier, while the pictures stay where they were (`steps/s ÷ drawn/s ≥ 1.3`: the picture gave way, the step did not), and `System.uptime` runs at 0.7–1.4 × the multiplier while `Time.now` keeps its own pace |
| 3 | the game's own clock | the `mu` counter (Infinite Fusion's `delta_s`) rises with the multiplier, and at 1× it is 60 px per second — a `Graphics.delta` in seconds would move it by 0.00006 px/s, i.e. freeze it |
| 4 | input while stepping | six real key taps (`input keyevent 22`) still reach the game while frames are being skipped: the probe's `taps` grows |
| 5 | back to 1× | the steps are the pictures again, no skipping is left over, and `Graphics.delta` is a frame (≤ 500 ms) |
| 6 | the pause (BACK) and Android's Home | the first measured frame after either is no pause (`Graphics.delta ≤ 500 ms`, not the seconds the game was parked) and the pace is back at 1×. Home parks the game (`engine: the app went to the background`); the return shows the pause overlay, which CONTINUE leaves |
| 7 | a reset (F12) | the scripts restart (a new `SPEED: start`), the game runs again, the frame is no pause — and the game's clock *does not move* over it: not backwards (a reset is not a new run), not forwards by the reset's own duration |

## Known product issue on 8ebb8c0 (reported, not a harness failure)

The long-press picker's buttons cannot be pressed: `GameSpeedPicker` puts
`consumeTouches()` on its scrim, which consumes in `PointerEventPass.Initial`
before the buttons see the event (`GameControlsOverlay.kt`), so tapping `5x` or
CANCEL does nothing and the picker stays up. `check.sh` reports it as
`speed/picker-choice` with the minimum reproduction and then puts 5x in force
through the pause menu's own chip, so the engine's fast-forward semantics are
still measured.

## Measured

The table below is from the legacy egui host (`android/out/susanoo.apk`,
`c9e62df0fea30f57203cc9b3bc03e422050e92b899d2624a2c54f4348e2f51b0`), kept as the
probe's own evidence: the probe and the fast-forward semantics are the same on
the Compose host, and the chip selection changes only how the multiplier is
chosen. `emulator-5554`, GLES on SwiftShader (the project AVD), host shared with
a second emulator; `SPEEDS="2 3 5" tests/speed/check.sh` (the legacy egui run), 8 s
windows after a warm-up, 96 checks, 0 failures. `steps/s` and `tiles/s` are per second of **host** time,
`drawn/s` is `Graphics.average_frame_rate`, `clock` is `System.uptime` against
`Time.now`, `delta` is the last `Graphics.delta`.

| window | steps/s | drawn/s | tiles/s | `mu`/s | clock | last `Graphics.delta` |
|---|---|---|---|---|---|---|
| 1× (multiplier 2) | 28.2 | 29.4 | 2.82 | 60.0 | 1.00× | 29 360 µs |
| **2×** | **80.0** | 28.3 | **8.00** | **119.9** | **2.00×** | 23 µs |
| back to 1× | 28.7 | 28.7 | 2.87 | 60.0 | 1.00× | 31 511 µs |
| 1× (multiplier 3) | 28.6 | 28.7 | 2.86 | 60.0 | 1.00× | 29 810 µs |
| **3×** | **119.6** | 28.2 | **11.96** | **179.8** | **3.00×** | 26 µs |
| back to 1× | 28.6 | 28.6 | 2.86 | 60.0 | 1.00× | 57 223 µs |
| 1× (multiplier 5) | 28.2 | 27.9 | 2.82 | 60.0 | 1.00× | 63 220 µs |
| **5×** | **199.8** | 28.0 | **19.98** | **299.3** | **5.00×** | 19 µs |
| back to 1× | 27.4 | 25.8 | 2.74 | 60.0 | 1.00× | 34 373 µs |
| pause, then resume (at 1×) | 28.1 | 27.5 | 2.81 | 60.0 | 1.00× | 34 029 µs |
| Home, then back (at 1×) | 34.4 | 33.9 | 3.44 | 60.0 | 1.00× | 54 309 µs |
| F12 reset (at 1×) | 27.1 | 26.6 | 2.71 | 60.0 | 1.00× | 32 920 µs |

The reset's own clock line: `up` 81.318 → 81.916 s across it (the scripts
restarted, the run — and so its clock — did not).

Read it as: the multiplier is spent on the *steps* (80, 120 and 200 steps a
second for 2×, 3× and 5× — `frame_rate × multiplier`), the pictures stay at what
this emulator's software GL can present (~28 fps for the fixture's 640×480
frame, whatever the multiplier), the game's own clock follows the steps, and the
host's clock does not. At 1× the same emulator presents ~28 fps and therefore
steps ~28/s: the limiter asks for 40 and presentation costs more than one
frame's budget. 1× is presented, never skipped, so that ~28 is the machine, not
the engine — which is why the checks compare steps to pictures there instead of
to a constant.

Before the change that made this work (`graphics_host::update_step` skips the
*presentation* of a fast-forwarded frame; `shared_host::game_time` is the game's
clock), the same emulator measured, from the same probe's lines:

| window | steps/s | `mu`/s | last `Graphics.delta` |
|---|---|---|---|
| 1× | 40.3 | 0.00006 | 0.017–0.033 (read as seconds) |
| 5× | 24.6 | 0.00006 | 0.038–0.049 |

— the multiplier made the game *slower* (every frame still paid a full
presentation), and Infinite Fusion's delta-driven animation was frozen at any
speed because `Graphics.delta` counted seconds where the game divides by a
million.

## What is not here

- **The user's device.** The emulator's presentation rate (~21 fps for this
  fixture, SwiftShader) is not the Thor's; a hardware GPU presents at the
  panel's rate, so the pictures there will be at ~60/120 fps while the steps run
  at the multiplier. The *semantics* — steps at the multiplier, pictures at the
  display, the game's clock at the multiplier, `Time.now` untouched — are what
  these checks pin down, not the absolute frame rate.
- **A real game.** Running Infinite Fusion on the emulator is off limits for
  this fixture; `probe.rb` copies its walk arithmetic (12.8 quarter-pixels a
  frame at 40 fps) and its `delta_s` unit instead, and the scripts were read,
  not run.
- **Games that time themselves with `Time.now`, `Process.clock_gettime` or
  `File.mtime`.** Those stay the host's real clock (they have to: saves,
  network, logs, the RTC), so such a game's own pacing does **not** speed up
  under fast-forward, and no engine-side change can make it without breaking
  what those clocks are for. Infinite Fusion's *walk* is frame-driven, so it
  does speed up; its *delta-driven* animation (`Graphics.delta`) speeds up with
  the game's clock.
- **A device too slow for the multiplier.** The frame after `SKIP_FLOOR`
  presentations in a row is always presented, so a game whose steps cannot keep
  up with 5× still shows a picture (~15 fps at 200 steps/s) instead of freezing;
  the checks do not drive a machine into that corner.
