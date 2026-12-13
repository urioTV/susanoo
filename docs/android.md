# Susanoo on Android

Susanoo is **one user-facing application**: one APK, one launcher icon and one
library. The same rule applies on desktop: no separately installed launcher
and engine applications. Internal helper/child processes are allowed; a single
OS process is not an architectural requirement. The Android process hosts the
egui library (`susanoo-ui`) and, once a game is picked, the engine in the same
window; nothing is downloaded at runtime. A short-lived private `:restart`
process returns to the library after a game has used the Ruby VM.

That shape is deliberate: Susanoo is the engine. The engine's classes, the
Ruby VM, the script runner and the frame cycle are Rust in this workspace;
the APK carries `libsusanoo.so` with the embedded WASI guest (the engine and
its CRuby 3.4 as one module), and the native CRuby 3.1 fork is a build-time
input for the development comparison engine only — a release APK contains no
native engine and no native CRuby (see *The native engine in a release APK*).

## Pieces

| Piece | Where | What it is |
|---|---|---|
| Launcher | `android/compose` | Kotlin/Jetpack Compose: the library, folder picker and settings; `LauncherActivity` is the launcher icon entry |
| Data | `android/compose/app/src/main/kotlin/dev/susanoo/app/data` | the Kotlin library, settings, session and scan stores (files under the app's `filesDir`) |
| Engine host | `engine/kotlin` | `GameActivity` in process `:engine`: the SurfaceView, the Compose start-up/pause/error overlay, input, IME and the window |
| Engine JNI | `engine/jni` (in `crates/susanoo-app/src/engine_jni.rs`) | the Rust side of that session: start, surface generations, input, polls |
| Engine | `crates/susanoo-app`, `crates/susanoo-scene`, `crates/susanoo-ruby` | the Rust engine: classes, VM, runner and frame cycle |
| Renderer | `crates/susanoo-render` | wgpu over Vulkan, then OpenGL ES, presenting into the platform window's `ANativeWindow` |
| Ruby | `runtime/ruby-android` | mkxp-z's CRuby fork, cross-built per ABI |
| Fonts | `runtime/fonts` | Liberation Sans and WenQuanYi Micro Hei with their licence |
| Build | `android/compose/build-apk.sh` | what `android/dev/install.sh` runs: Ruby per ABI, `libsusanoo.so`, SoundFont, then Gradle packaging |

## Flow

```
LauncherActivity (the launcher icon, separate process)
  └─ explicit intent: the game's device path
       └─ GameActivity (process :engine, not exported)
            └─ libsusanoo.so → the JNI session → the WASI guest's frame → wgpu
               presents into the SurfaceView (the release APK's game runtime; a
               development comparison build can run the native engine instead)
                 ├─ start-up overlay until the first *game* frame (nativeFirstFramePresented)
                 ├─ Back → the Compose pause menu, a real pause (nativeSetGamePaused)
                 └─ end or failure → the session reports ENDED/FAILED → the activity
                    finishes and the launcher, still alive, is resumed
```

The engine runs once per `:engine` process; returning to the library does not
restart the process. The launcher is a different process and is never killed by
a game: the two share one APK, one application id and one signing key. Library,
settings and saves stay in the app's `filesDir`, so nothing is migrated or
copied, and a game folder is never written to.

## The host tables

The guest carries the engine and the tables it hands its own Ruby VM; the
host's job is the device (surface, renderer, sound card, app paths) and the JNI
session. The native engine — a development comparison build's runtime — still
installs the same tables through `crates/susanoo-app/src/engine.rs`'s `install`.
There is no C ABI and no `susanoo-host.h` any more. The classes call
the host's Rust functions directly, and `crates/susanoo-app/src/engine.rs`'s
`install` hands `susanoo-ruby` the tables it needs once, before the VM starts:
the Audio, Input and Graphics modules, the Font registry, `Color`/`Tone`/
`Rect`/`Table`, the Bitmap store and the display classes
(`HOST_PLANES`, `HOST_SPRITES`, `HOST_WINDOWS`, `HOST_SCENES`,
`HOST_VIEWPORTS`, `HOST_TILEMAPS`). Each table is a Rust static of function
pointers with a `#[repr(C)]` packet (`crates/susanoo-app/tests/render_abi.rs`
pins the layouts).

The run in progress is `engine::EngineRun` (its sync state and its event loop,
kept in `engine.rs` and set by `startup_host.rs`). Window requests travel as
`window::Op` and are applied on the loop's thread, because that thread owns the
window; events travel the other way through `window::wait_event`, read by
`event_loop.rs`.

`overlay` runs on the render thread right before the swap. The renderer saves
and restores the state it needs around it.

`layout` lets Susanoo place the game image: in portrait the game sits at the
top, below the status bar, with the pad underneath; in landscape the engine's
centred placement is kept and the pad sits beside it.

## Input

RGSS **polls** the keyboard: each `Input.update` takes a snapshot and compares
it with the previous one. Upstream mkxp-z snapshots whatever is held at that
instant, so a tap whose press and release both fall between two frames is
never seen — and frames get long exactly when it hurts (a map loading, a
weaker phone).

Susanoo owns the key state instead (`crates/susanoo-app/src/input.rs`, logic
in `susanoo_core::key_latch`). Physical keys arrive from the window loop
(`window.rs`), the pad presses keys directly, and the engine's `keys` hook
takes one snapshot per `Input.update`. Each key
keeps a queue of state changes the engine has not seen yet and hands out one
per snapshot, so every tap is down for exactly one frame, and several taps
within one slow frame are replayed in order. There is no minimum hold time.

On the emulator, three `adb shell input tap` presses in a row (a few
milliseconds each) move a menu cursor exactly three places.

## Game controller

A physical pad is a first-class input: its buttons are the engine's own
controller table (never keys), its left stick is the engine's analog stick, and
its hot-plug names it in the launcher. `crates/susanoo-app/src/pad_source.rs`
is the one source; `docs/gamepad.md` has the mapping and the rules.

Android delivers a pad's buttons as *key* events, its stick as *motion*
events and a hat-only D-pad as *motion* axes, through the same window as a
keyboard and a finger, so the source answers three questions before anything
else sees the event:

- **Which device is it, and is it a pad?** A key no keyboard has
  (`KEYCODE_BUTTON_A`, `KEYCODE_BUTTON_START`, …) proves it, and so does a
  D-pad key that only a pad's source produces: the device is remembered as a
  pad, and from then on its motion events are the stick. A keyboard's arrows
  stay keys even with a controller attached. The activity's
  `InputManager.InputDeviceListener` is what says a pad exists at all
  (`SOURCE_DPAD`/`SOURCE_GAMEPAD`/`SOURCE_JOYSTICK`), and it is what names it
  in the launcher and reports the hot-plug. The per-press routing cannot ask
  the platform instead: Android hands input to the *native* input queue
  (`android-activity` reads it for winit), so a pad's events never reach the
  activity's Java dispatchers (`dispatchKeyEvent`/`dispatchGenericMotionEvent`
  are never called for this window), and winit does not expose the Android
  device id (`DeviceId`'s value is private). The missing source and the hat
  axes are restored by one small patch to winit's Android backend
  (`vendor/winit`, `SUSANOO.md` there): it re-emits `AXIS_HAT_X`/`AXIS_HAT_Y`
  as the D-pad keys they stand for and keeps a pad's D-pad key distinguishable
  from a keyboard's arrow. Reading the `AInputQueue` a second time is not an
  option — `android-activity` drains it for winit.
- **Which engine button is it?** `winit`'s key to the engine's numbering
  (`susanoo_input::codes::pad`), the numbers mkxp-z's bindings store.
- **Has this press already been reported?** Android repeats a held key and a
  driver can report one press twice (both the D-pad's keys and a hat); the
  edges are idempotent, so one physical press is one down and one up. Only the
  first report is a *new* use of the pad; a repeat is not, which is what lets
  `SHOW PAD` survive a button the player is still holding.

In the game, the engine reads the pad through `susanoo-input`'s bindings:
A = C (confirm), B = B (cancel), X = A, Y = X, shoulders = L/R, left stick and
D-pad = arrows (past half travel, `JAXIS_THRESHOLD`). Start is the one button
the engine does not bind, so `crates/susanoo-app/src/controller.rs` sends it as
Escape, which is B: RPG Maker opens its menu on B. `rgss_input.rs`'s snapshot
takes the buttons and the stick from the host (`MkxpzHostInput::devices`, kept
in `crates/susanoo-app/src/devices.rs`), filled by the `MKXPZ_EVENT_PAD_*`
events `window.rs` translates the pad's own events into. Android's system Back
stays its own `Event::Back`: it is neither RGSS B nor a pad button.

**The on-screen pad gets out of the way.** A *new* use of the physical pad (a
mapped button that was not already down, the D-pad, or the stick crossing out
of its deadzone) hides the full on-screen pad — on the main screen and, when
it is there, on the second screen's panel, which read the same
`susanoo_core::pad_visibility`. What stays is everything a finger may still
need: the panel's pause/speed/keyboard controls and extra keys, and a way
back at any time (`SHOW PAD` on the panel, the pause menu's *Show pad* on a
single screen). A device being plugged in, an unmapped button, a repeat of a
button already held, a stick that is still pushed and drift inside the
deadzone are not a new use and hide nothing. Showing the pad brings it back at
once; it is not a permanent switch — the next genuinely new use hides it
again, so a player can keep it up while the pad is resting in their hand and
still get it out of the way when they play. A new game starts with the pad up
(`susanoo_core::pad_visibility`). Losing the focus, going to the background, a
resize, a disconnect and the pause menu let go of everything the pads hold, on
the source's side too — a button believed to be down would swallow its next
press.

In the launcher, the pad becomes egui keys (`controller::nav_key`):

| Pad                 | Launcher action                                   |
|---------------------|---------------------------------------------------|
| D-pad, left stick   | move focus (arrow keys; the stick repeats)        |
| A                   | activate the focused widget (Enter)               |
| B (kbd Esc)         | back: close settings or a dialog (Escape)         |
| Start or Y          | open the settings (F1)                            |
| LB / RB             | Library / Favorites (PageUp / PageDown)           |

The focused widget has an outline (`theme::focus_outline`, drawn above every
layer), and the status bar names the pad (`PAD: <name>`, or `NO CONTROLLER`).
Egui only hands out focus on Tab and never scrolls to it, so Susanoo adds two
things: with nothing focused, the first D-pad press lands on the first game
(or on the first settings row), and a scroll area follows the focus
(`follow_focus`), centring the focused widget.

The library search matches every word, in any order, against the title and
the game's folder name, not the full path (every game shares
`/storage/emulated/0/Games`). A new search, section, sort or view starts the
list at the top.

**Touch targets and the way out of a search.** In the compact *desktop*
layout every button that matters under a finger is at least 48 points tall:
the toolbar (ADD FOLDER / SCAN / SETTINGS / GRID / LIST), the empty library's
SCAN LIBRARY and ADD FOLDER, the empty result's CLEAR SEARCH, and the folder
picker's X, UP, REFRESH, SELECT THIS FOLDER and CANCEL (the X is a 48-point
square, and picker rows are 48 points). The phone library has the same 48-point
floor for the header, tabs, search clear, cards, PLAY, star, move buttons and
sheet rows. The search box carries an X that appears only while the
search is non-empty; pressing it, CLEAR SEARCH, or Escape empties the search
**and takes the focus off the field**, so the soft keyboard goes away and the
arrows walk the cards again. A search that finds nothing therefore never traps
the player in a dead end.

**Compact settings scroll.** The settings screen is a full-screen area, so its
scroll area has to be bounded by the safe rect rather than by the area's own
`available_height` (which reaches past the bottom of the screen on Android).
Finger travel becomes wheel steps in `crates/susanoo-app/src/gui.rs`; one step
per 2% of the window height, and an upward swipe is a negative delta (egui's
positive delta moves the content down). Drag-to-scroll is off in the library,
settings and picker lists (`DragScroll::Never`): the wheel steps already carry
the gesture, and egui's drag would take the press from the row or card being
tapped. `a_finger_swipe_scrolls_the_compact_settings` in
`crates/susanoo-ui/src/app.rs` pins the swipe down headlessly.

**The soft keyboard after Back.** The system Back key hides the keyboard but
egui keeps the search field focused, so the "keyboard wanted" state does not
change and nothing would raise it again. A tap while the field keeps the focus
re-asserts the request (`App::keyboard_request` in
`crates/susanoo-app/src/window.rs`), so tap, Back, tap brings the keyboard
back. Android's `showSoftInput` is harmless when it is already up. The system
Back key has the same priority in `window.rs`: while the app wants text input,
the first Back only hides the keyboard and is spent (`ime_takes_back`), so it
never reaches the pause menu or a launcher layer; the next Back navigates.

In a game, F1 does nothing on Android: mkxp-z's key-binding menu is a second
window, and Android gives an activity one surface, so there is nowhere to put
it. Susanoo's pad editor replaces it.

