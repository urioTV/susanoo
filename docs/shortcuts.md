# Per-game keyboard shortcuts

Some games ask for a keyboard key that no RGSS button stands for. Infinite
Fusion is the case the player reported: **D is not bound to anything**. RGSS
binds A, B, C, X, Y, Z, L, R, Shift, Ctrl, Alt and the function keys; every
other key reaches the engine's raw key state and no `Input.press?` button. A
game's own scripts can still read it — that is what `Input.raw_key_states` and
`Input.pressex?(:D)` are for — but the on-screen pad has no way to send it
except by pressing the physical key.

This is that way: a **per-game profile** of shortcuts. A shortcut is a real
keyboard key (a USB HID scancode, the same numbering the engine's key state
uses), sent by a pad button the player chooses, by a button on the **Extra Keys**
bar, and by the second screen's panel.

> **Status (Android-only tree).** The model, the file format, the editor and the
> Extra Keys bar are Kotlin in `android/compose/app/src/main/kotlin/dev/susanoo/app/controls/`,
> with JVM tests. The engine side is in place: the key latch takes a shortcut as a
> keyboard press with its own source (`crates/susanoo-core/src/key_latch.rs`), and
> the JNI export `nativeScancode` delivers one raw key edge
> (`crates/susanoo-app/src/engine_jni.rs`). **Not wired yet:** no Kotlin code
> declares `nativeScancode` in `EngineBridge`, `GameActivity` does not draw the
> Extra Keys bar, and the second screen's panel is not created. Nothing here has
> been run on a device or an emulator for the Kotlin host. The Rust `shortcuts`
> and `overlay` modules that earlier versions of this file described were removed
> with the egui application.

```sh
# where the profile lives (Android): the game's own data directory, next to its saves
adb shell run-as dev.susanoo.app cat \
  files/data/susanoo/saves/<game>-<id8>/shortcuts.json
```

`<game>-<id8>` is the directory the engine reports for the game
(`nativeGameDataDir`, which is `susanoo_core::engine::game_data_dir`), so the
path is the same one the saves use.

## What it is not

It does not look for D in a game's scripts, map a game's keys, or guess what D
means. Runtime detection cannot be complete: a game may read the raw key state
in a loop, bind it to a menu of its own, compare a virtual key instead of a
scancode, or use it not at all, and all of that changes between versions of the
game and between its mods. Any rule derived from a script scan would be wrong
for the next game, wrong for the next mod, and silent when it is wrong. The
player says which key, and the game decides what it means.

## The model

`controls/Shortcuts.kt` (a port of the earlier Rust `susanoo_core::shortcuts`;
no UI, no Android types in the model itself):

* a **key**: a scancode, chosen from the editor's list (A–Z, 0–9, the arrows,
  Enter, Esc, Space, Tab, Shift, Ctrl, Alt, Backspace, Del, Ins, Home, End,
  PgUp, PgDn, the punctuation keys, F1–F12 and the keypad digits). The list is
  `KEY_CHOICES`; its names are the binding tables' names, so a key a
  `keybindings.mkxp*` file spells is the same key here.
* a **pad button**: optional, an index in the engine's controller numbering —
  `BUTTON_CHOICES`: A, B, X, Y, Select, Start, L3, R3, LB, RB. The D-pad is not
  offered: it is how a game moves and how the launcher is navigated.
* **on the bar**: whether the Extra Keys bar shows a button for it (`touch`,
  on by default).

Nothing is assigned by default, and **no key such as D is bound to any button
out of the box**. A pad button that quietly stopped doing its own job in every
game would be a trap; a shortcut exists once the player makes one. "Restore
defaults" is therefore the empty profile.

Conflicts are resolved by the model, not by luck:

* one pad button sends one key: giving a button to a row takes it from whichever
  row had it (that row keeps its key and loses the button);
* one key is one row: editing a row onto another row's key drops the other row,
  so the bar's label is never ambiguous;
* at most eight rows (`MAX_SHORTCUTS`).

## The file

`<game data directory>/shortcuts.json`, next to the game's saves and never in
the game's folder. The directory is the game's stable identity, the same one the
saves use (`ShortcutsStore.inGameDataDir(gameDataDir)`; the engine decides the
directory, `susanoo_core::engine::game_data_dir`: the folder name plus the first
eight hex digits of an FNV-1a hash of its canonical path). A renamed title does
not move the profile, and two games with the same folder name in different
places keep their own.

```json
{
  "version": 1,
  "shortcuts": [
    { "key": "D", "pad_button": "A", "touch": true }
  ]
}
```

One file of its own: writing it never rewrites `pad-presets.json`,
`settings.json` or the library. The write is atomic (a temporary file and a
rename, through `AtomicFiles.kt`), so an interrupted save cannot truncate a
profile. Loading is tolerant: an unknown key name is dropped rather than sent as
something else, a duplicate row is skipped, an unknown pad name means "no
button", and a file from a newer version is refused (the game keeps no shortcuts
rather than half of them). `SCANCODE_<n>` is accepted for a key the editor does
not list, which is what a hand edit of a rare key looks like.

