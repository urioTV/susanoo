# The pause, on the emulator

The pause is the Compose overlay stopping the *game*, not just drawing over it:
the engine is parked through `nativeSetGamePaused` at its next frame boundary
(`crates/susanoo-app/src/pause.rs`, `graphics_engine::pause_wait`),
`Graphics.frame_count` does not move, the audio callback writes silence without
advancing the mixer (so `Audio.bgm_pos` stands still instead of running on
muted), and the keyboard, the physical pad, the on-screen pad, the panel and the
soft keyboard all reach the overlay instead of the game.

Two fixture games make that visible from outside, with no real game and no save
file:

| file | what it is |
|---|---|
| `probe.rb` | `Graphics.update`'s loop: logs `PAUSE: tick fc=… bgm=… uptime=… taps=…` every 15 frames (0.375 s at 40 fps), plus `PAUSE: start` and `PAUSE: DONE`; `taps` counts Shift (`Input::A`), the key the check presses |
| `wait.rb` | the same around `Graphics.wait(40)`: logs `WAIT: wait 40 fc=… bgm=… uptime=…` after each round |
| `make.sh` | builds one of them into a folder: `Game.ini`, `Data/Scripts.rxdata`, and `Audio/BGM/pause.wav` generated as a plain 16-bit PCM tone by Ruby itself (no encoder, no game assets); 100 s at 8 kHz, long enough that `bgm_pos` cannot wrap during a run |
| `check.sh` | the scenarios below, driving the app on the emulator |

```sh
tests/pause/make.sh /tmp/PauseProbe pause     # needs Ruby (runtime/ruby-host/install/bin/ruby)
tests/pause/make.sh /tmp/WaitProbe  wait
```

## The checks

```sh
android/dev/install.sh                 # the Compose APK (debug build, debug extra)
tests/pause/check.sh                   # the pause probe
WITH_WAIT=1 tests/pause/check.sh       # plus the Graphics.wait probe
```

`check.sh` pushes the fixture and starts it by its device path through the
launcher's debug extra (`tests/android-ui/game.sh`), so it writes no library and
taps no card. Back opens the Compose pause overlay (`engine-pause`), whose
CONTINUE is the overlay's own button; the screen is read with `uiautomator dump`
(`tests/android-ui/uia.sh`). It then asserts from `logcat` and the screen:

| # | scenario | criterion |
|---|---|---|
| 1 | the game runs | `frame_count`, `bgm_pos` and `System.uptime` all advance (`bgm_moved=1`), and a key the game is given does move `taps` (or the input check below would prove nothing) |
| 2 | BACK opens the overlay, five seconds, keys pressed with it up (Shift = the probe's RGSS A, D-pad), BACK closes it | **no** `PAUSE: tick` between the engine's `pause: the host parked the game at its next frame boundary` and `pause: the host continued the game` markers, and the overlay's `engine-pause` tag comes and goes; `Δframe_count ≤ 2 × 15 + 2` across a pause of ≥ 4 s against `Δuptime` (the two probe lines sit at most one 15-frame tick either side of the pause); `Δbgm_pos < Δuptime / 2` (the position froze, it did not run on muted; the probe's ticks are frame-based, so on a slow emulator the bound follows the measured wall time, and the tone outlasts the probe so it cannot wrap); `taps` unchanged |
| 3 | CONTINUE is the overlay's own button, and the overlay owns its keys | the keys pressed with the overlay up (Shift, D-pad) never move the probe's `taps`; CONTINUE (the `engine-pause-continue` tag) logs exactly one continue marker and the overlay leaves; a later BACK opens the pause again instead of leaving the game |
| 4 | Android's Home with the overlay up, then back | the platform parks the game (`engine: the app went to the background`); the return brings the engine task back (run-as) and the same overlay is up (`engine-pause`); one BACK logs `pause: the host continued the game` and the overlay never logs a second park: it was still up. The foreground marker is `engine: the app came back to the foreground` |
| 5 | (`WITH_WAIT=1`) a pause inside `Graphics.wait` | no `WAIT: wait` line between the markers, `Δframe_count ≤ 2 × 40 + 2` (one 40-frame wait round either side) |

The engine's own markers are the important half: they are written where the
game is actually parked (`pause::set_host_pause`), so an overlay that only
*looked* open cannot pass. The old egui menu's nested pages (DOWN + ENTER into
Controls) do not exist in the Compose overlay, so that scenario is gone; its
ground — input never reaching the game, and one action continuing it — is what
scenario 3 checks instead.

## Known product issue on 8ebb8c0 (reported, not a harness failure)

With the pause overlay up and no keyboard shown, pressing a hardware key (e.g.
Shift) makes the soft keyboard appear (`ImeTracker … SHOW_SOFT_INPUT_FROM_IME`),
and the next Back only hides it, so a second Back is needed to resume. The
engine's `ImeRelay` BasicTextField stays composed/focusable and holds the input
connection while paused. `check.sh` waits for presentation, lets the IME own the
first Back (verifying the game kept running), hides a keyboard that appeared
under the overlay, and reports it as `pause/ime-under-overlay` — a product
failure with its minimum reproduction — while every engine-semantics check
(freeze, audio position, input swallowed, CONTINUE, reopen, Home,
`Graphics.wait`) still runs and passes.

## What is not here

- The macOS/desktop path (one window, no second screen): the same code runs, but
  this script drives the Android app.
- The second screen's panel while paused: the panel's pad stops sending game
  keys and its own PAUSE button still resumes, which is checked by unit tests
  (`dual_screen`, `overlay`) rather than from a script, because the panel needs a
  presentation display the AVD does not have.
- A physical controller's timing: the pad buttons are exercised by unit tests;
  there is no uinput pad in these scenarios (`tests/pad/` has one for the game
  pad itself).
- Fast-forward's limiter after a resume: the real behaviour (`no skipped frame
  after a pause`) is a unit test on `graphics_host`'s frame clock
  (`the_first_frame_after_a_pause_is_neither_late_nor_skipped`), not a
  stopwatch.