Hot-plug: the engine logs `input: controller connected` on
`MKXPZ_EVENT_PAD_ADDED` and `input: controller disconnected` on
`MKXPZ_EVENT_PAD_REMOVED`, and the removal drops the pad's state. The pad's own
listener logs the device first (`pad: <name> connected (device N, sources
0x…)`), which is the line that proves the platform saw it.

Checks by hand on the emulator (`dev.susanoo.app`) — the keyboard and the
D-pad-as-arrows half first, then the pad itself with the virtual gamepad from
`tests/pad/` (a real Android input device, so the whole path runs):

```sh
adb logcat -c
adb logcat -s susanoo:I mkxp:D      # keep this running
adb shell input keyevent KEYCODE_DPAD_DOWN                    # the keyboard's arrow (the Virtual device)
adb shell input keyevent KEYCODE_ENTER                        # A: opens the focused card
adb shell input keyevent KEYCODE_F1                           # Start/Y: SETTINGS window
adb shell input keyevent KEYCODE_ESCAPE                       # B: settings close
adb shell input keyevent KEYCODE_BACK                         # system Back: close one layer / leave at the root
# in the log: "back: activity callback" (Android 13+, predictive back) or
# "back: the system Back key" (legacy); the keyboard adds
# "back: the soft keyboard was up; hidden"
adb shell input keyevent KEYCODE_PAGE_DOWN                    # RB: Favorites
adb shell input keyevent KEYCODE_PAGE_UP                      # LB: Library
```

`input` injects from Android's Virtual keyboard (device `-1`), so every key
it sends is that device's — the source word (`input gamepad keyevent …`) does
not make it a physical pad, and `pad_source`/the winit backend ignore the
Virtual device for exactly that reason. A plain `input keyevent
KEYCODE_DPAD_DOWN` is the keyboard's arrow: winit reports it and Susanoo sends
on its USB HID scancode, which is the rule above, not a bug. A *real* pad's
D-pad needs the virtual gamepad in `tests/pad/` (below): it logs
`pad: button 12 down` even on the first press.
Expected in the logcat, once a game runs and polls the keys:
`susanoo: input: the engine reads keys from Susanoo`.

`adb shell input keyevent KEYCODE_BUTTON_A` *does* reach the pad path: a key no
keyboard has routes to the pad even when the platform cannot name the device, so
it logs `pad: button 0 down`. Nothing else about a real pad is testable that
way, because `input` sends no gamepad motion and its events carry no source.
`tests/pad/` builds a virtual gamepad through `/dev/uinput` for exactly that:
hot-plug, every button, the D-pad both as keys and as `ABS_HAT0X/Y`, the stick
and the deadzone, all the way to the engine and the on-screen pad's hiding.
`tests/pad/README.md` has the commands, and `tests/pad/check.sh` runs the
regressions (first press without an A button, hat, stick coexistence,
keyboard arrows and Back left alone). What even that cannot show: a vendor's
odd key layout, bluetooth timing, a pad attached before the app starts, and the
panel's touch on real glass.

## The on-screen pad

The pad is drawn by Susanoo into the engine's frame (an overlay hook), and its
presses go straight into Susanoo's key state — the engine reads them through
the `keys` hook, with no synthetic window events and no minimum hold time.
The layouts are the established ones: the D-pad and buttons the player
expects, a `>>` fast-forward toggle and a `KEY` soft-keyboard toggle.

Settings → Gamepad has thirteen presets, three D-pad styles (cross, grid,
stick), a scale and an opacity slider, all saved to `pad-presets.json` in the
data directory. The first twelve are the built-in slots, untouched by the update;
the thirteenth is Susanoo's own layout with every key RGSS binds, `Shift` (A),
`Q` (L) and `W` (R) included, in both orientations (54 dp buttons, 48 dp
targets, at least 8 dp between neighbours on a 384 dp wide phone).

Touches use a zone at least 48 dp across wherever the neighbours leave room,
while the drawing keeps the player's scale. A drawn button always wins over a
zone grown around its neighbour, overlapping zones resolve deterministically,
a held button lets go only past 1.35× its zone (so an edge cannot tap), a
finger that slides off and back presses again, every pointer keeps its own
D-pad direction, and every button counts its fingers. Losing the focus or the
background, opening the pause menu or a cancelled touch releases everything.

The pad's `Esc` is RGSS B and does not open Susanoo's pause menu: the menu
listens for the window's own Escape event (and for the separate system-Back
event described below). `Menu` is not in the editor's key
picker (Android's `KEYCODE_MENU` has no engine scancode); `Shift` and `Alt` now
resolve to real keys instead of the dead `Key(0)`.

**The system Back button.** Back is one semantic event, `Event::Back`
(`crates/susanoo-app/src/events.rs`), and it is not a key: a keyboard's Escape
and the pad's `Esc` (RGSS B, scancode 111) stay exactly what they were. Two
platform paths feed that one event, and only one of them is live on a given
device:

* **The Compose host owns the key.** `GameActivity` registers an
  `OnBackPressedCallback`: with the soft keyboard up it hides the keyboard,
  with the pause menu open it resumes the game, while the game runs it opens
  the Compose pause menu (and pauses the engine for real), and on a failure it
  leaves. Back never reaches the engine through this path; `nativeBack` stays
  in the ABI for the engine's own in-game use.
With the soft keyboard up, the IME hides itself for that same Back and the key
can still reach the host. `GameActivity` keeps the IME's visibility from
`nativePollIme`, so an already-hidden keyboard cannot swallow a later
Back, and a back gesture that the IME consumes never reaches the app at all.

In a game, Back opens or closes the pause menu; opening it releases every key
the pad holds (`overlay.rs`), and inside the menu Back steps out one page at a
time (a listening shortcut row, then the *Controls* page, then the menu). A pad
button labelled `Esc` is still RGSS B and never opens the menu. The pause menu's
*Controls* page edits this game's keyboard shortcuts (`docs/shortcuts.md`); its
Extra Keys bar is the one thing that stays on screen when the full pad has been
put away. In the library, Back dismisses the most nested layer:
the picker, then the pad editor, then the settings, then the search filter,
then the focused widget (which also lets the keyboard go). Only at the
library's root does it leave the task (`moveTaskToBack`, Android's own Back
for a launcher activity), so the normal way out is not blocked. The keyboard
wins over all of this: while the IME is up, Back only hides it.

Verified on the API 35 emulator (the only image in this tree) with
`adb shell input keyevent KEYCODE_BACK`, in both modes: with predictive back
on (the `OnBackInvokedCallback` path) and with
`adb shell setprop persist.wm.debug.predictive_back 0` plus a system-server
restart (the winit key path, the same branch Android 12 and earlier use). The
property was put back to 1 afterwards. An actual API 28–32 image was not
available, so the old platform's own IME/back quirks are not claimed beyond
that branch.

**Edit layout** turns the preview into an editor:

| Button | What it does |
|---|---|
| Add | adds an `A` button and selects it |
| Remove | deletes the selected button |
| Undo | steps back through the last 20 edits |
| Copy / Paste | copies the preset, pastes it into the current one |
| Key | picks what the selected button sends (keys and actions) and its label |

Dragging a button snaps it: to the D-pad, to the middle of the screen or to a
neighbour's axis when it is close, otherwise to a 1/24 grid. A preset the
player edited is used in both orientations; untouched presets follow the
built-in portrait and landscape layouts, and `Reset` restores those.

## Second screen

In **Settings → Second screen**, **Auto** (the default) uses a second
presentation-capable Android display when available; **Single** keeps all UI
on the current screen. Susanoo leaves its main activity on the display chosen
by Android or the launcher. In the library and during startup the secondary
screen shows the static Susanoo backdrop. In a game it uses the same pixel
palette, Terminus font and square controls as the main UI. It offers Pause /
Resume, direct `1x`–`5x` choices with the active speed highlighted, Keyboard,
Shift/Q/W, holdable per-game Extra Keys, and the touch-pad placement control.
Show Pad restores a hidden pad. When the pad is here it sits alongside the
controls on a wide panel or below them on a tall one. The controls scroll if
needed. Physical controls still go to the game. A long press on the pad's `>>`
opens the modal multiplier picker on the display hosting the pad; it blocks
panel and game input until closed.

On Home or loss of the secondary surface, Susanoo releases the panel. While
foregrounded in Auto it retries transient failures with backoff and responds
to display changes. The panel becomes live only after it presents a frame;
losing it does not require restarting the game.

Historical API 35 overlay tests of the pre-Compose panel covered display
remove/re-add and Home/resume in the same game process, with Vulkan. They did
not verify touch delivery, the physical panel power switch on AYN Thor, or
Cocoon launch and focus behavior. Susanoo does not modify Thor display
firmware settings.

## The second screen's game data

A running game can show what it already knows about itself on the second screen:
the party with health and status, the bag by pocket, the Pokédex counts, money,
badges, play time and the map's name. It is the app's own reading of the game,
not an overlay drawn into the game's picture.

- **Where the data comes from.** An Essentials-based game (Infinite Fusion is
  one) keeps all of it in Ruby objects: `$Trainer.party`, `$PokemonBag.pockets`,
  `$Trainer.pokedex`, `$Trainer.money`, `$Trainer.badge_count`, `$game_map.name`.
  A short read-only script (`crates/susanoo-app/src/companion.rb`) is evaluated
  once, before the game's scripts, and hooks `Graphics.update`; a few times a
  second it hands a Hash to the engine, which forwards it as JSON
  (`companion.rs`, `nativePollCompanion`). The host decodes it for the panel.
- **Icons are the game's own.** For each party member the script has the game's
  `PokemonIconSprite` draw the icon it would draw itself — a fusion's composed
  head and body, an egg's shell, a shiny's colours — and saves that sheet as a
  PNG in Susanoo's data directory (`<game data dir>/companion/`). The snapshot
  carries the file name and the sheet's frame size; the panel loads the picture
  and steps through its frames. Icons are rebuilt only when a slot's Pokémon
  changes, and the ones a slot no longer uses are deleted.
- **Nothing is written to the game**, no memory is poked and no game data is
  shipped: the script is the app's, evaluated from memory, and it only reads.
  The icons it saves are the running game's own pictures, kept beside its saves.
- **A game that is not Essentials** has no `$Trainer`: nothing is published and
  the panel keeps its GAME page alone.
- **Every read is guarded.** A missing object, a renamed method or an error while
  reading leaves the previous snapshot in place; the game never sees it.
- **The battle can be played from the panel.** When the game asks its own
  command menu ("What will PIKACHU do?") or its fight window, the panel answers
  in the window's place: FIGHT / BAG / POKéMON / RUN, then the active Pokémon's
  moves with their type and PP, BACK and MEGA. The values returned are exactly
  what the game's windows return, so registration, targeting, PP and mega
  evolution stay the game's own logic — nothing is reimplemented. A key or a
  button on the top screen gives that decision back to the game and its own
  window opens, so the panel can never lock a player out.
- **The probe** (`tests/companion/`) fakes those objects, so the channel can be
  checked without a real game; `tests/companion/run.sh` drives a fake
  `Scene_Battle` through the battle takeover without a device.

## Audio

The game's audio is played by Susanoo, not by the engine's OpenAL stack.
mkxp-z keeps what is RGSS-specific about files: names without extensions,
archives, and the errors for missing files. Through `crates/susanoo-app/src/audio.rs` it
hands the bytes to Susanoo (`crates/susanoo-app/src/audio.rs`), which decodes
them with `susanoo_audio::decode` and mixes them with
`susanoo_audio::mixer::Mixer` inside cpal's output callback.

| Piece | Library | Notes |
|---|---|---|
| OGG Vorbis, MP3, WAV | `symphonia` | streamed; OGG `LOOPSTART`/`LOOPLENGTH` honoured |
| MIDI | `rustysynth` | plays with the bundled GeneralUser GS; Settings → Audio overrides it; RPG Maker CC#111 loops |
| mixing | `susanoo_audio::mixer` | BGM tracks, BGS, ME (ducks the BGM), SE voices, fades, pitch |
| output | `cpal` 0.18 | AAudio on Android, ALSA/PipeWire on desktop; any device sample format is converted from the stereo mix |

The engine has no audio device of its own any more (the `host_audio` option
went with the non-hosted build): OpenAL, SDL_sound and FluidSynth are neither
compiled nor linked, and neither are their cross-compiled dependencies. The
engine keeps what is RGSS-specific about files and nothing about the device.

Bgm/Bgs/Me starts and the first audible mix are logged (`audio: ...`), which
is how audio is checked on the emulator, whose audio HAL has no real output.

The player's music and effect volumes and the SoundFont live in Susanoo's
settings; nothing is written to the game folder.

MIDI needs a General MIDI bank. On Android, the build embeds GeneralUser GS
from the devshell's `SUSANOO_SOUNDFONT` in each `libsusanoo.so`. At startup
rustysynth parses it directly from the binary (`audio.rs`) and logs
`audio: soundfont <name> (bundled), N presets`. No `.sf2` asset is needed.
On the desktop the same bank is the devshell's system file
(`/run/current-system/sw/share/soundfonts/GeneralUser-GS.sf2` first, then the
usual `/usr/share/soundfonts`). A file named in
Settings → Audio wins over it; clearing the field returns to the bundled bank.
The bank's licence ships with it
(`crates/susanoo-app/assets/soundfonts/LICENSE-GeneralUser-GS.txt`, also packed
into the APK).

