# On-screen gamepad

The pad's layout, geometry and behaviour are specified here, because a stored
layout is data a player owns: the fractions, sizes and wire codes below must keep
their meaning or a saved pad moves under the player's fingers.

Every shape is drawn by this project (`controls/PadRender.kt`); no artwork is
taken from anywhere.

## Status and code map (Android-only tree)

The on-screen pad is a **Kotlin Compose** component of the one Android app. The
Rust pad and its egui editor were removed with the engine-only cutover; the
sections below are the specification both were written against. Their
`susanoo_*`, `overlay.rs` and `crate::android` names are the old Rust
implementation: read them for the rule, and find the current code here.

| Part | Current code | State |
|---|---|---|
| Layout model, presets, `PadState` (multi-touch, sticky D-pad, slide-off, analog) | `android/compose/app/src/main/kotlin/dev/susanoo/app/controls/`: `PadLayout.kt`, `PadState.kt`, `PadPresets.kt`, `PadKeys.kt`, `PadSnap.kt` | JVM tests in `android/compose/app/src/test/…/controls/`; not run for this file |
| Drawing and pointers | `controls/OnScreenControls.kt` (`OnScreenControls`, `ExtraKeysBar`) | Compose; **not placed on the game screen** (`EngineScreen`'s `padSlot` is empty) |
| Editor (drag, add, remove, copy, paste, undo) | `controls/PadEditor.kt`, `ControlsSettingsScreen.kt`, `EditorControllers.kt` | reachable from the launcher's Controls screen (`launcher/ControlsScreen.kt`) |
| Auto-hide when a physical pad is used | `controls/PadVisibility.kt` (`PhysicalPadMonitor`) | JVM tests |
| Physical pad into the engine | `engine/kotlin/dev/susanoo/app/engine/GameActivity.kt` → `EngineHost.padButton`/`padAxis` → `EngineBridge.nativePadButton`/`nativePadAxis` (`crates/susanoo-app/src/engine_jni.rs`) | wired in source; **no device or emulator run recorded in this file** |
| Haptic tap | `controls/ControlsSession.kt` raises `ControlsEvent.Haptic` | **the host does not vibrate yet**: no caller of `VibrationEffect` exists |
| Fast-forward picker | `engine/kotlin/.../EngineScreen.kt` (`FastForwardPolicy`), `GameActivity` → `EngineHost.setSpeed` | wired in source; the tap/long-press gesture below is not implemented in Kotlin |
| Second screen's pad placement | `android/compose/app/src/main/kotlin/dev/susanoo/app/display/` | JVM policy tests; **not wired** |

## Layout model

Two independent grids, each `3 columns × 6 rows` (`GamepadConfig.GRID_COLS/ROWS`,
`GRID_SIZE = 18`). Slot index is `row * 3 + col`.

- cell size: `42 dp`
- cell margin: `6 dp`
- grid step: `2 * 6 + 42 = 54 dp`
- full D-pad span: `3 * 42 + 4 * 6 = 150 dp`

The D-pad occupies a 3×3 footprint centred on `dpadCenterSlot` (default `13`),
whose slots are hidden in the grid.

### Default right grid (`getDefaultGridSlots`)

| Slot | row,col | Keycode | Key | Background | Text |
|---|---|---|---|---|---|
| 10 | 3,1 | 111 | `ESCAPE` | `#AEB3BE` | `#1E242B` |
| 12 | 4,0 | 52 | `X` | `#FFFFFF` | default |
| 14 | 4,2 | 66 | `ENTER` | `#637CA8` | `#FFFFFF` |
| 16 | 5,1 | 54 | `Z` | `#FFFFFF` | default |

### Default left grid (`getDefaultLeftGridSlots`)

| Slot | row,col | Keycode | Key |
|---|---|---|---|
| 3 | 1,0 | 57 | `MENU` |
| 6 | 2,0 | 45 | `TAB` |

D-pad footprint: slots `12,13,14,15,16` around centre 13 (rows 3–5).

## Button sizes

`GamepadConfig.normalizeButtonSize` → 4 buckets, `Gamepad.gridButtonScale`:

| Constant | Value | Scale |
|---|---|---|
| `BUTTON_SIZE_SM` | 0 | `0.8095238` (17/21) |
| `BUTTON_SIZE_MD` | 1 | `1.0` |
| `BUTTON_SIZE_LG` | 2 | `1.2857143` (27/21) |
| `BUTTON_SIZE_XXL` | 3 | `1.7142857` (36/21) |

All default to `MD`.

## Button rendering

`GamepadButton` has two shapes, chosen by `setCircularStyle`.

### Circular (`drawCircularControl`)

With `m = min(width, height)`:

| Shape | Radius | Fill alpha idle | Fill alpha pressed |
|---|---|---|---|
| outer | `0.45 * m` | 0.25 | 0.38 |
| inner | `0.4278261 * m` | 0.55 | 0.75 |

Pressed also scales the whole control: `0.93` (opaque style) or `1.08`
(transparent style), around the centre.

### Rectangular

Rounded rect inset by `3 dp` (`1 dp` shadow offset + `2 dp` blur), stroke
`1 dp`, corner radius ratio `0.26190478` (≈ 22/84). Pressed darkens the fill.

### Theme colours

| Constant | Value |
|---|---|
| `LIGHT_BUTTON_BG` | `#FFFFFF` |
| `LIGHT_BUTTON_TEXT` | `#666666` |
| `DARK_BUTTON_BG` | `#3F3F3F` |
| `DARK_BUTTON_TEXT` | `#C4C7C5` |
| `ACTIVE_MODE_BACKGROUND_COLOR` | `#00000000` |
| `ACTIVE_MODE_FOREGROUND_COLOR` | `#FFFFFFFF` |
| text size | `14 sp` |
| circular icon size | `22 dp` |
| rectangular icon size | `20 dp` |

## D-pad rendering (`GamepadDPad.drawGridDPad`)

Five cells on a `54 dp` step: up `(1,0)`, left `(0,1)`, centre `(1,1)`,
right `(2,1)`, down `(1,2)`. Directions are a bitmask:
`UP=1, DOWN=2, LEFT=4, RIGHT=8`.

Each cell (`drawCell`):

- inset `max(2 px, 2 dp)` on every side,
- fill `#FFFFFF` (light) or `#3F3F3F` (dark); active direction → darkened,
- corner radius `0.26190478 * cell`,
- stroke `1 px`, `#AAFFFFFF` when active, `#55FFFFFF` otherwise,
- chevron: triangle, half-size `0.14 * cell`, apex offset `1.6 * half-size`,
  filled with `#404040` (light theme) or `DARK_TEXT_COLOR`.

## Special actions

Negative keycodes are launcher actions, not keys:

| Constant | Value | Meaning |
|---|---|---|
| `ACTION_TOGGLE_KEYBOARD` | -1001 | show/hide soft keyboard |
| `ACTION_TOGGLE_FAST_FORWARD` | -1002 | fast-forward toggle |
| `ACTION_TOGGLE_AUTO_PULSE` | -1003 | auto-fire toggle |
| `LEGACY_ACTION_FAST_FORWARD_HOLD` | -1004 | legacy hold-to-FF |
| `LEGACY_ACTION_PAUSE_MENU` | -1005 | legacy pause menu |
| `LEGACY_ACTION_TOGGLE_CHEATS` | -1006 | legacy cheats |
| `ACTION_TOGGLE_ONLINE_TRANSLATION` | -1007 | translation toggle |

They render as icons instead of text.

## Global settings

| Setting | Range | Default |
|---|---|---|
| scale | 30–135 % | 100 % |
| opacity | 0–80 % | 80 % |
| vibration | on/off | on |
| diagonal movement | on/off | off |
| gesture movement | on/off | off |

Tapping cycles opacity; scale is clamped by `clampScale`.

## Free layout (second mode)

`FreeGamepadConfig`: up to 21 controls, each with normalised `x`, `y`
(fractions of the surface), exact size, colour, opacity and label
(max 6 chars). Defaults: button `54 dp`, D-pad `140 dp`,
opacity `1.0`, colour `#303238`, text `#DEDEDE`. Separate data for
landscape and portrait.

Free-mode actions are strings: `$toggleFastForward`, `$susanooAutoPulse`,
`$susanooKeyboard`, `$susanooTranslation`.

### What the fractions are measured on

`x` and `y` are fractions of the **whole gameplay surface** (the window's safe
area, in dp), not of the part of the screen the controls happen to sit in. That
is what the presets were authored against and what the pre-Compose build used
(`TouchPad::surface` was the window in dp). Measuring them on a smaller box —
the strip below the 4:3 picture in portrait — keeps the fixed diameters but
shrinks the distances between centres, and the Enter/Z/S/Back cluster of the
portrait preset ends up drawn on top of itself. The Kotlin host keeps the whole
surface (`GameControlsLayout.pad`), and the pad claims a touch only on a drawn
zone, so the picture still receives every other touch.

In landscape the pad's surface is the whole safe area, as it always was, and the
Extra Keys bar sits along the bottom of it and takes its own touches first; in
portrait the surface is the whole window, picture included, and the
built-in portrait fractions put their controls below the picture on a
phone-shaped window (the pre-Compose build had the same property; a nearly
square portrait window lets the picture reach the controls' band there too).

## Touch zones (Susanoo's rules)

The drawn circle and the touch zone are separate. `FreePad::hit` resolves a
point in three passes:

1. **A drawn control.** The nearest centre wins; an exact tie goes to the lower
   index, so the answer never depends on the order in `controls` or on the
   paint order. A drawn button therefore always beats a zone grown around its
   neighbour.
2. **A grown touch zone.** The point closest to a zone's own centre, as a
   fraction of that zone's radius, wins (again the lower index on a tie).
   That is the deterministic answer when two grown zones overlap.
3. **The D-pad**, with the same grown-zone rule.

Stroke widths are written in dp, as the legacy renderer's points were, and
converted with `dp.toPx()` when drawn: a `DrawScope` measures in pixels, so a
stroke left in raw pixels is 2.4 times thinner at 390 dpi (the device
side-by-side measured the ring at about half the legacy's ink before the
conversion).

The **drawn** circle is the authored diameter inset by
`max(4 % of the diameter, 0.75 x stroke)` (the rule the Rust renderer and
`controls/PadRender.kt` share), stroked at `0.75 dp` (`0.9 dp` pressed, never
below a pixel). The stroke therefore sits *inside* the authored size, which is why two
buttons exactly one diameter apart read as separate. Hit testing keeps using
the authored diameter, so a press never has to hit the visible line.

A control's touch radius is
`max(drawn radius, 24 dp)` — a 48 dp target whatever the scale slider says —
but capped at the distance from its centre to the nearest drawn circle (a
neighbouring button or the D-pad), and never smaller than its own drawing. So
a 40 dp button at 30 % still has a 48 dp target when there is room, and never
steals a press aimed at a button that is visibly next to it. The D-pad follows
the same rule.

Pressing is not the same as holding. A pointer keeps what it holds until it
leaves `1.35 x` its touch radius (`HOLD_SLACK`), switches at once to a button
whose *drawn* circle it crosses, and presses again when it comes back onto a
zone after having left one. A finger resting on an edge therefore cannot tap a
key over and over, and a slide off and back is two transitions, not a stuck
state.

Multi-touch is per pointer: each pointer carries its own D-pad direction, the
mask that reaches the engine is their union (rebuilt on every change), and each
control counts its fingers, so lifting one of two fingers from a button does
not release it. Directions around the D-pad centre use a smaller dead zone
(0.10 vs 0.12 of the radius) and need the other axis to lead by 0.08 before the
held direction changes axis.

Losing the focus, going to the background, opening the pause menu or a cancelled
touch releases every pointer and key. The pad learns a new density from the
window (`ScaleFactorChanged`) as well as the size, so a rotation does not leave
touch coordinates measured against the old surface.

### The editor's preview

The editor never measures a layout on its own preview box. It draws a
**miniature of a phone surface** — the legacy virtual surface, 415x923 dp in
portrait and 923x415 in landscape — on a box letterboxed to the screen's aspect,
with `draw_scale = presets.scale * min(box / virtual)` (`PadPreviewGeometry`,
`app.rs::pad_preview`). A button therefore keeps its size relative to the screen
it will be played on instead of growing to the box's dp size, and the selection
ring is the accent ring the Rust editor drew.

### The editor's orientation and the inline settings section

The editor opens on the **device's** orientation: held portrait it shows the
portrait miniature (the legacy capture 06), and only a layout the player picks
by hand overrides the device from then on. The launcher's settings list shows
`PadSettingsSection` instead of the whole editor: the framed 210 dp settings
preview of the legacy captures (05/12), then the compact preset, D-pad style,
scale, opacity and haptics rows and an `EDIT LAYOUT` button. The section has no
scroll of its own and no title of its own, and it only edits the draft — the
launcher or the editor writes the file.

### Inert under pause

While the pause overlay is up the pad stays drawn, dimmed (the legacy captures
show it that way), and becomes inert: it claims no touch (`padClaimsTouch`, so
the pause window is the only pointer target) and it is hidden from
accessibility. A screen reader must not reach a pad that cannot be pressed, and
a device test must not read the inactive nodes as the live ones: the nodes
missing from a dump during the pause are the modal pause window, by design.

### Direction nodes for a harness

The D-pad's hit region for a direction is a wedge, which no rectangle describes
exactly. Each of the four directions is also a semantic node
(`game-controls-dpad-up`/`-down`/`-left`/`-right`) with the stable square that
states it truthfully: a quarter of the D-pad's diameter across, centred half a
radius out along the direction's axis. Its centre resolves to that direction,
the four do not overlap, and the nodes take no pointer input — they are
semantics for a test or a screen reader, never a second touch consumer. The
whole pad keeps its `Directional pad, <style>` description and its direction
state. The SHOW PAD button keeps a 24 dp margin from the safe area's
bottom-right corner (the harness may convert it with the density it reports).

### A layout that does not fit

Positions and sizes are the layout's own, but a screen can be too small for them
(a short window, a square-ish second screen, a hand-edited layout authored on a
bigger screen). The pad then draws every item **uniformly smaller** by the
smallest factor that keeps all drawn circles apart (`FreePad::fitFactor` in
`controls/PadLayout.kt`): centres never move, the relative sizes are the
layout's own, and the factor is computed at 100 %, so the player's scale slider
still makes the pad bigger if that is what they asked for. The stored layout is
never rewritten, never migrated and never silently repaired; the editor's
snapping and its refusal of a drop that would overlap keep working on the
authored sizes, and Reset restores the built-in layout of the slot. The D-pad
takes part in the same test: an *accidental* overlap with a button is what the
fit removes, while the D-pad's grown touch zone may still surround a button's
edges — a drawn button always wins the hit test (see above).

## Presets and the keys they cover

Susanoo stores thirteen slots. The first twelve are the built-in presets, in
their established order, so no layout a player edited is moved or overwritten.
The thirteenth (`FULL_PRESET_INDEX`) is Susanoo's own layout with every key RGSS
reads:

| RGSS action | Key | Built-in default | Susanoo's full layout |
|---|---|---|---|
| A | Left Shift | — | `Shift` |
| B | X / Esc | `Back` (X) | `Back` (X) |
| C | Enter / Space / Z | `Enter`, `Z` | `Enter`, `Z` |
| X | A | `A` (landscape only) | `A` |
| Y | S | `S` | `S` |
| Z | D | `D` (landscape only) | `D` |
| L | Q | — | `Q` |
| R | W | — | `W` |
| directions | arrow keys | D-pad | D-pad |
| launcher | — | `>>`, `KEY` | `>>`, `KEY` |

The full layout uses 54 dp buttons on both orientations, spaced at least 8 dp
apart on a 384 dp wide phone and at least 8 dp from the D-pad, so the 48 dp
targets fit without overlapping. Its landscape and portrait forms follow the
orientation until the player edits it; an edited preset is used as-is, as
before. The built-in landscape layout stays slot 1 and the built-in portrait
layout is still what an untouched slot 1 shows in portrait.

`Alt` (Android `LALT`) is offered by the editor but RGSS does not bind it; it
is the engine's own fullscreen modifier, not a game key. `Menu` is **not**
offered: Android's `KEYCODE_MENU` has no scancode the engine can read, so the
picker no longer lists a button that could only do nothing (old files that
contain it still load). `Esc` from the pad is sent straight into the engine's
key state as RGSS B; it never opens Susanoo's pause menu, which listens for the
window's own Escape event or the separate system-Back event instead (see
`docs/android.md`).

The editor's names (`Esc`, `Shift`, `Alt`) used to parse to `Key(0)`, a dead
button labelled `?`; `PadKey::from_name` now accepts both the short names the
picker shows and the long ones (`Escape`, `ShiftLeft`, `AltLeft`) that control
files use.

## Parity scope in Susanoo

Delivered first (the pad a player actually sees):

1. default grid layout, exact geometry and colours,
2. D-pad with chevrons and direction bitmask,
3. circular and rectangular button rendering with pressed states,
4. key mapping incl. the four special actions,
5. scale and opacity.

Follow-ups: free layout, edit mode (drag & drop, drop targets), the three
D-pad styles (grid / free cross / joystick), analog output, gesture movement,
physical-controller badges, 12 stored presets.

## Game controller

The physical pad is a separate source from the on-screen one, and it feeds the
engine's own controller table rather than the keyboard. In the Android-only tree
the key and motion events come to `GameActivity`, which forwards them through
`EngineBridge`. The native rules that decide what a key or a motion is
(`crates/susanoo-app/src/pad_source.rs`, which `engine_jni.rs` calls) are the
reference below. The mapping:

- In the game, mkxp-z reads A, B, X, Y, the shoulders, the D-pad and the left
  stick through its own bindings. Start is sent as B, the key RPG Maker's menu
  is on.
- In the launcher, D-pad and left stick move focus, A activates, B goes back,
  Start or Y opens the settings, and LB/RB switch Library and Favorites.
- Bindings are fixed for now: no remapping of a physical pad yet.

How a press becomes a button: a key no keyboard has (`ANDROID_BUTTON_*`)
proves the device is a pad, and only then are its arrow keys the D-pad and its
motion events the left stick — so a keyboard's arrows still type with a
controller attached. Repeated presses and repeated releases are idempotent (one
press is one down, one up), a stick only reports itself as "used" once it is past
the engine's own deadzone (`JAXIS_THRESHOLD`), and Android's system Back stays
its own event: never RGSS B, never a pad button.

The connected pad's name was shown in the earlier egui library's status bar
(`PAD: <name>`, or `NO CONTROLLER`); the Compose launcher does not show it. The
engine's log still gets the pad's arrival and departure events.

**The on-screen pad steps aside.** A new use of the physical pad (a mapped
button that was not already down, a D-pad press, or the stick crossing out of
its deadzone) hides the full on-screen pad on whichever screen draws it. The
system controls stay — pause, the speed row, the keyboard, the panel's extra
keys — and so does a way back at any time: `SHOW PAD` on the panel, and the
pause menu's *Show pad* on a single screen. A hot-plug, an unmapped button, a
repeat of a held button, a stick that is still pushed and drift inside the
deadzone hide nothing. Bringing the pad back by hand shows it at once and is
not a permanent switch: the next genuinely new use hides it again, so a player
holding the pad can keep the glass one up without losing the automatic rule. A
new game starts with the pad up (`susanoo_core::pad_visibility`).

The checks that use a virtual gamepad (buttons, D-pad, stick, hot-plug) are
described in `docs/android.md` (*Game controller*) and `tests/pad/README.md`.
They were written for the earlier build; this file does not record a run of them.

## Touch feedback and latched actions

The Controls screen has a persistent **Haptic feedback** switch (on by default,
including for older preset files). When a touch produces new key-down
transitions (including new D-pad directions during a slide, not release, not
unchanged movement, not a second finger on an already-held key) and haptics are
on, `ControlsSession` emits one `ControlsEvent.Haptic`, once per touch event.

**Not done:** nothing in the Kotlin host turns that event into a vibration yet.
The earlier Rust build called `MainActivity.vibrate(12)` through JNI, a one-shot
`VibrationEffect` with the default amplitude; that activity is gone with the
NativeActivity shell. A vibration needs a host caller of the same kind, and until
it exists the device gives no feedback for this switch. Physical vibration has
never been checked on a device.

Pressed controls gain a visible fill. Latched actions use the amber accent
until switched off: fast-forward also changes its label to the configured
multiplier (**5×** when the player chose 5×, the default **3×**). The keyboard
indicator follows the host's soft-keyboard state: the Kotlin host asks for the
keyboard through `GameActivity`'s IME request (the earlier build used winit's IME
events). These indicators are separate from finger-down state. Fast-forward is
also available in the editor's key/action picker.

