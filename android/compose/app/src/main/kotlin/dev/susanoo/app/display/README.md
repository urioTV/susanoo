# The second screen (Compose)

In **Settings → Second screen**, Auto uses a usable non-default display and
Single leaves it alone. `LauncherActivity` shows the passive Susanoo backdrop;
`GameActivity` shows the same backdrop while loading and swaps it for
`GamePanelControls` once the game draws. Both use `SecondScreenController`.
The Presentation has its own composition, so `SecondScreenPanel` explicitly
installs the shared Susanoo pixel theme and Terminus typography.

- `SecondScreenPolicy` owns mode, foreground, phase, attachment generations,
  pad placement, and retry backoff (2, 5, 15, 60 and 300 seconds).
- `SecondScreenController` adapts the policy to `DisplayManager` and selects a
  candidate using `DisplayChoice`. A Presentation becomes live on first
  pre-draw. Display changes or returning to the foreground can retry sooner.
- `SecondScreenPresentation` owns the Compose tree and is non-focusable, so
  hardware keys and sticks still target the main Activity.
- `PanelLayout` lays out control rows with wrapping and divides the panel if
  the on-screen pad moves there (left/right on wide panels, top/bottom on tall
  panels). Losing the panel returns the pad to the main game window.
- `GamePanelControls` shares the live game state and routes input through
  `GameControls`. It offers Pause/Resume, direct speed choices, Keyboard,
  Shift/Q/W, held per-game Extra Keys, and Show Pad/pad placement. The
  long-press speed picker follows the pad. A shortcut held on both displays
  isn't released until both fingers let go.

In `android/compose`, run `gradle :app:testDebugUnitTest` for the JVM tests of
layout, policy, display choice, and input. For device validation, compare
library and boot backdrops, run the game with the pad on each display, and
check pause/resume, keyboard, a held shortcut, speed selection and a long
press on `>>`. Check Home/resume and screen removal separately; the game
must keep its main surface and hardware controller focus.