Movies (`Graphics.play_movie`) still decode in the engine (theoraplay); their
soundtrack is pushed to the same mixer through `movieStart`/`movieQueue`.

## Path cache

mkxp-z keeps a map from lower-case to mixed-case names of every file in the
game (`FileSystem::createPathCache`), so that `data/map001.rxdata` finds
`Data/Map001.RXDATA`. It learned the names by enumerating the game folder
through PhysFS and stat-ing every entry. On Android's FUSE storage that took
about 20 s on the first launch of Infinite Fusion (28 723 files).

Through `crates/susanoo-app/src/files.rs` Susanoo lists the folder instead
(`crates/susanoo-core/src/pathcache.rs`; the FFI is in
`crates/susanoo-app/src/files.rs`):

- The walk reads directory entries only (`read_dir` and the file type it
  reports), with no stat per file.
- The entries of an RGSS archive beside the game (`Game.rgssad`, `.rgss2a`,
  `.rgss3a`) are added at the game folder's root, where the engine mounts an
  archive. Without them the listing is complete for loose files but a game
  inside an archive has no `Data/Scripts.rxdata` in its cache. The archive's
  size and modification time are part of the fingerprint, so a repacked
  archive rebuilds the listing.
- Symbolic links are left out; the engine resolves them through PhysFS as
  before, and so any name the host did not list.
- The list is cached in `<data dir>/cache/paths/<hash of the folder path>.paths`,
  never in the game folder. Its fingerprint is the folder path plus, for every
  directory, its modification time: one `stat` per directory, no directory is
  read. Adding, renaming or removing a file changes the time of its directory
  (checked on a Pixel's FUSE storage: add, rename and remove all do; editing a
  file's contents does not, and does not need to). A mismatch, a damaged file
  or a failed write means a fresh walk. Format 1 also counted each
  directory's entries, which read every directory and made a "cached" launch
  as slow as a fresh walk on the phone.
- When the host's list covers the whole PhysFS search path (the game folder
  and RGSS archives directly in it), the engine skips its own enumeration
  (`Path cache: taken from the host's list`). Patches, RTPs or a path mounted
  later are not covered; then it enumerates as before (`Path cache: also
  enumerating <path>`), and a name the host listed is not stat-ed again.

Without a host list (upstream builds, or an engine without
`files::HOST_FILES`) `createPathCache` runs unchanged.

The log line is `fs: path cache <N> entries in <ms> ms (fresh|cached)`, where
`N` counts the files the host listed (archive entries are not counted).

Measured on a desktop Linux host with Infinite Fusion (28 723 files), by
`SUSANOO_BENCH_GAME=~/Games/InfiniteFusion cargo test -p susanoo-core --release
-- --ignored --nocapture bench_game_folder`:

| Pass | stat per file (before) | fresh listing | fresh listing and cache write | cached listing |
|---|---|---|---|---|
| 1 | 1378 ms | 48 ms | 79 ms | 33 ms |
| 2 | 74 ms | 33 ms | 74 ms | 34 ms |

On this host the saving is the per-file stat. Cached and fresh listings cost
about the same: verifying a cache reads every directory again, which costs what
the walk does. The Android time is not measured yet: FUSE costs more per stat
than this host, and the emulator is run by the lead.

In the engine itself (desktop, Xvfb, debug mode, the real folder, timed from the
engine's own log lines), see [Running a game without the launcher](#running-a-game-without-the-launcher):

| Path cache | time |
|---|---|
| upstream `createPathCache` (PhysFS, stat per file) | 282 ms, 326 ms |
| host list, first launch (`fresh`) | 80 ms |
| host list, later launch (`cached`) | 42 ms, 51 ms |

The cache for Infinite Fusion is 1.4 MB, one entry per file and directory.

On an arm64 phone (Infinite Fusion on `/sdcard`, FUSE), from the tap
on the game to `Path cache completed.`:

| Build | first launch | later launch |
|---|---|---|
| format 1, engine enumerates as well | ~21 s + ~11 s | 12.5 s + ~11 s |
| format 2, host list only | 13.6 s | **0.09 s** (listing 49 ms) |

Reading every directory of the game on that storage costs 13-17 s each time
(`find`, `ls -R`), while a `stat` of each of its 1682 directories costs about
1 s, less when warm. The first launch after a change still walks the folder.
After the path cache, Infinite Fusion spends about 5.5 s in its own scripts
before it reads input.

Risks: a change made in the same filesystem timestamp tick as the previous walk
can leave a stale cache until the next change in that directory.

## Images

Pictures are decoded by Susanoo through `MkxpzHostBitmap`:
`crates/susanoo-app/src/bitmap_decode.rs` decodes static pictures and
composited GIF frames, and the formats are the `image` crate's (PNG, JPEG,
BMP, WebP, TGA). The engine still resolves names and reads the bytes (also
from archives) and hands them over as a bitmap; the format comes from the
bytes, not the name. libnsgif is deleted. `Bitmap#to_file` writes PNG, JPEG
(quality 90) and BMP through `crates/susanoo-app/src/images.rs`
(`encode_rgba`), which also holds the raw decoders both paths share — plain
Rust functions, not a table of the engine's own (the old
host image ABI was dead and is deleted).

There is no image library in the engine and none in the APK: with SDL_image
went the codecs it opened at run time (avif, dav1d, tiff, webp). The test game
checks every pixel of an RGBA PNG (alpha included), JPEG and BMP colours, a
GIF, a missing picture and `to_file` (`image_*` steps).

## Fonts

Text is drawn by Susanoo (`crates/susanoo-font`, ab_glyph) through
`crates/susanoo-app/src/font_host.rs`. What the engine used to ask FreeType for — and now gets
from the same crate's `sfnt.rs`, verified against FreeType 2.14.3 on 2452
font files with no mismatch — is:

- `windowsPpem`: the pixel size Windows would pick at a requested height
  (VDMX table first, else the OS/2 and hhea metrics), so text keeps the size
  RPG Maker expects.
- `sfntNames*`: the family and subfamily records of the name table, grouped
  by platform and language, decoded as `decodeSfntName` did (UTF-16BE,
  UTF-32BE, raw bytes otherwise), so fonts are found by their declared names.
- `familyStyle`: the family and style names FreeType reports (its platform
  and language preference, WWS bits, the CFF path for headless OTTO fonts),
  which `initFontSetCB` uses as the font set key.

SDL2, SDL_ttf and FreeType are no longer linked: the APK packs three native
libraries — Ruby, the engine and Susanoo.

## Table, Color, Tone and Rect

Their Marshal forms (what every map and save is made of) are read and written
by `crates/susanoo-core/src/rgss_data.rs` through `crates/susanoo-core/src/rgss_data.rs`
(`crates/susanoo-app/src/rgss_data_host.rs`); the classes themselves stay in
C++ (they are read every frame). Same formats and messages as `etc.cpp` and
`table.cpp`; tables with negative sizes or sizes whose product overflows are
refused instead of allocated. The test game's `marshal` step round-trips all
four and checks that a damaged table raises.

## File system

The engine reads every game file through a search path of folders and RGSS
archives mounted into one virtual tree. Upstream that is PhysFS; with
`host_vfs` (always where hosted) it is `crates/susanoo-core/src/vfs.rs`
through `crates/susanoo-app/src/vfs_host.rs`.
`filesystem.cpp` calls `SusanooHost::vfs()` directly; there is no PhysFS shim
and no PhysFS archivers, and the engine refuses to start without a host file
system (`Exception::MKXPError`).

Kept from PhysFS: `/` paths relative to the virtual root, `..` refused,
case-sensitive names (the path cache handles case), mounts searched in the
order added (`Game.rgssad` before the folder), a second mount of the same
name ignored, symbolic links hidden unless permitted, folder listings merged
across mounts with each name once. A folder's files are read from disk; an
archive entry is decrypted into memory when opened. Not provided: PhysFS's
ZIP and other archivers (a ZIP patch in `mkxp.json` fails to mount).

PhysFS and the engine's own RGSS archivers are no longer built. The test game
carries a `Game.rgssad` (`archive` step): a picture only in the archive is
found, the archive's copy of a picture in both wins, and a name in the wrong
case is found through the path cache.

## Text encodings

Text of unknown encoding — a `Game.ini` title (old Japanese games use
Shift_JIS), `mkxp.json` — and font names stored as UTF-16 or UTF-32 are turned
into UTF-8 by Susanoo through `crates/susanoo-app/src/encoding.rs`: chardetng (Firefox's detector for
unlabelled pages) guesses, encoding_rs converts, UTF-32 is decoded by hand.
ASCII and valid UTF-8 are kept as they are, a byte order mark decides when
there is one, and bytes that are valid Shift_JIS and spell kana are taken as
Japanese even when the detector, given a short title, guesses otherwise.
uchardet is no longer linked; iconv (part of bionic) stays for the rest of the
engine.

The rest of the configuration — reading `mkxp.json` as JSON5, merging it with
Susanoo's `--mkxpz-config` and the user's copy, Game.ini, the environment and the
defaults — is resolved in Rust (`crates/susanoo-app/src/config_host.rs`, behind
`crates/susanoo-app/src/config_host.rs`); the engine reads it directly.

## Movies

`Graphics.play_movie` decodes Ogg Theora and Vorbis in Rust
(`crates/susanoo-movie`, a pure-Rust port of libtheora plus symphonia's
Vorbis) through `crates/susanoo-app/src/movies.rs` and `movie_player.rs`.
The host API follows theoraplay's, so the engine's `Movie` code is unchanged:
The host table follows theoraplay's `ThPlayer` interface. A decoder
thread (8 MiB stack; the Theora decoder needs more than Android's 1 MiB
default) keeps up to 30 frames ahead, with each frame's audio decoded before
it. The decoder matches ffmpeg bit for bit on YUV (49 dB PSNR worst case in
RGBA) and also plays 4:2:2 and 4:4:4, which theoraplay refused.

theoraplay, libtheora, libogg and libvorbis are no longer linked, and the APK
carries no movie library at all.

## Input module

The RGSS `Input` module (pressed / triggered / repeated / released, `count`,
repeat times, `dir4` / `dir8`, the raw-key and pad variants) is answered by
`crates/susanoo-input` through `crates/susanoo-app/src/rgss_input.rs`
(`crates/susanoo-app/src/rgss_input.rs`). The engine still gathers each
frame's state — the host's key snapshot, pad buttons and axes, mouse — and its
key bindings, and hands them over as a `MkxpzInputSnapshot` and
`MkxpzInputBinding`s. The keys, the pad buttons, the axes, the mouse and the
scroll are the host's: `input.cpp`'s `captureFrame` asks `MkxpzHostInput::devices`
for them, and the host keeps them from the events its engine loop processes
(`devices.rs`). Nothing posts the pad's events yet, so no pad state arrives
(Phase B step 9 in `docs/rust-engine.md`).

`input.cpp`'s own update still runs every frame (`Input::updateUpstream`): it
fills the raw arrays `Input.raw_key_states` and friends return, and it is the
reference the host is checked against. After each update the engine compares
every button's mask and count and the two directions, and logs
`input: host differs ...` (at most 20 times per session). The test game and
Infinite Fusion's menus, including a held D-pad, run with no difference.
`getBindings`, the text buffer `Input.getText` returns and the mouse
coordinate mapping (`Input.mouse_x`, the screen offset) stay in C++ — the
keyboard that fills the buffer is the host's — and the clipboard has no host side at all: `Input.clipboard` raises
`RuntimeError` rather than answer with a wrong text.

The default bindings and the key-binding file (`keybindings.mkxp<RGSS
version>` in the game's data folder) come from the host too
(`crates/susanoo-input/src/file.rs`): the same record layout and the same
checks as `readBindings`/`verifyDesc`, with any bad file falling back to the
defaults. Two differences: pad buttons and axes the controller numbering has
no room for are refused (the C++ read past its arrays), and the file goes into
the data folder — upstream glued the folder and the name without a `/`, so
the file landed next to the folder.

## The display classes — fully hosted

Every display class's algorithm, state and rules are in Rust: bitmaps (pixels,
effects, text, animation, hires, paging), tilemaps (atlases, autotiles,
animation, layers, their z), windows (skin, cursor, openness), sprites (the
transform, bush, wave, pattern), plane, viewport effects, the scene's draw
order, graphics (the frame clock, geometry, brightness, fades, transitions,
movie pacing) and the font registry. Nothing of the display classes is C++
any more: the Ruby-facing classes, their records, the element list, the draw
order and the RGSS thread's plumbing are Rust (`crates/susanoo-ruby`,
`crates/susanoo-scene`, `crates/susanoo-app/src/scene_host.rs`).

## Font — fully hosted