### Fast-forward: tap toggles, hold chooses

> **Design, not the current Kotlin behaviour.** The Kotlin pause overlay
> (`EngineScreen.kt`) offers the multipliers from `FastForwardPolicy` as a list,
> and `GameActivity` applies one with `setSpeed`. The two gestures below are the
> earlier Rust build's (`susanoo_core::speed::HoldGesture`); they are not
> implemented in the Kotlin host.

The `>>` button carries two gestures, told apart by a timer, not by the release
alone:

- a **short tap** turns fast-forward on (the configured multiplier) or off
  (1×),
- a **long press** (500 ms) opens the multiplier picker — 2×, 3×, 4×, 5× — and
  toggles nothing. The picker opens while the finger is still down: the
  overlay's frame hook ticks the press, so nothing waits for the release.
  Closing it without a choice (Back, Escape, a tap outside, losing the focus or
  the surface) changes nothing.

The second screen's panel does not have the two-meaning button: its speed row
is five buttons, `1x` `2x` `3x` `4x` `5x`, the one in force filled in, so every
speed is one tap and no long press. `1x` turns fast-forward off and keeps the
remembered multiplier; `2x`..`5x` remember that multiplier *and* turn
fast-forward on at it at once. The row wraps onto a second line on a narrow
panel instead of squeezing itself (each button keeps 48 points), and it stays on
the panel when a physical pad has hidden the on-screen one — the speed is the
one control a player with a controller still changes from glass.