## In the player's hands

**Pause menu → Controls.** The page lists each shortcut as
`Key D — pad A · bar`, opens a picker of every key, a picker of every pad button
(`A (A)`, `START (Start)`, …), a "Press a button…" row that listens for the next
press of a physical pad button, a `Bar` switch and `✕`. Under each row the
editor spells out what it will do: `keyboard scancode 7 · pad button 0 sends it
instead of its own action`. The word *keyboard* and the scancode are what make a
shortcut unambiguously **keyboard D** (scancode 7) and not RGSS's Z (which the
default bindings put on the same physical key) and not the pad's `A`.

`Restore defaults` empties the profile.

The editor is `ShortcutsEditorScreen.kt` (Compose) over `ShortcutsEditorController`.
It is not reachable from the app yet: the launcher's Controls screen
(`ControlsScreen.kt`) opens the pad editor only, and `ShortcutsEditorScreen` is
wired in `ControlsEditorSample.kt` as an example. The intended page layout above
is the earlier Rust editor's; the Kotlin screen's own behaviour is not checked
against it here.

**The Extra Keys bar** is the compact row at the top edge of the screen with one
button per shortcut that is on the bar, labelled with its key. It is drawn
whether or not the full pad is showing, so a player whose controller hid the
on-screen pad still has it. A button is **held**, not tapped: a game reading
`Input.raw_key_states` sees the key go down when the finger lands and up when it
leaves, exactly as from a keyboard. It is not drawn under a menu, which owns the
screen. (`ExtraKeysBar` in `OnScreenControls.kt`; not yet on the game screen.)

**The second screen's panel** shows the same shortcuts as an `EXTRA KEYS` row
below its own controls (pause, speed, keyboard, Shift/Q/W), so nothing the
player already knows moves. Each button is held while a finger is on it, and the
panel's own source is released when the panel stops drawing the controls — a
surface that goes away cannot leave a key down. The panel is a Kotlin
`Presentation` that is not created yet (`display/`).

## Conflict behaviour, exactly

* **A pad button with a shortcut replaces its own action while a game runs.**
  Pressing it sends the shortcut key and the engine never sees the pad button:
  not its binding, not `Controller.pressex?`, not Start's "B". The launcher still
  navigates with the same buttons, because a shortcut is only sent during a game.
* **The system Back button is not assignable and stays Susanoo's.** It is a
  semantic event (the activity's Back handling in `GameActivity`), not a pad
  button, and the editor never offers it: a key that also leaves the menu is a poor game key.
* **A press and its release belong together.** A pad button remembers which key
  *it* pressed, so a release lifts that key even when the player edited the
  profile while the button was held (`ControlsSession`).
* **One source letting go never lifts another source's press.**
  `susanoo_core::key_latch::Source` records who holds a key: the physical
  keyboard, the pad, a shortcut from a pad button, from the bar, from the panel.
  Type D on a keyboard while a shortcut holds D and release the shortcut: D
  stays down until the keyboard lets go, and the other way round.
* **A lost surface lets go of everything it held.** Losing the focus, going to
  the background, a disconnected pad, opening the pause menu and closing it all
  release the keys those sources held (`ControlsSession.releaseAll()`; the engine
  side is `key_latch`'s `release_all`).
* **Basic controls are never touched.** The pad layout, its presets, its auto-hide
  and the panel's basic controls are unchanged: a profile adds keys, it does not
  move or remove a button.

## The keyboard path

The engine reads one key latch: `crates/susanoo-app/src/input.rs` (`keys_hook`,
once per `Input.update`), and `Input.raw_key_states`, `Input.pressex?` and the RGSS
buttons all read that same snapshot (`crates/susanoo-app/src/rgss_input.rs`). A
shortcut presses a scancode the same way the physical keyboard does, with a named
source; the engine cannot tell the two apart. The host's way in is the JNI export
`nativeScancode(handle, scancode, pressed)` (`engine_jni.rs`), which takes a
USB HID edge by engine scancode, so a key no Android keyboard has still reaches
the game. `EngineBridge` does not declare it yet.

## Checks

Recorded as they stand in the tree (static; nothing was run for this file):

* Kotlin, JVM, no device: `android/compose/app/src/test/kotlin/dev/susanoo/app/controls/`
  — `ShortcutsStoreTest.kt` (round trip, tolerant loading, newer version refused,
  the game's own directory), `ShortcutsEditorTest.kt` (conflict rules, the limit,
  restore defaults), `ControlsSessionTest.kt` (sources, release on loss of focus,
  a release after an edit). Run with `gradle :app:testDebugUnitTest` in
  `android/compose`.
* Rust, host: `crates/susanoo-core/src/key_latch.rs` (sources: one letting go does
  not lift another's press, repeats are one press, `release_all` forgets every
  source).
* On the emulator, `tests/shortcuts/` holds a game that reads D and a script that
  checks the path with a real keyboard event and a virtual gamepad. Its README
  describes a path through the launcher's taps that predates the Compose host;
  it is **not verified** for the current tree (`tests/shortcuts/README.md`).