`crates/susanoo-app/src/font_host.rs` keeps the engine's font registry and the
`Font` objects behind `MkxpzHostFonts`: the file sets and their precedence,
the substitutions, the size-to-ppem decision, the pool of faces, the name
picks, the per-version defaults, the solid-name list, each object's attributes
and its four `Color`s. The typed data, the allocator and the free function
are `crates/susanoo-ruby/src/font.rs`'s, and a face is the handle the font
table draws with. The pure rules (name picks, ppem floors, per-version
defaults) are in `susanoo-font/src/registry.rs`, and the bundled fallback font
is compiled into the host (`runtime/fonts/liberation.ttf`; `cjk-fallback-font`
swaps in `wqymicrohei.ttf`).

## Graphics — fully hosted

The frame clock, frame skipping, geometry and layout, brightness, fades,
`freeze` and `transition` state live in `crates/susanoo-app/src/graphics_host.rs`
behind `MkxpzHostGraphics` (one opcode, five integers, eight doubles in; 32
doubles and a flag word out). `Graphics.update` asks the host whether the frame
must be skipped, waits, reports the frame and samples the runtime; the host
computes the rectangle the picture occupies after a window message and the
facade hands it to `SusanooHost::layout`, so the pad can move the picture.
Since 2026-11-22 there is no `graphics.cpp`, and since the same day no
`binding/ruby-bootstrap.cpp` either: the frame loop, the screen's scene record,
`Graphics.reset`'s disposables, the fades, the transition, the movie shim, the
GVL handover and the recursive render lock are all
`crates/susanoo-app/src/graphics_engine.rs` (the Ruby `Graphics` entry is its
`RUBY_GRAPHICS`), and a run that must stop is a `SystemExit`/`Reset` value
instead of a `longjmp`. The movie player is
Rust too (`crates/susanoo-app/src/movie_player.rs`): pacing, catch-up skipping
and the soundtrack's feed to the mixer; the graphics engine opens the file, asks
what to do next and shows the pixels.

## Bitmap — fully hosted

The complete Bitmap object is in Rust, behind `MkxpzHostBitmap`:
`bitmap_host.rs` owns state/dispatch/taint, `susanoo-scene/src/bitmap.rs`
owns arguments/effects/animation, `bitmap_text.rs` owns all text layout,
and `bitmap_child.rs` owns large-image paging.

Since the Bitmap wave (2026-11-21) the object is Rust's as well: a Ruby
`Bitmap`'s typed data is `crates/susanoo-ruby/src/bitmap.rs`'s handle (one host
bitmap id), its allocator, free function, `dispose`/`disposed?` and every method
are that module's, and the per-bitmap state the C++ kept — the `Font` object it
draws with, the hires/lores twins, the change counter and the mega view — lives
in the host's store keyed by that id. `display/bitmap.cpp` and the engine's
`MkxpzEngineRubyBitmap` table are deleted; `display/bitmap.h` is a stateless
`Bitmap *` facade (`create`/`load`/`around`/`destroy`, the geometry, the texture
and the `Surface` view) for the scene elements and `Graphics`, and
`Graphics::reset` disposes every live bitmap through the host
(`MKXPZ_BITMAP_DISPOSE_ALL`) in the place the disposable list's loop had them.
`Bitmap#to_file` still normalises its path through the host's file table, as the
C++ facade did.

The renderer owns bitmap pixels (`crates/susanoo-app/src/render.rs`).
`MkxpzHostRender::bitmapCreate/Free/Size/Texture/Pixels/Read/Write` provide
texture-backed storage and CPU images above the device's texture limit. The
engine keeps ids and borrowed `Surface` views; it no longer allocates
mega-surface pixels. CPU operations use device-sized tiles in both dimensions, with a
one-pixel overlap for blur and a snapshot of the source until all tiles
finish. Text can request CPU storage explicitly; cropped blits upload only
what is sampled, tiled when the sampled rectangle itself exceeds the limit.
The emulator's `bitmap_store` and `bitmap_extended` checks cover both
oversized dimensions, independent copies, raw pixels, blur seams, GIF frame
selection, animated blits and hires text. An explicit offscreen Vulkan test
covers child paging/invalidation without a desktop window.
The C/Rust render table order is checked by `render_abi.rs`: a mismatch once
sent bitmap creation through the wrong function pointer and crashed startup.

## Bitmap regions

A bitmap remembers which of its pixels are not fully transparent (its
"tainted" area), so an opaque blit onto a cleared part can skip blending.
Upstream keeps that set in pixman regions; with `host_region` (always where
hosted) the bitmap's `TaintedRegion` asks Susanoo instead
(`crates/susanoo-app/src/regions.rs`, `crates/susanoo-core/src/region.rs` for the banded
region, `crates/susanoo-app/src/regions.rs` for the ABI). pixman is no longer
linked.

The operations are exactly those the bitmap called, including upstream's
`pixman_region_subtract(&tainted, &rect, &tainted)`, which leaves *rect minus
tainted* (the arguments are minuend, subtrahend): it is kept, so pixels match
upstream. The test game's `tainted` step prints pixels that depend on this; the
pixman build and the Rust build print the same line. The region is checked
against a pixel model over random operations in the unit tests.

## Archives

RGSS archives are read by Susanoo's `rgss` crate, through
`crates/susanoo-app/src/archives.rs`. The reader keeps the PhysFS contract the
upstream archivers had: names as stored, directories implied by the names, a
read-only archive.

Android and the desktop use the same reader: on the emulator it logs `archive: host
open Game.rgssad version 1 ok` and a game whose `Data/` lives in the archive
runs its script pack (`SANITY: DONE 13 ok, 0 failed`).

One trap for tests: pack the archive with the folder's own name, so an entry is
`Data/Scripts.rxdata` and not `Scripts.rxdata`. An archive built the other way
mounts without complaint and then looks like an engine bug — it cost an
afternoon here.

Differs from upstream:

- Each entry is read whole when the game opens it; upstream decrypts while it
  reads. One open costs the entry's size in memory, so a large movie inside an
  archive is read in full. This is the main risk on Android.
- A name longer than 4096 bytes makes the archive refuse to open. Upstream
  overflowed a 512-byte buffer there.
- A name ends at its first NUL byte, as a C string does upstream.

Verified:

- `cargo nextest`: v1 (`.rgssad`, `.rgss2a`) and v3 (`.rgss3a`) archives from
  `rgss::testing` are read back byte for byte through the host functions,
  including non-UTF-8 names, empty and unaligned entries, a version that does
  not match the header, and calls with bad handles or indexes.
- Desktop engine under Xvfb: an XP archive `Game.rgssad` packed from Infinite
  Fusion's `Data/` (1481 files, 178 MB, by an independent Ruby writer), with
  `Data/` loose except a symlink to `Data/Scripts`. The scripts run from the
  archive and the debug console appears. The real folder gives the same game
  messages, except three `Errno::ENOENT` lines: the game's `FileTests` takes a
  different branch when `Game.rgssad` exists, and the debug build prints the
  exceptions it rescues. A VX Ace format archive (`RGSS3A`) under the
  `.rgssad` name goes through the RGSS3 archiver the same way.
- Not verified: `.rgss2a` at runtime (same code as v1, covered by the unit
  tests), the Android device, and playing a game (nothing was given input).

## Text

Text is drawn by Susanoo's `susanoo-font` crate through `crates/susanoo-app/src/font_host.rs`
(`crates/susanoo-font`, `crates/susanoo-app/src/font_host.rs`). The engine keeps
what is RGSS-specific: font names and their substitutions, the bundled font,
the Windows size rules (VDMX, height to ppem), and its caches. The host gets
a face from bytes at one size and does the rest: `size`, `fit` (the char-limit
path), `advance`, `metrics`, and `render` into an RGBA buffer the engine wraps
in a `Surface` (`display/surface.h`). Style and outline are set with
`configure` before each use, because one engine font object serves several
styles.

There is no text rasteriser in the engine any more: `fonttext.h` and
`fonttext.cpp` are deleted, a face is the opaque handle `MkxpzHostFont` draws
with, and the Ruby-facing shell is gone too — `display/font.h` forwards the
few calls `Bitmap` and the shared-state bootstrap still make, and
`crates/susanoo-ruby/src/font.rs` owns the objects. SDL_ttf and FreeType are out of
the engine; the sfnt queries that went to FreeType (family and style names,
VDMX, ppem) are `susanoo-font/src/sfnt.rs`.

The rasteriser (`ab_glyph` outlines and a coverage buffer):

- The size is pixels per em, as `TTF_OpenFont` takes it. `ab_glyph` measures
  its `PxScale` against the font's text height (`ascent - descent`) instead,
  so the scale is converted through `units_per_em`; without that step a font
  whose descender is positive — several of Infinite Fusion's pixel fonts are
  — comes out at twice the size, because its text height is half its em.
- The descent is a magnitude. Those same fonts report a positive descender,
  and the line height is `ascent + abs(descent)`, which is what
  `TTF_FontAscent + abs(TTF_FontDescent)` gave before. Taking the descent as
  signed made a 24 px font 24 px tall with a 36 px ascent, and the lines of
  Infinite Fusion's language menu overlapped.
- The line box follows the one SDL_ttf produced. Its height is ascent plus
  descent (the outline's padding on both sides) for every string, so
  consecutive lines do not overlap; the baseline is `ascent` from the top,
  less the outline. Its width is the advance of the line (ink that reaches
  past the advances is kept inside), plus the outline and the italic slant.
  Ink is never returned as the box: a run with no ink still has its full
  height.
- A character the font lacks (CJK in a Latin face) draws nothing and advances
  as the font's .notdef glyph does, so the rest of the run keeps its place.
  SDL_ttf drew the .notdef box there; this does not, so a missing character
  shows as a gap, not a box.
- Solid text is the colour where coverage is at least half, else empty.
  Blended text is the colour with alpha scaled by coverage and the colour's
  alpha.
- Outline is a band on the contour: the disc dilation minus the disc erosion
  of the coverage. It stands in for the round-joined stroke SDL_ttf drew, so
  the interior of a glyph stays empty, as it did there. Sharp corners differ
  slightly.
- Bold is a rightward smear of one pixel per 24 px of size, and italic a
  shear of the whole text, not per glyph. Both are synthetic, so bold stems
  and slanted letters do not match the font's own bold or italic designs.
- No hinting: the engine's default was `TTF_HINTING_NONE` (`fontHinting` 3
  in `config_host.rs`), and the host ignores the setting if a game changes it.
  Kerning reads the font's legacy `kern` table, the one FreeType's
  `FT_Get_Kerning` read for SDL_ttf; it is switched by `fontKerning` as
  before. Kerning is not checked against a kerned font yet. Glyph coverage is
  accumulated with a clamp, not the exact blending SDL_ttf did, so
  overlapping glyphs can differ by a shade.
- A character the font lacks is the font's missing glyph, as it was with
  SDL_ttf. No fallback font is tried.

Limits: a text image is capped at 64 Mi pixels (`FontError::TooLarge`), and a
font size at 4096 px. Nothing is cached, so each `draw_text` rasterises again.
On this machine (x86_64, release build of `susanoo-font`) a 26-character label
takes about 50 µs plain and about 250 µs with a 2 px outline; the outline's
disc pass is most of that. Android will be slower. A cache of rendered text
keyed by font, size, style and string is the first thing to add if drawing
shows up in a profile. Each size the engine asks for opens its own copy of the
font file, in memory on both sides, so a game that uses many sizes of a large
CJK font keeps several copies alive.

Verified:

- `cargo nextest`: metrics, size, fit (characters, not bytes), ASCII and
  non-ASCII text, empty text, outline, bold and italic widths, solid and
  blended alpha, and the table's null handles and size checks. The line box:
  height is the same for every string, two lines of "Ag" do not overlap,
  height is ascent plus descent (with and without outline), the baseline is
  `ascent` from the top, and a run of missing glyphs keeps its full line and
  the advance of the present glyphs around it.
- The desktop library and the x86_64 Android library have no `TTF_` symbols
  and no SDL_ttf among their dynamic dependencies.

Not verified: how the text looks in the launcher, settings, the test game or a
real game. That needs the emulator (see *What was verified on the emulator*).


`crates/susanoo-app/examples/run_engine.rs` installs the same tables
`engine::run` does and runs one game in its own window. Headless, with Xvfb:

```
Xvfb :99 -screen 0 1280x800x24 &
DISPLAY=:99 XDG_DATA_HOME=/tmp/data timeout 40 \
  target/debug/examples/run_engine ~/Games/InfiniteFusion
```

`RUN_ENGINE_DEBUG=1` starts the engine in debug mode, which prints its own log.
Keep `XDG_DATA_HOME` out of the home directory when testing: the path cache is
written under it.

## Test game

`tests/game/make.sh` generates a tiny RPG Maker XP game (under 250 KB) that
walks through BGM with loop tags, BGS, ME ducking, SE, MP3, MIDI, a missing
file, a movie with sound, an unsupported movie and input, and logs each step
as `SANITY: OK|FAIL ...` (logcat tag `mkxp`). See `tests/game/README.md`.
It is how engine changes are checked on the emulator, which has no audio
output: the last line is `SANITY: DONE <ok> ok, <failed> failed`.