Only the multiplier is remembered (`settings.json`, `fast_forward_multiplier`);
the on/off state is momentary and every game starts at 1×. Choosing a
multiplier while fast-forward is on re-paces the engine immediately. The
button's label, the panel's `1x`/`Nx` row and the engine's real rate all read
one shared state (the earlier `crates/susanoo-app/src/speed.rs`, now gone; the
engine's pace is `nativeSetSpeed`), so the main screen and the second screen
cannot disagree. The picker is modal: while it is up no pad
key and no panel button reaches the game, so the finger that opened it cannot
also press a control.

## Platform note

During play the pad is part of the game's own Activity (`GameActivity`, process
`:engine`): Compose draws the controls over the engine's `SurfaceView`, and the
engine draws only the picture. The earlier build drew the pad into the game's
frame from an overlay hook before the swap; that hook is gone with the window
loop.

## Build and insets

How the APK is built, signed and installed is in **[android.md](android.md)**,
the canonical reference; this file does not repeat it.

The host applies the window's safe-drawing insets (`WindowInsets.safeDrawing`,
as `EngineScreen` and the launcher do), so a cutout or a system bar does not
cover the overlays. How the in-game pad is laid out under the insets is not
checked for the Kotlin host; the earlier NativeActivity layout is described in
`docs/android.md`.

