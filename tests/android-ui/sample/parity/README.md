# Real dumps from the parity clone

Captured by the live lane on `emulator-5554` with the emulator-only clone
`dev.susanoo.app.parity` (run `/tmp/android-ui-5vvCWZ`, the check log in
`/tmp/susanoo-ui-parity/evidence/android-ui-check.log`), and the pause dump in
`/tmp/pausedumps`. They are unedited `uiautomator dump` files:

| file | screen |
|---|---|
| `pad-running.xml` | the running game with the on-screen pad (landscape 2404x1080) |
| `favourite-undone-favorites.xml` | FAVORITES after the star was pressed to clear it: the card is gone |
| `pause-primary.xml` | the pause window's primary page (the four legacy rows) |

The selftest reads them offline; they say nothing about a later build.

Later additions (the final parity run, `/tmp/susanoo-ui-parity-final/probe`):

| file | screen |
|---|---|
| `pad-running-portrait.xml` | the running game with the pad, portrait 1080x2404 (the probe's running tree) |
| `pause-paused-portrait.xml` | the pause window's tree over that game (the window's own nodes are smaller than the screen; the root is not) |
| `pad-crop-running.png`, `pad-crop-paused.png` | 200x200 crops around the `>>` control from the same pair of screenshots (3.5 KB and 3.0 KB); the outline is drawn about 45 px from the centre |