## Starting a game for tests

The Android suites do not tap the launcher: no search text, no card. A test
script sources `android/dev/harness.sh` and names the game's directory on the
device:

```sh
SERIAL=emulator-5554 . android/dev/harness.sh
harness_launch_game /storage/emulated/0/Games/SusanooTest
```

The harness canonicalises the path (`/sdcard` is `/storage/emulated/0`, no
trailing slash, no `.`/`..`) and sends one intent:

```
am start -W -n dev.susanoo.app/.launcher.LauncherActivity \
  -a android.intent.action.MAIN \
  --es dev.susanoo.app.extra.DEBUG_GAME_DIR '/storage/emulated/0/Games/SusanooTest'
```

The component is `dev.susanoo.app.launcher.LauncherActivity`, the Compose
launcher on the launcher icon; the retired egui one and its NativeActivity
shell are gone.

**The launcher's side of the contract:**

- the extra is a `String` holding the game folder's absolute device path; the
  launcher canonicalises it itself, so the helper's canonical form
  (`/sdcard` → `/storage/emulated/0`) is a convenience, not a requirement;
- it is honoured **only in a debuggable APK**: the launcher checks its package's
  `FLAG_DEBUGGABLE`; a release build ignores it and opens the library as usual;
- the folder is started whether or not the library already holds it (the title
  comes from the game's `Game.ini`), because the harness never writes the
  library;
- it is read in `onCreate` *and* in `onNewIntent`: the activity is
  `singleTask`, so an intent that arrives while the library is warm must start
  the game too;
- the engine then logs `window: starting <title> from <path>` (it does today),
  which is what the harness waits for. "`am start` said ok" only proves
  Android delivered the intent, not that the launcher used it.

The component (`SUSANOO_LAUNCH_COMPONENT`, default
`dev.susanoo.app/.launcher.LauncherActivity`) and the extra's name
(`SUSANOO_DEBUG_GAME_EXTRA`, default `dev.susanoo.app.extra.DEBUG_GAME_DIR`)
stay overridable, so a rename is one environment variable rather than every
suite. `android/dev/launch.sh` is the shell face of the same helper, and
`tests/harness/check.sh` pins the helper's arguments and quoting against a stub
`adb`, without a device.

Until the launcher performs its side, `SUSANOO_START_MODE=ui` runs the old
search-box-and-card adapter. On an APK that still has the egui launcher only,
it also needs the old component:

```sh
SUSANOO_START_MODE=ui SUSANOO_LAUNCH_COMPONENT=dev.susanoo.app/.MainActivity \
  tests/pause/check.sh
```

The adapter still verifies the engine's line for the path, so a wrong card
fails rather than passes. It is a temporary adapter, not a fallback: intent
mode never falls back on its own, and a launch that was not honoured fails the
suite with the reason and the missing piece named.

The one thing the launch does not cover is what is actually being tested in the
interfaces: the pause menu, the on-screen pad, the shortcuts bar and the
library's own screens stay driven by keys and taps, as they were.

## Pause menu

The pause menu is opened from the engine's event filter when it sees the key
Susanoo maps to Escape or the separate `Event::Back` (`engine::filter_event` →
`overlay.rs`). The pad's `Esc` is RGSS B and does not open it, and Start is
never taken from the game: RPG Maker's menu key stays the game's. There is no
SDL back-button trap any more; see *The system Back button* above.

**The pause is a stop, not a picture.** The overlay publishes its menu
(`crates/susanoo-app/src/pause.rs`), and the RGSS thread parks at the frame
boundary it reached (`graphics_engine::pause_wait`, called from
`Graphics.update`, `Graphics.wait` and a transition's loop): Ruby executes
nothing, `Graphics.frame_count` does not move and `Input.update` is not called.
The last frame is presented again with the menu over it, without counting a
frame, so the picture and the menu stay alive. The loop still answers the app's
lifecycle — a background halt, a reset, a shutdown, a resize — which is what
keeps Android's Home from deadlocking against a parked game, and the frame clock
is re-armed on the way out, so the first frame after the menu is neither late
nor skipped (frame skip on or off).

The soundtrack stops where it was, rather than being muted: the audio callback
feeds the device silence *and* does not render the mixer, so `Audio.bgm_pos`
stands still and continuing picks the mix up at that sample. A picker the player
opened (`>>` held) pauses the game the same way, including the one the panel
draws: it is a modal, and a modal that let the game run under it would be a
finger's reach from the wrong key.

**Nothing reaches the game.** While the menu is up the keyboard latch takes no
press (`input::press_from`), the event filter consumes keys, pad buttons, axes,
typed text, fingers and mouse buttons (`pause::blocks`) — the soft keyboard's
characters included — and the panel's pad stops sending game keys (its own
PAUSE, speed and keyboard buttons keep working, so the game can be continued
from the second screen). Opening the menu releases everything the pads and the
keyboard held, and closing it empties the latch again: a release the pause never
saw cannot arrive afterwards with no press behind it.

**The menu.** Continue, Controls, Show/Hide pad, Back to library — one 48-point
button each (`docs/android.md`'s touch floor). A finger, a keyboard (arrows,
Enter, Space, Escape) and a pad (D-pad, the left stick, A, B) all walk it, with
the focused row drawn in the accent colour; B and Escape cancel. "Back to
library" only turns a confirmation page ("Leave the game?", its safe answer
focused first), because leaving ends the game without saving. The menu survives
a trip to the home screen with its page: Android's Home posts the background
event, the RGSS thread halts *inside* the pause, and coming back redraws the
same menu instead of losing it.

`tests/pause/` holds the fixture that proves it on the emulator: two generated
RGSS1 games that log `Graphics.frame_count`, `Input` and `Audio.bgm_pos` (with a
Ruby-generated WAV) around the engine's own pause markers, and `check.sh`
scenarios for the menu, its nested Controls page, Home and `Graphics.wait`.

## The library about a game

**Adding a folder.** The compact picker (`crates/susanoo-ui/src/picker.rs`)
shows a folder it cannot list as an error ("Cannot read this folder: …",
followed by "Use UP …") and hides SELECT THIS FOLDER: an unreadable directory
is never added as a scan root. The raw `io::Error` stays in the message as the
detail; CANCEL and X are still there, and UP returns to a folder that can be
read. Without storage access the picker opens on shared storage and says so
this way, rather than silently failing later in the scan.

The empty library says "Press Scan to search shared storage" on Android
(`empty_library_hint`); the desktop keeps "home folders".

**The phone library.** Android draws its own library (`crates/susanoo-ui/src/mobile.rs`),
chosen by *platform*, not by width: a phone in landscape is wider than the
desktop threshold and still gets the phone interface, while a narrow desktop
window keeps the compact desktop layout. `SUSANOO_PLATFORM=mobile|desktop`
overrides the detected platform for design checks in a desktop build.

The header has the **GAMES / FAVORITES** tabs with counts, search and **MENU**.
The default view below it is a horizontal shelf of game cases. Rare actions
live in one sheet behind MENU — **SCAN LIBRARY**, **ADD FOLDER**, the four sort
orders, the shelf/list choice and **SETTINGS**. Sorting and view are
chips in the sheet; scanning switches section, clearing and Back keep their
established behaviour. The sheet is the layer just under a picker and above
the settings: Back closes it first, and finger travel scrolls it like every
other list.

Each case has a spine, an uncropped cover, and a title with game metadata.
Games without art use an identity color, a checkerboard and their initial.
Down from a tab enters the shelf; Up goes back to the selected tab. Left and
Right move one case at a time and scroll the row. A launches the focused
case; Y opens its actions (also available via touch long-press). A touch star
is available without adding another D-pad stop. The optional list view uses
compact rows, a thumbnail and an explicit Play action.

There is no bottom navigation and no permanent status bar. Section counts are
next to their tab's label, the label and the count being one group centred in
the tab (and the MENU label centred in its button). A message appears as a
short-lived notice above the gesture bar; errors and a running scan stay until
something replaces them, and tapping a notice dismisses it. The keyboard and
pad reach the same targets: the first D-pad press lands on the first card, the
menu's first row when the sheet is open, and `follow_focus` keeps the outlined
target on screen.

### The window's real insets

The engine's SurfaceView is laid out edge to edge: the status bar, the gesture
navigation bar and the display cutout are drawn *over* it, and in landscape the
cutout moves to one *side*. The Compose overlays therefore lay themselves out
inside `WindowInsets.safeDrawing` and the game picture stays full-bleed;
nothing guesses a padding:

- Android 30+: `getInsets(systemBars() | displayCutout())` for the bars and the
  hole, `getInsets(Type.ime())` for the keyboard.
- Android 28-29: `getSystemWindowInset{Top,Right,Bottom,Left}` plus the
  `DisplayCutout`'s safe insets; the IME is the tall bottom inset (the platform
  cannot separate them before 30, so a bottom inset above 15% of the screen is
  taken as the keyboard).
- Only the *visible* bars count: the library is immersive, and reserving the
  height of a hidden status bar would be padding the player never sees. The
  cutout is always reserved — it is a hole in the display, not a bar that can
  slide away.

`publishInsets` pushes the pixels to Rust (`nativeInsets`, and
`refreshInsets` when the native window appears, since the listener may not
have fired yet), `window.rs` converts them to egui points **once** per change
(`sync_insets`) and hands `susanoo_ui::theme::SafeArea` to the library. Every
screen lays itself out inside that area: the header, the cards, the menu
sheet (centred on the safe area, not on the window), the notice and the
game picture in portrait (`overlay::layout`). The IME is a separate
`theme::ImeInset`, used only by overlays that can sit at the bottom. The
desktop passes a zero area and reserves nothing; the checks are
`a_landscape_phone_keeps_the_library_off_the_cutout_and_the_bar`,
`the_phone_tabs_centre_the_label_and_its_count_as_one_group` and, for the
conversion, `window: insets ... -> top ..., right ..., bottom ..., left ...`
in logcat.

### Starting a game

PLAY does not freeze the library until the game appears. The start-up used to
run — partly — on the window's loop: `audio::install` (the SoundFont) blocked
it for about 1.7 s on a phone, and the loop then stopped drawing at all until
the engine's first frame (the path cache alone takes ~2.8 s, the first BGM
~8 s). Two things changed:

- the settings file and the SoundFont moved to the engine's *own* thread
  (`window::start_game`), so the loop never blocks;
- the screen has a third phase. `Phase::Starting` draws
  `susanoo_ui::Starting` at 20 Hz: "STARTING", the game's title, an
  animated indicator, the start-up's real step
  (`startup_progress`, published by the engine's thread: SoundFont, files,
  fonts, Ruby engine, running) and the real elapsed time — never a percentage,
  because the start-up cannot measure one. `Phase::Game` is entered on the
  first frame the engine *composes* (`frame_host::note_presented(Presented::
  Game)` → `window::note_game_frame`), not when the thread is spawned.

A refresh is not a frame. The engine's repaint wait (`Graphics.repaintWait`,
which is the message box's and the reset's) presents the last composited
picture again — before the first frame that is black — and it must not hand
the screen over: counting it as the first frame is what left the splash gone
and a black picture with the pad over it when a message box came up during the
start-up. The wait itself ends when the box is dismissed
(`window::message_box_done`, set by the activity's `OnDismissListener`; every
path that cannot put a dialog up ends it at once), so pressing OK on an error
dialog returns to whatever the engine does next instead of repainting forever.
While the engine is presenting its own picture, the window does not draw the
splash into the same surface (`window::engine_picture_seen`): two threads
presenting one surface blink. Before the engine has composed a frame there is
no picture of its own to present at all, so the repaint wait presents nothing
(`render::present` answers `false`, `present_picture` never acquires a
swapchain image): taking an image only to drop it discards it (wgpu 30 discards
what is not presented), which starved the surface the window draws its splash
into — the other half of the reported black screen.