### Orientation

The stored data keeps landscape and portrait separately; the preview picks
`FreePad::for_orientation` from the surface aspect ratio. An untouched built-in
follows the orientation; an edited preset is used as it is in both. A layout
drawn in the "wrong" orientation (or on a surface it was not authored for) is
fitted smaller rather than left overlapping — see *A layout that does not fit*.

## Status

Source-level status; nothing here is a device or emulator result.

- Layout model with the stored fractions and sizes, both orientations:
  `controls/PadLayout.kt`, JVM-tested. The D-pad styles are `DpadStyle` in
  `controls/PadPresets.kt`.
- Multi-touch state (sticky D-pad, slide-off release, analog vector, per-pointer
  directions): `controls/PadState.kt`, JVM-tested.
- Presets: thirteen slots including the Shift/Q/W one, copy, paste, reset, and the
  v1 file (`controls/PadPresets.kt`), JVM-tested.
- Editor: drag, snap, add, remove, copy, paste, undo (`controls/PadEditor.kt`,
  `PadSnap.kt`), JVM-tested; reachable from the launcher's Controls screen.
- Rendering of the pad and the Extra Keys bar: `controls/OnScreenControls.kt`
  (Compose) over the engine's `SurfaceView`, with the drawing geometry
  (`controls/PadRender.kt`: the outlined circles, the rounded-cross D-pad with
  outlined chevrons, the grid and the stick) ported from the pre-Compose
  renderer, pinned by `PadRenderTest`, and checked numerically against the
  legacy captures (circle diameters, D-pad extent). Labels are Terminus
  (`launcher/PixelTheme.kt`), as the legacy pad's were. JVM-tested; not looked
  at on a device in this change.
- The pad editor: `controls/ControlsSettingsScreen.kt` in the legacy `EDIT PAD`
  layout and pixel theme, with the miniature preview and the slider in
  `controls/PadEditorWidgets.kt`; `PadEditorTags` names every control.
- Physical pad: classified natively and forwarded through the engine's JNI
  (`nativePadButton`/`nativePadAxis`); auto-hide in `controls/PadVisibility.kt`.
- Fast-forward: the engine's pace is set through `nativeSetSpeed`; the picker is
  in `EngineScreen.kt`.
- Soft keyboard for games that ask for a name: `GameActivity`'s IME request.
- Per-game keyboard shortcuts: the model and editor are Kotlin
  (`controls/Shortcuts.kt`); the delivery path is described in `docs/shortcuts.md`
  and is not wired to the pad yet.

## Still missing

- the Kotlin host does not vibrate for the haptic event
- drop targets and snapping in the editor (buttons move freely in the Rust
  design; the Kotlin editor snaps, see `PadSnap.kt`)
- gesture movement and floating analog
- physical controller remapping and badges (the mapping is fixed; a *shortcut*
  can already take a face or shoulder button over, `docs/shortcuts.md`)
- auto-pulse and online translation (they need services Susanoo does not have)
