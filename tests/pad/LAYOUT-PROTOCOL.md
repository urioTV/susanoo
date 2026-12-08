# On-screen pad: layout and hit protocol

Status: **offline part run** (stub and sample dumps, host only). **Emulator
part not run**: it needs `emulator-5554`, which belongs to the legacy-visual
worker, and no device was used for this protocol.

## 1. What the pad looks like to the tree (71b182f)

- Each button is a drawn circle. Its semantics box is the circle's bounding
  square (`(r*2)` dp, centred on the button), so the uiautomator bounds are the
  circle and `layout.py` measures circles exactly, not with a margin.
- The D-pad is one box whose drawn cross fits the square. Its four directions
  are nodes since ae2e704 (`game-controls-dpad-up|down|left|right`): squares that
  state each direction (centre on its axis), not drawn circles. They may meet
  at a corner; the rule is that no other direction square covers a centre.
- SHOW PAD sits at the 24 dp inset (24 x density / 160 px; 59 px at 390 dpi),
  on every density.
- The pad's touch zones are grown (48 dp) and are not in the tree.

## 2. Offline measurements (host, no device)

| Rule | Tool | Where it runs | Result |
|---|---|---|---|
| no two drawn shapes share area (circle–circle: centres nearer than the sum of radii; circle–box; box–box) | `layout.py overlap` | selftest 1b | all cases pass: touching circles, a D-pad corner outside the drawn circles, real overlaps are flagged |
| D-pad direction nodes nest in the D-pad, and do not overlap each other | `layout.py overlap` | selftest 1b | pass (`pad-ok`), overlapping subzones flagged (`pad-subzones`), subzone outside its D-pad flagged |
| safe margin, screen bounds, preset | `layout.py overlap` | selftest 1b | pass; the announced SHOW PAD sample is 20 px from the right edge (see §5) |
| z-order in the tree: a button is not hidden by a later shape (centre and 8 points at r/2) | `layout.py hit` | selftest 1b | the announced pad's 5 buttons pass; a button drawn under a later one is reported |
| planned launcher screens: icon-only star, no sort/view toolbar, count only while searching, menu chips, picker refresh | sample dumps | selftest 1d | pass |
| screenshot tolerance and orientation refusal | `visual.py compare` | selftest 1c, 2e | pass; the legacy captures match themselves, differ from each other, and a portrait/landscape pair is refused |
| legacy captures are the owner's, unmodified | `MANIFEST.sha256` | selftest 1c | 16/16 OK |

Reproduce: `tests/android-ui/selftest.sh` (about 40 s; the last line of its
output says whether everything passed).

## 3. Emulator part (NOT RUN; for the owner to schedule)

Run on `emulator-5554` only, after `android/dev/install.sh` (the Compose APK):

1. **Tree and bounds.** Open a game through the launcher's debug extra
   (`tests/android-ui/game.sh`), wait for `game-controls-root`, then
   `uiautomator dump` and save it. Run
   `python3 tests/android-ui/layout.py overlap <dump> --preset <Preset>` and
   `python3 tests/android-ui/layout.py hit <dump>`. Expected: both exit 0.
2. **Hit on the drawn circle.** For each button in the dump, tap its centre
   with `input tap` (the centre of its own bounds, never a fixed coordinate).
   After each tap, the button's `stateDescription` must read `Pressed` (or
   `Latched` for an action), and only that button's must. The engine's own
   `pad:` or key lines should name the same control in logcat (`susanoo:I`).
   A tap that changes another button's state is a z-order fault.
3. **Hit on the grown zone.** Tap 0.7 r from each centre, towards the
   neighbour (the 48 dp zone). Expected: the drawn button wins over the grown
   zone of its neighbour; a D-pad point wins only where no button is drawn.
   This is the behaviour the pad's commit describes (drawn button, grown zone,
   then the D-pad); it is the one thing the tree cannot show.
4. **Fit.** Repeat steps 1–3 with a short layout (a second screen or a
   landscape window), where `FreePad.fitFactor` shrinks the pad: centres must
   not move relative to the surface, and no circle may overlap.
5. **Pictures.** `tests/pad/check.sh` (its `pad-running` shot) against
   `tests/android-ui/visual/reference/pad-running.png` once a reference of the
   same game exists. Until then it is a named SKIP. The legacy look is in
   `visual/legacy/07-game-pad-portrait.png` and `15-game-pad-landscape.png`,
   but that game is PauseProbe, not PadProbe (see `visual/README.md`).

Evidence to keep: the dump, the logcat lines, the `layout.py` and
`visual.py` output, and `<name>-side-by-side.png`.

## 4. Tags requested (minimal)

Only what the tree cannot show today. Everything else is already measurable.

- `game-controls-dpad-up`, `-down`, `-left`, `-right`: one semantics node per
  direction, bounds = that direction's drawn arm (or its hit box). Without
  them the D-pad is one circle, which is conservative (it fills its box's
  corners, where the cross is empty), and subzone rules cannot run.
- Optional: `game-controls-pad-<control>` per button, if a stable id is
  wanted instead of the label (labels are unique today: `A`, `B`, `>>`).

## 5. Open issues

- The announced SHOW PAD (`game-controls-pad-hidden.xml`) sits 20 px from the
  right edge, which breaks the default 24 px margin. The rule is right; the
  sample or its placement needs the owner's decision (16 px passes).
- `picker-refresh` is planned and not yet declared in the real
  `LauncherTags.kt`: the selftest reports it as a named SKIP.
- No Compose screen has been compared with the legacy captures: those need
  the same fixtures and a device run (step 3.5 and `visual/README.md`).
- The rotation captures of the legacy product were taken by the legacy worker;
  the Compose landscape captures do not exist yet.