The splash is not interactive: taps and keys are dropped, so a second PLAY
cannot start a second engine (`start_gate`), and the system Back is ignored
(the start-up is past its point of no return; the splash says so). A start-up
that fails before any frame puts the player back in the library they came from
with the reason as the error notice (`EngineDone`'s message), rather than
relaunching over it.

**Coming back from a game.** The engine and its Ruby VM run once per process,
so the library after a game is a *fresh process*: nothing of the old interface
survives it (egui keeps a scroll offset in its own memory). The library's
session therefore travels through a small record of its own, next to the
settings and never inside a game folder or a game's data
(`crates/susanoo-core/src/session.rs`, `library-session.json`: version,
section, search, scroll in points, and optionally one game to start):

- `window::keep_session` writes it when the library hands the screen to the
  engine (`start_game`), so the process that comes back shows the section, the
  filter and the scroll the player left;
- `window::create_window` *takes* it (read and deleted, one shot per return)
  and restores it through `App::restore_session`, which never focuses the
  search field: restoring a filter never raises the soft keyboard by itself;
- a PLAY that this process cannot run (`StartBlock::Spent`: a game already
  ended here, or a start failed) writes the session *with the game just
  chosen*, so the fresh process starts that game: the PLAY that needed the
  restart is the PLAY that plays, and it is never the game that failed before
  it (that launch was taken, not kept).

The checks are `crates/susanoo-core/src/session.rs`'s five
(`a_session_survives_one_round_trip_and_is_taken_once`,
`a_pending_launch_is_taken_with_the_session`, ...),
`a_session_comes_back_after_a_game_with_its_filter_and_its_scroll` in
`crates/susanoo-ui/src/app.rs`, and in `crates/susanoo-app/src/window.rs`
`a_message_box_holds_the_engine_until_it_is_dismissed`,
`a_message_no_platform_dialog_can_show_does_not_block` and (in
`frame_host.rs`) `a_refresh_never_hands_the_screen_to_the_engine`.

The phone-specific checks live in `crates/susanoo-ui/src/app.rs`:
`the_phone_library_is_chosen_by_platform_not_by_width`,
`the_phone_header_keeps_a_large_search_and_finger_sized_tabs`,
`the_phone_menu_holds_the_rare_actions_and_sort_and_view_work`,
`a_phone_card_and_its_play_action_both_start_a_game`,
`a_long_phone_title_and_a_missing_cover_stay_inside_the_card`,
`the_phone_empty_states_are_finger_sized_and_never_trap_the_player`,
`the_phone_menu_lands_on_its_first_row_for_a_pad` and
`the_phone_list_keeps_play_and_manual_order`.

The scan reads the game's own files with our Rust crates instead of guessing
from folder names (`crates/susanoo-core/src/metadata.rs`):

| Known | From |
|---|---|
| engine (XP / VX / VX Ace) | `Library=` in `Game.ini`, else the archive extension |
| title | `Game.ini` `Title=`, else `@game_title` in `Data/System.rxdata` |
| version | `@version_id` in `System.rxdata` |
| saves | `Save*.rxdata` / `*.rvdata` / `*.rvdata2`, and Essentials `Game.rxdata`, in the game folder or its Susanoo data directory |
| cover | `Graphics/Titles`, then `Pictures`, then `System` (PNG, JPEG, BMP or WebP); rescaled to 512 px and cached once as PNG |

A rescan refreshes all of it and keeps what the player chose (favourite,
runtime, title). The card shows the engine and the save count.

*Manual order* (the sort menu) is the player's own sequence. A case's action
menu offers **MOVE LEFT / MOVE RIGHT** in that mode, and a list row has
**EARLIER / LATER** controls. Each move goes one place among games on screen
(so a search or the Favorites tab skips what is hidden). Every move is saved at
once. A game found by a scan goes to the end, a rescan keeps the order, and a
removed game leaves no gap. The runtime tag of a list row is replaced by the
buttons in that mode.

Touches are the pointer for the launcher (a finger click, not only mouse
emulation), with an 8-point threshold so a tap is never mistaken for a
tiny drag. Vertical finger travel is accumulated as *travel since the last
report* and becomes wheel steps (`DRAG_SCROLL_STEP` of the window height per
40 points); an upward swipe is a negative delta. Adding the finger's absolute
position instead made every step huge and always positive, so a scroll area at
the top ignored all of them: nothing under a finger scrolled. Three details
matter for a gesture to reach a widget:

* a settings row is a single click target spanning the row — an 18-pixel
  checkbox at the right edge is a poor target on a phone, and that edge is
  where the scroll bar lives;
* the row's rectangle comes from the widget that was allocated, never from
  `ui.cursor()`: inside a scrolled area the cursor is in content space, so a
  hand-built rectangle sits one scroll offset away from what is drawn and
  every tap misses. `a_tap_toggles_a_row_inside_a_scrolled_area` in
  `crates/susanoo-ui/src/app.rs` pins this down;
* egui's own drag-to-scroll is off in the library, settings and picker lists
  (`DragScroll::Never`): finger movement already arrives as wheel steps, and
  drag-to-scroll would take the press for a drag and drop the tap.

## Building

The application is built by `android/dev/install.sh` ->
`android/compose/build-apk.sh`, which is the regular entrypoint. It builds
Ruby for the target ABI (the mkxp-z fork, `runtime/ruby-android/build.sh`,
built when missing), builds `libsusanoo.so` with `cargo ndk` for each ABI
passing the target's own `RBCONFIG_target_os` read from that target's
`rbconfig.rb`, links Ruby statically, embeds the SoundFont, and lets Gradle
package and sign the APK. There is no
`aapt2`/`javac`/`d8` step of ours: the Compose launcher and the engine host
are Kotlin, and the retired NativeActivity shell is gone.

```sh
# Ruby, per ABI (once; build-apk.sh does it when missing)
ABI=arm64-v8a ./runtime/ruby-android/build.sh all
ABI=x86_64    ./runtime/ruby-android/build.sh all

# build the APK (both ABIs: production), or install on the emulator
nix develop .#default -c ./android/compose/build-apk.sh
./android/dev/install.sh
```

`ABIS=x86_64` is the emulator fast path (`install.sh` passes it);
`ABIS=arm64-v8a` builds phones only; `PROFILE=debug` builds the engine
without optimisations. The project-local debug keystore (not tracked) keeps
in-place updates; use an explicit release signing configuration for
distribution and do not replace a device's installed key.

Each APK ABI carries `libsusanoo.so` (engine, JNI session, Ruby and the
embedded General MIDI bank). `$SUSANOO_SOUNDFONT` points to the bank from
nixpkgs (`soundfont-generaluser-gs`, ~31 MiB per library). Only the bank's
licence is packaged as a separate asset. The build checks that the library
exports the `EngineBridge` JNI symbols and links only public Android system
libraries. The release engine archive uses the same binary per ABI.

Each ABI keeps its own Ruby install and build directory
(`runtime/ruby-android/install/<abi>`, `runtime/ruby-android/build-<abi>`).

### The WASI guest (`WASM=1`, the default)

Every packaged APK runs games in the WASI guest. `build-apk.sh` builds the
guest with `crates/susanoo-guest/build-artifacts.sh` (`GUEST_ROOT`, default
`target/wasm-guest`) and builds each `libsusanoo.so` with the `wasm-host`
feature, so the library embeds the per-ABI AOT module and the Ruby archive. The
build checks that both byte strings are inside the library. The one consumer of
the generated module is `crates/susanoo-app/src/engine_jni/wasm/bundle.rs`:
without a Rust reference the `include_bytes!` constants are dropped and the
library carries no guest.

```sh
nix develop .#default --option builders '' -c ./android/compose/build-apk.sh
```

Which engine runs a game is `crates/susanoo-app/src/engine_jni/backend.rs`, a
pure, unit-tested policy over the build and the run's request
(`debug.susanoo.backend` on Android, `SUSANOO_BACKEND` on the desktop):

* **release Android build**: the guest, with no switch needed. The native
engine is not part of it; `debug.susanoo.backend=native` is refused, and a
release build without a guest refuses to start a game instead of running it
natively. Nothing falls back silently.
* **development Android build** (`PROFILE=debug`): the guest by default, and
the native engine only when the run asks for it explicitly with
`debug.susanoo.backend=native`. That is the comparison mode for taking the same
picture on both engines, and a `WASM=0 PROFILE=debug` build (no guest) runs
nothing until it is asked for. `build-apk.sh` refuses `WASM=0` outside
`PROFILE=debug`, so a comparison build cannot be packaged as a release.
* **desktop**: the developer harness, where the native engine stays the
reference and the guest is opt-in (`SUSANOO_BACKEND=wasm`).

An unknown value is refused on Android; it never falls back to another engine.
The Kotlin `EngineBridge` ABI is unchanged whichever engine runs: what differs
is behind it:

* the game's folder is mounted **read-only** at `/game`, the app's run
directory (`runs/<id>`) writable at `/data` and the game's own saves
directory (`saves/<name>-<hash>`, the one the native engine and the launcher
use) at `/save`, so a save made by one backend is found by the other;
* the start-up stages the host polls (`nativeStage`/`nativeStageText`) are
the guest's: reading the files, starting the Ruby engine, running;
* the frame loop paces the guest at the game's own rate
(`susanoo_guest_frame_rate`, 40 or 60 for the RPG Maker engines) and the
player's speed multiplier, without a burst of catch-up frames after a long
frame, a pause or a trip to the background;
* stop, pause, resume and the app's lifecycle park or end the loop: they are
the host's, and a `Background(true)` is never sent to the guest (its engine's
halt would wait on the thread that has to acknowledge it);
* input reaches the guest as the native events the JNI calls already queue
(`susanoo_guest_event_v1`, a key with its repeat flag and modifier mask);
* the picture is presented from inside the guest's frame through the same
renderer and surface lifecycle as the native engine, and the last picture is
put back after a surface comes back or is resized;
* the sound is the guest's own 48 kHz mix, played through
`guest_audio::Output` (a bounded ring drained by the device's callback). A
device that cannot play 48 kHz gets no stream, and the game runs silently.
* the guest's own output is the WASI stdout and stderr the host inherits
(`System.puts`, a script's `puts`, the error that ended a run); an Android
application has neither, so the backend points both at logcat
(`engine_jni/wasm/stdio.rs`), each line under the engine's `susanoo` tag with a
`guest:` prefix.

The guest is unpacked once per Ruby archive into `<app data>/wasm`.

What this backend does not do yet, deliberately: the services the engine asks a
window for (the soft keyboard, fullscreen, keeping the screen on) are the guest's
own window state, so the host's `nativePollIme`/`nativePollFullscreen`/
`nativePollKeepScreenOn` answers do not change in a guest run; the companion
channel and save states are the guest's to wire.

What the guest has been shown to do on a device (`emulator-5554`, API 35,
GLES through ANGLE over Mesa llvmpipe, `debug.susanoo.gpu_backend=gl`): with
no `debug.susanoo.backend` set at all, the test game boots in the guest
(`engine: this run boots the game in the WASI guest`, `wasm: the guest is …`),
draws every scene and ends `SANITY: DONE 38 ok, 0 failed`. Its `http` step
reports the documented offline refusal (`Failed to GET … (network
unavailable)`), its `saves` step writes into `/save` while `game=.` and the
game folder stays untouched, and a `KEYCODE_C` reaches the guest's `Input`
(`SANITY: OK input pressed`). The guest's 48 kHz stream plays through AAudio.

All 17 scene frames under `tests/golden` were regenerated by the guest and by
a `PROFILE=debug WASM=0` native comparison build on the same device: the two
sets are **byte-identical** (17/17, `cmp`), so the guest draws exactly what the
native engine draws. The checked-in goldens themselves are older (0.1.0,
commit `7ac18b0`) and do not match *either* engine on this line — the same
per-file error for both, `if_wrapped_tileset` included, after `eca63ec`
changed when `Bitmap.max_size` is read. That is a pre-existing golden staleness
on the Android line, not a WASI difference; regenerating them is a separate,
deliberate renderer decision.

A release APK also refuses `debug.susanoo.backend=native` at run time: the
session ends with `state FAILED` and the screen shows *the native engine is not
part of a release Android build; this build runs games in the WASI guest only*
(`rc -4`, reason polled from the session).

* `http`: the guest has no network by design (`http_host`'s
`cfg(target_os = "wasi")` branch answers "network unavailable"). The fixture
does not skip the step: it asserts that documented refusal, so a guest that
reached the network would fail too. No network access is added to the guest.
* `saves`: the check measured `File.file?` on a **bare** save name, which the
save overlay answers from `System.data_directory`, so it found its own write
and failed on both engines. It now lists the game folder itself before and
after the writes — `.` for the native engine, the guest's `/game` preopen — and
fails only if a save name appears there. `Susanoo.guest?` is the one new Ruby
surface method, used by the fixture to declare the WASI differences a game
cannot observe.

### The native engine in a release APK

A release Android build contains **no native engine and no native CRuby**. The
native thread body is left out by `cfg` (`engine_jni.rs`), `start_session`
refuses every request but the guest (`backend.rs`), and the linker drops the
unreachable engine with it: in the built libraries (`x86_64` and `arm64-v8a`)
there are zero `rb_*`/`ruby_init` symbols and no statically linked Ruby
extension marker, and `build-apk.sh` fails the build if a release APK ever
carries CRuby again. The guest's Ruby 3.4 is inside the embedded AOT module and
Ruby archive. What remains is a *build-time* input: `susanoo-app` is one crate
for both sides, so `runtime/ruby-android/install/<abi>` is still needed to
compile `susanoo-ruby` for the Android target (rb-sys), even though no byte of
it ships. Removing that prerequisite is the remaining crate untangling
(splitting the shared records from the engine runtime behind a feature); it is
not needed to keep a release APK from running or linking the native CRuby.

The libretro core (`crates/susanoo-libretro/build-android.sh`) is the opposite
case on purpose: its **default** runtime is this engine, so
`libsusanoo_libretro.so` carries the native CRuby statically and the script
refuses an artifact without the CRuby extension marker. The optional guest core
(`RUNTIME=wasm`) is in the position above: no marker, and this ABI's AOT module
and Ruby archive embedded byte for byte (`docs/libretro.md`, *Runtimes: the
native engine by default, WASM optional*).

`susanoo-app/build.rs` (feature `wasm-host` only) stages the two inputs,
`SUSANOO_GUEST_AOT` and `SUSANOO_GUEST_STDLIB`, into `OUT_DIR` as
`SUSANOO_GUEST_AOT` and `SUSANOO_GUEST_STDLIB`, and writes
`OUT_DIR/susanoo_wasm_bundle.rs` with `SUSANOO_GUEST_BUNDLED: bool`,
`SUSANOO_GUEST_AOT_PATH`, `SUSANOO_GUEST_STDLIB_PATH`, `SUSANOO_GUEST_AOT` and
`SUSANOO_GUEST_STDLIB` (byte slices). Set both inputs or neither; with neither,
the bundle is empty and `SUSANOO_GUEST_BUNDLED` is `false`. The script reruns
on changes to either variable or either input file.

### Publishing a GitHub release

`main` is the development branch. Pushes to `main` and pull requests run CI
checks but do not build APKs. To build a debug APK on demand, use **Run
workflow** in the **APK** workflow on GitHub Actions. The `release` branch
tracks the source snapshot chosen for distribution. For an exact published
build, check out its version tag.

When a snapshot is ready, update the version and add its `## [X.Y.Z]` section
to `CHANGELOG.md` on `main`. After CI passes, fast-forward `release` to the
reviewed commit and push it **before** pushing the annotated version tag:

```sh
git fetch origin
git switch release # first time locally: git switch --track origin/release
git merge --ff-only origin/main # or use the reviewed commit SHA instead
git push origin release
git tag -a vX.Y.Z -m 'Susanoo X.Y.Z'
git push origin refs/tags/vX.Y.Z
```

A branch push alone does not publish. The APK workflow accepts a pushed `v*`
tag only if it points to the remote `release` tip when the build starts. It
then publishes the signed APK, the engine and symbols ZIPs, and `SHA256SUMS`.
Wait for the workflow to succeed before advancing `release` again. Use a new
tag for the next release; do not move a published tag.

### The Compose launcher build (Gradle)

`android/compose/` is the launcher's Gradle build: Kotlin, Jetpack Compose and
AGP, with the toolchain taken from the `.#android` devshell (Gradle 8.14.6,
JDK 21, SDK platform 35, build-tools 35.0.0, NDK 29.0.14206865); the plugin and
library versions are pinned in `android/compose/gradle/libs.versions.toml` and
`android/compose/README.md` lists them. There is no Gradle wrapper on purpose:
`gradle` is the devshell's and the script refuses one older than AGP needs.

It builds the **application**: the launcher
(`dev.susanoo.app.launcher.LauncherActivity`, the launcher icon entry: the
library, the folder picker and the settings, over the Kotlin data layer in
`android/compose/app/src/main/kotlin/dev/susanoo/app/data`) and the engine host
(`engine/kotlin`, `GameActivity` in the `:engine` process). The manifest
declares the shared-storage permissions the library needs
(`MANAGE_EXTERNAL_STORAGE`, and `READ_EXTERNAL_STORAGE` through API 32 /
`WRITE_EXTERNAL_STORAGE` through 29). `SmokeActivity` is a development screen,
not an entry point. The launcher icon and `app_name` live in
`android/compose/app/src/main/res` (moved from the retired shell), the signing
key is `android/debug.keystore`, and the retired NativeActivity packaging
(`android/app`, `android/build-apk.sh`) is gone.

```sh
nix develop .#android --option builders '' -c ./android/compose/build-smoke.sh            # build + verify
nix develop .#android --option builders '' -c ./android/compose/build-smoke.sh --install  # ... install on emulator-5554
nix develop .#android --option builders '' -c ./android/compose/build-smoke.sh --smoke    # ... launch and check
```

The devshell also has `compose-build` and `compose-smoke` for the same two
things. The script never uninstalls anything and only addresses `emulator-*`
(`SERIAL`, default `emulator-5554`). It verifies the signature against the
project keystore, the packaged `dev.susanoo.app` / `LauncherActivity` / version
code, that no `libsusanoo.so` or `libruby.so` was packed, and that the
permissions are exactly the shared-storage set; then it opens the launcher
through its icon (`monkey -c LAUNCHER`, after granting `MANAGE_EXTERNAL_STORAGE`
with `appops … --uid`, as ALLOW ACCESS does), reads the Compose semantics tree
back (`uiautomator dump`), and finally starts the development screen explicitly
and taps its button. `android/compose/README.md` has the details, including how
`jniLibs` are staged for the cutover.

### The engine host (Kotlin, process `:engine`)

`engine/kotlin` is the Kotlin half of the engine and the only code that names
its JNI symbols (`dev.susanoo.app.engine.EngineBridge`, exported by
`engine/jni`). `GameActivity` runs in its own process (`:engine`), owns the
game's `SurfaceView` and draws the start-up, pause and error overlay around it;
the launcher starts it with an explicit, non-exported intent (game folder, title,
optional fast-forward list) and stays alive while the game runs. The game is
started only once `nativeSurface` has attached a generation; the start-up
overlay lasts until the first *game* frame; surface generations grow
monotonically, and a generation destroyed while its attach is in flight is
released in the same serialized task. `engine/README.md` has the contract, the
rules and the JVM tests (`gradle :app:testDebugUnitTest`), which run without the
native library. The engine itself is not packed into this APK yet
(`engine/jni` is a separate slice), so PLAY opens the engine screen and it shows
the library's absence in its error panel; `build-apk.sh` and the NativeActivity
shell are retired with the NativeActivity shell.

## Emulator

`nix develop .#emulator` provides the emulator and an API 35 x86_64 image; the
x86_64 APK runs under KVM.

```sh
nix develop .#emulator -c ./android/emulator.sh start          # headless
nix develop .#emulator -c ./android/emulator.sh start --window # with a window
```

The AVD is shaped like a Pixel 10 Pro XL and lives in `.android/`.

## Storage access

Games live on shared storage, so the app needs `MANAGE_EXTERNAL_STORAGE`.
Nothing is asked for on start-up: the system screen would cover the library
before the player has seen it. Instead the library reports the state the host
hands it (`App::set_storage_access`, fed by `MainActivity.hasStorageAccess`
over JNI):

- while the permission is missing, the content area says
  `NO ACCESS TO SHARED STORAGE` with a 48-point `ALLOW ACCESS` button, and an
  empty library says `NO STORAGE ACCESS` instead of `LIBRARY IS EMPTY`;
- `ALLOW ACCESS` calls `MainActivity.requestStorageAccess`, which opens the
  system's "All files access" page for the app (before Android 11, where that
  page does not exist, it asks for `READ_EXTERNAL_STORAGE` instead);
- Scan is refused with a message while access is missing, because a scan of
  unreadable roots finds nothing and would drop every game from the library;
- the permission is re-read when the activity resumes (or regains focus), so
  coming back from the system screen clears the notice and says "Access to
  shared storage granted. Press Scan to look for games." — the scan stays the
  player's next tap, never an automatic one.

On the desktop `has_storage_access` returns `None` (`crates/susanoo-app/src/android.rs`)
and none of this appears. On the emulator, grant or revoke it with the system
screen, or directly:

```sh
adb shell appops set --uid dev.susanoo.app MANAGE_EXTERNAL_STORAGE allow
adb shell appops set --uid dev.susanoo.app MANAGE_EXTERNAL_STORAGE ignore
```

`Environment.isExternalStorageManager` reads the *uid* mode, so the `--uid`
form is the one that changes what the app sees; the package mode alone does not.

## Save data

Susanoo does not write saves or per-user `mkxp.json` into game folders. Each game
uses its own directory under `<app data>/saves/`, named from the game's folder
name and a short hash of its canonical path, for example
`saves/Gra-1a2b3c4d/`. On Android `<app data>` is `files/data/susanoo/`. The
engine receives the path as `susanooDataPath` in its config; the engine uses
it instead of its own preference directory. The name does not depend on the
displayed title, so renaming a game in Susanoo does not move its saves. Moving
or renaming the game folder does, because the path is part of the name.

### Pokémon Essentials

Essentials decides the save location itself: `SaveData::FILE_PATH` is
`System.data_directory + '/Game.rxdata'` when that directory exists, and
Infinite Fusion's MultiSaves plugin puts its slots next to it (`File A` …
`File H`, `Auto 1`, `Auto 2`, plus `Backup000.rxdata` and friends). Susanoo
creates the directory and passes it as `susanooDataPath`, so `System` reports it
back and every one of those files lands there, never in the game folder. The
generated test game asserts exactly this: it writes `Game.rxdata`, `File A.rxdata`,
`Auto 1.rxdata` and `Backup000.rxdata` through `System.data_directory`, fails if
any of them appears in the game folder, and leaves them behind so the launcher
has something to count.

### Stock RPG Maker XP/VX/VX Ace

The stock save screens do not use `System.data_directory`: they open a bare name
in the game's working directory (`Save1.rxdata` with `File.open(name, "wb")` and
`Marshal.dump`, `Save2.rvdata`, `Save3.rvdata2`) and ask
`Dir.glob('Save*.rxdata')`/`Dir.glob('Save*.rvdata2')` whether a save exists (the
title screen's "Continue"). The engine's save overlay points exactly those names
at the game's per-game directory, so saving, loading, the slot windows'
`FileTest.exist?`/`File.mtime` and the title's glob all see the same files
there, and nothing is written into the game folder. A save an earlier version
left in the game folder still loads (nothing is moved or deleted from it), and
the next save of that slot lands in the game's directory. Names with a folder,
other extensions and absolute paths are untouched, so packaged data keeps
loading from the game; `docs/saves.md` lists the covered calls and the gaps.

Save counts in the launcher therefore differ by location:

- in the game's save directory every `*.rxdata`, `*.rvdata` and `*.rvdata2` is a
  save, because a game may name its slots anything (Essentials does), and the
  directory holds nothing else of the game's;
- in the game folder only the names RPG Maker and Essentials themselves use are
  counted — `SaveN`, `Game`, `Game_N` — so the game's own `Data/System.rxdata`
  and map files are not mistaken for saves.

A file with the same name in both places counts once.

Files from earlier Susanoo versions are not moved or deleted, and nothing
migrates them. Before the change, on Android, every game wrote into the shared
internal `files/` root, one directory for all games. Those saves are not
listed under any game. To use one, first back up the `files/` root. Then launch
the game once so its directory exists, identify which game the save belongs to,
and copy (do not move) the file into that game's directory. Never copy one save
into several games. On desktop the change applies too, since the desktop build
is hosted: old saves sit in the engine's old preference directory for the game
title (`SDL_GetPrefPath`, under `~/.local/share`; the exact directory depended
on SDL), and must be copied the same way into the matching
`~/.local/share/susanoo/saves/<folder>-<hash>/`.

## Android-specific behaviour of the Rust engine

The engine is Rust now, so these are the places where Android differs from
the desktop, not patches to a vendored C++ tree. See `docs/rust-engine.md`
for the whole picture.

| File | Change | Why |
|---|---|---|
| `crates/susanoo-app/src/startup_host.rs` | the start-up runs on the engine's own thread | the host owns `main` and the window |
| `crates/susanoo-app/src/startup_host.rs` | `chdir()` into the game folder (`--mkxpz-game-folder=`) | no working directory on Android |
| `crates/susanoo-app/src/startup_host.rs` | the screen saver stays off for the run | the display must not sleep during play |
| `crates/susanoo-app/src/event_loop.rs` | the host event filter (the pad sees touches before the engine does) | the pad must see touches first |
| `crates/susanoo-app/src/event_loop.rs` | the window size comes from the drawable at start | otherwise the renderer keeps its 640x480 default |
| `crates/susanoo-app/src/event_loop.rs` | a window resize request is ignored on Android | the window always fills the surface |
| `crates/susanoo-app/src/event_loop.rs` | background and foreground events halt and resume the engine's threads | the app's lifecycle, not a window event |
| `crates/susanoo-app/src/window.rs` | a lifecycle event is queued only while the engine runs, and every background is answered by exactly one foreground | a background queued for no engine halted the next game's loop at its start-up screen, with no frame |
| `crates/susanoo-app/src/graphics_engine.rs` | overlay and layout callbacks | Susanoo draws and places |
| `crates/susanoo-app/src/config_host.rs` | `--mkxpz-config=` | Susanoo's settings without touching the game folder |
| `crates/susanoo-app/src/window.rs`, `graphics_host.rs` | fast-forward speed | a higher frame budget, spent on steps of the game: past the display's rate the frame is stepped and not presented (`docs/rust-engine.md`, *The two clocks*) |
| `crates/susanoo-app/src/rgss_input.rs` | keys from the host snapshot | no tap is lost between frames |
| `crates/susanoo-app/src/movie_player.rs` | movie soundtrack and a dead-decoder timeout | movies play through Susanoo; a bad file no longer hangs |

## The engine-only Compose path (JNI)

The launcher's activity is a `NativeActivity` and runs winit's loop. A second,
internal Android entry point now exists for a `ComponentActivity` whose UI is
Compose (its own `:engine` process in the same APK): it starts the engine with
pure JNI, no winit loop at all. The launcher is untouched while the transition
lasts; both paths share the engine, the save paths and the settings.

`crates/susanoo-app/src/engine_jni.rs` owns the JNI side, and the Kotlin class
is `dev.susanoo.app.engine.EngineBridge` (the Kotlin host is a separate piece of
work). The symbols are `Java_dev_susanoo_app_engine_EngineBridge_native*`; every
entry point is panic-safe, and each may be called from any thread.

### Contract

| Call | Meaning |
|---|---|
| `nativeCreate(context: Context, density: Float): Long` | Call first. Initialises `ndk_context` with the application context for the Android audio backend, sets `$HOME` and `$XDG_DATA_HOME` to the app's private storage, and answers a session handle (`0` on failure). The WASI guest and its Ruby archive are embedded in the library. |
| `nativeStart(handle, gameDir, title): Int` | Prepares the launcher's own `GameLaunch` (`runs/<id>/susanoo-engine.json`, `saves/<name>-<hash>`) and starts the engine on the `engine-jni` thread. `0` accepted, `-1` bad handle, `-2` this session already started, `-3` the engine already ran in this process, `-4` preparation failed (pollable). |
| `nativeStop` / `nativeDestroy` | Ask the engine to quit (async) / end the session (quits first if needed; safe twice). |
| `nativePause` / `nativeResume` | Balanced lifecycle halt: one foreground event per background event. |
| `nativeFocus`, `nativeResize(handle, w, h, generation)` | Focus; the drawable in pixels for the announced surface generation (a stale generation is ignored). |
| `nativeSetGamePaused(handle, paused)` | The player's true pause, independent of the halt: the RGSS thread parks at a frame boundary, the clock is re-armed on the way out and the audio callback writes silence without advancing the mixer. |
| `nativeSetSpeed(handle, multiplier)` | Fast-forward multiplier (`1.0` normal). |
| `nativeKey(handle, keyCode, pressed, repeat, metaState)` | Android `KeyEvent` key code and meta state; Rust maps them to the engine's USB-HID scancodes and modifier mask. Back has its own call (`nativeBack`), not a key code. |
| `nativeText`, `nativeTouch(id, phase, x, y)`, `nativeBack` | Committed IME text; fingers in surface pixels (normalised against the drawable); the system Back. |
| `nativePadButton(handle, deviceId, keyCode, pressed)`, `nativePadAxis(handle, deviceId, axis, value)` | A physical pad in Android key codes and `-1..1` axis values; the pad's D-pad/stick routing and the on-screen pad's hiding are the engine's. |
| `nativeState(handle)` | `0` created, `1` starting, `2` running, `3` ended, `4` failed. |
| `nativeStage(handle)` / `nativeStageText(handle)` | The start-up's stage (`0` idle, `1` sounds, `2` files, `3` fonts, `4` engine, `5` running) and its line for a splash. |
| `nativeExitCode`, `nativeTakeError(handle)` | The engine's status, and the whole fatal reason (or the engine's next message box), taken once. |
| `nativeFirstFramePresented(handle)` | True once a frame of the game actually reached the surface: `render::present`'s own answer (a swapchain image was acquired and presented), not a composition. |
| `nativePollIme`, `nativePollKeepScreenOn`, `nativePollFullscreen` | The engine's own requests, consumed on read. |
| `nativeSurface(handle, surface, w, h, generation)` / `nativeSurfaceGone(handle, generation)` | The `SurfaceView`'s lifecycle. Generations start at 1 and only grow (`0` is the renderer's "nothing attached"). `0` accepted (the attach is queued on the surface's own thread), `1` rejected (stale generation, null handle, no size, or a JNI failure). |

### The engine's window, without winit

`window.rs` keeps its winit path; while a JNI session owns the process it
answers from the session instead:

- `drawable()` and the display size come from the surface size the platform
  announced (the session's fallback), so the engine's layout and the touch
  mapping agree with the picture;
- the window operations (`request`) are captured rather than performed, and the
  Kotlin host polls the ones it can honour (soft keyboard, screen-on,
  fullscreen);
- a message box is logged and polled, never waited on: the engine's repaint
  wait ends at once, because a dialog belongs to the activity;
- `keyboard_shown()` follows the engine's last IME request;
- the host's egui layer is **not** drawn (`engine::draw_overlay` returns while
  the session is active): Compose owns the pad, the splash and the menus. The
  legacy `NativeActivity` path installs and draws them exactly as before.

The engine's start-up, event loop, frame cycle, clocks, audio and Ruby stay the
same code; the events the Kotlin side pushes go into the queue `event_loop.rs`
already reads.

### The surface

`main_surface.rs` owns the `ANativeWindow`. The JNI side keeps the
generations: a surface attaches on a background thread (the first attach opens a
GPU device and blocks, and the Kotlin UI thread must not wait for a driver),
`nativeSurfaceGone` for that generation detaches synchronously and cancels an
attach still in flight (so a surface the platform destroyed is never installed),
and `nativeResize` applies only to the announced generation. The engine's thread
waits (bounded, 10 s) for an attach already in flight before the start-up, so the
driver's probe comes before the run's own device, as `main_surface` requires.

### Saves and settings

The session sets the same `$HOME`/`$XDG_DATA_HOME` the launcher uses
(`files/` and `files/data/susanoo/`), and prepares the launch through
`susanoo_core::engine::prepare` with the launcher's `runs/<id>` directory: a
game started from the library and one started from the Compose host read and
write the same `saves/<name>-<hash>` directory and the same engine settings.
Nothing is written into a game folder.

### Limits

- One engine run per process: the Ruby VM is made once, so another game needs a
  new `:engine` process (the launcher process is never affected).
- The Kotlin side does not exist in this repository yet; the ABI above is the
  contract it is written against.
- Verified here: the Rust gates and an Android cross-compile. The end-to-end
  path on the emulator (Compose activity, surface, input) is **not** verified.

## What was verified on the emulator

Each item below was done by hand on the emulator (`dev.susanoo.app`, Pixel 10
Pro XL geometry) and checked in the app itself or in its files, not inferred
from the code:

| Check | How it was confirmed |
|---|---|
| a settings row toggles | tapping *Debug mode* wrote `"debug": true` to `files/.config/susanoo/settings.json` |
| a slider moves and saves | dragging *scale* to the end wrote `"scale": 1.35` to `files/data/susanoo/pad-presets.json` |
| the pad editor works | *Edit layout* → *Add* added a button and enabled Remove/Undo, *Undo* removed it, the key picker appeared for the selection |
| tabs switch | *FAVORITES* showed its empty state, *LIBRARY* returned to the cards |
| a card starts a game | tapping the test game's card launched it in the same process |
| the scan is right | `game-library.json` held both games with their own paths, `"engine": "rgss1"`, and a cached cover for Infinite Fusion |
| the test game runs | `SANITY: DONE 13 ok, 0 failed` in logcat |
| the test game's MIDI is audible | `audio: soundfont GeneralUser-GS.sf2 (bundled), 287 presets`, then `SANITY: OK midi` (the step asserts the stream advances) |
| Essentials-style saves go to the game's own directory | `SANITY: INFO saves dir=…/saves/SaveTest-22a7701c`, the four files listed there, none in the game folder, `SANITY: DONE 14 ok, 0 failed` |
| the launcher counts them | `game-library.json` reports `"saves": 4` for that game after a rescan |
| the path cache is listed by Susanoo | test game: `fs: path cache 10 entries in 8 ms (fresh)`, then `1 ms (cached)` on the next launch |
| a game inside `Game.rgssad` runs | `archive: host open Game.rgssad version 1 ok`, then `SANITY: DONE 13 ok, 0 failed` |
| each game has its own data directory | `saves/SusanooTest-2c9ff290` and `saves/SusanooPacked-518df952` after launching both; `susanoo-engine.json` carries that game's `susanooDataPath` |
| the renderer is named in the log | `gpu: SwiftShader Device (Subzero) via Vulkan (cpu, )`, `render: presenting with Vulkan: the driver accepts a surface for this window`; on the fallback `via OpenGL ES` and `presenting with OpenGL ES` |
| a pad's D-pad path works | `adb shell input keyevent KEYCODE_F1` opened SETTINGS and `KEYCODE_ESCAPE` closed it — the same key events a pad's D-pad produces |
| the system Back path works | `KEYCODE_BACK` closed the picker, then the settings, cleared a search filter, left the task at the root, and opened/closed the test game's pause menu; with the IME up the first press only hid it (`ImeTracker: onShown` again after a tap) and the next press navigated, in the library and in the test game's `KEY` field; repeated with `persist.wm.debug.predictive_back=0` |
| the manual order is saved | `game-library.json` holds `"manual_order": 0, 1, 2` for the three games |
| Infinite Fusion runs | `Bgm(0) Audio/BGM/INTRO_music_cries`, then `Pokemon Red-Blue Opening`, then `audio: the mix is audible` |

## Troubleshooting

| Symptom | Cause |
|---|---|
| `dlopen failed: library "libsusanoo.so" not found` | the manifest's `android.app.lib_name` and the packed library disagree |
| Missing Ruby symbols during Android linking | Rebuild the target Ruby archive with `ABI=<abi> ./runtime/ruby-android/build.sh all` in the Android devshell. |
| `android: a JNI call failed` | `MainActivity` was not reachable through the app's class loader (`ndk_context`) |
| `No script file has been specified` | storage permission, or the wrong game folder |
| `audio: no audio output device` | cpal found no AAudio device; the game runs silently |
| `cannot load such file -- zlib` | Ruby was built without its zlib extension |
| `android: a second entry; restarting the process` | the activity was recreated in a live process; `android_main` relaunches instead of starting the engine twice |
| `window: insets … px … -> top …, right …, bottom …, left … points` | the window's real `WindowInsets`, converted once: what the library lays out inside |
| `window: starting <game> from …` | PLAY was taken; the "Starting …" screen is up and the engine's thread is coming up |
| `engine: sounds ready … ms after the thread started` | the SoundFont cost, now paid on the engine's thread instead of the window's |
| `window: the game's first frame after … ms; handing it the screen` | the start-up finished: the splash goes and the game owns the window |
| `window: back to the library: …` | the start-up failed before any frame; the library returns with that message |
| `back: ignored while the game is starting` | Back during the splash: the start-up cannot be cancelled |
| `window: a second PLAY while a game is starting; ignored` | the double-tap guard (`start_gate`) |
| nothing draws | neither backend offers a surface for the window (`render: no surface on any backend …; nothing can be presented`) |
| the pad draws on the OpenGL ES fallback but the game is black | the emulator's GLES (`-gpu swiftshader_indirect`) does not rasterize into offscreen framebuffers; boot it with `SUSANOO_EMULATOR_GPU=angle_indirect` (`docs/renderer.md`, *Backends*) |

## Known gaps

- Saves written before per-game directories are not migrated; see *Save data*
  for how to copy one by hand.
- Moving or renaming a game folder starts it with an empty save directory;
  the old one stays where it was.
- A large game's first path cache is listed by Susanoo (see Path cache); the
  Android figures are from the test game (10 entries, 8 ms); Infinite Fusion's
  28 723 entries were measured on desktop only (80 ms fresh, 42 ms cached).
- Each archive entry is opened whole into memory (see Archives), so a large
  movie inside an archive costs its own size in RAM.
- The screen is presented with Vulkan by Susanoo's own renderer
  (`docs/renderer.md`), and OpenGL ES when Vulkan cannot give a device or a
  surface for the window; a device that offers neither cannot run the app. The
  backend and adapter in use are in the log (`gpu: <adapter> via <backend>`,
  `render: presenting with <backend>: …`), and
  `debug.susanoo.gpu_backend` (`vulkan`, `gl`, `auto`, or an order) pins one;
  `adb shell setprop debug.susanoo.gpu_backend gl` is how the fallback is
  exercised on a device whose Vulkan works.
- A physical pad works through its own source (`pad_source.rs`, see Game
  controller), and the emulator exercises the whole path with a virtual
  gamepad (`tests/pad/`): buttons, D-pad, stick, deadzone, hot-plug and the
  on-screen pad's hiding. What is *not* verified is real hardware: a pad whose
  D-pad is a hat axis, a vendor's key layout, a bluetooth pad's timing, and a
  pad attached before the app starts.
- The Android system Back button is wired (`Event::Back`): in a game it
  toggles the pause menu, in the library it dismisses the top layer, and at the
  library root it leaves the task. Both platform paths were exercised on the
  API 35 emulator (predictive back on and off); an API 28–32 image itself was
  not available.
- The engine's pad bindings are fixed, with no remapping; the pad's own
  buttons reach the engine's controller table, not the keyboard.
