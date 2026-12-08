# The engine host (Kotlin side)

`engine/kotlin` is the Kotlin half of the engine: the Android activity that owns
the game's window and lifecycle, the Compose overlay around the picture, and the
only place the JNI symbols are named. `engine/jni` (the Rust side, another
slice) is the other half. The Kotlin sources are a source directory of the one
Android application in `android/compose` (`:app`), so the engine host ships in
the same APK as the launcher, under the same id `dev.susanoo.app`.

The Compose launcher (`dev.susanoo.app.launcher.LauncherActivity`, the icon
entry) starts this activity with the explicit intent below. The retired
NativeActivity shell is gone: the engine library is loaded into `:engine`.

## Files

| File | What it owns |
|---|---|
| `EngineBridge.kt` | the `@JvmStatic external` JNI object, library loading, the surface ABI's return values |
| `EngineTransport.kt` | the engine behind an interface (`BridgeTransport` is the real one) so the host is testable without a `.so` |
| `EngineHost.kt` | one game per process: create/start/stop/destroy, pause, speed, input forwarding, polling; `EngineProcess` (the `:engine` process's single host) |
| `SurfaceCoordinator.kt` | the surface generations, attach/release ordering, the serial executor |
| `EngineState.kt` | the ABI's numbers, one poll (`EnginePoll`), the overlay's phase and state |
| `HostActions.kt` | the small action interface the overlay and the future pad use; `FastForwardPolicy` |
| `TextRelay.kt` | the IME's buffer → what `nativeText` receives |
| `GameActivity.kt` | the activity: lifecycle, input, IME, insets, keep-screen-on, Back |
| `EngineScreen.kt` | Compose: the `SurfaceView` and the start-up/pause/error overlays, the IME field, the pad slot, the shortcut-editor slot, `EngineTags` |
| `GameControls.kt` | the game-side control router over one `ControlsSession`: on-screen events, physical passthrough, pad hot-plug, lifecycle release, the `>>` gesture and speed (`FastForward`, `SpeedPolicy`), `EngineControlsSink` (the engine's calls) |
| `GameControlsSetup.kt` | what one game's controls start from: the pad settings, the game's shortcut file (from the engine's data directory), the speed policy; a broken file gives a notice and is never overwritten |
| `GameControlsLayout.kt` | where the picture, the pad and the Extra Keys bar go in the safe area (pure) |
| `GameControlsOverlay.kt` | Compose: the pad and bar overlay, the fast-forward picker, the second screen's controls, the shortcut editor, `GameControlsTags` |
| `../test/...` | JVM tests against `FakeTransport` (no device, no `.so`) |

## JNI contract

`dev.susanoo.app.engine.EngineBridge`, all `@JvmStatic external`:

```
nativeCreate(context: Context, density: Float): Long
nativeStart(handle: Long, gameDir: String, title: String): Int
nativeStop/nativeDestroy/nativePause/nativeResume(handle: Long)
nativeFocus(handle: Long, focused: Boolean)
nativeResize(handle: Long, width: Int, height: Int, generation: Long): Int   // 1 applied, 0 stale, -1 bad handle
nativeSurface(handle: Long, surface: Surface, width: Int, height: Int, generation: Long): Int  // 0 attached, -1 bad handle
nativeSurfaceGone(handle: Long, generation: Long)
nativeSetGamePaused(handle: Long, paused: Boolean)
nativeSetSpeed(handle: Long, multiplier: Float)
nativeKey(handle: Long, keyCode: Int, pressed: Boolean, repeat: Boolean, metaState: Int)
nativeText(handle: Long, text: String)
nativeTouch(handle: Long, id: Long, phase: Int, x: Float, y: Float)          // px; 0 down, 1 move, 2 up
nativeBack(handle: Long)
nativePadButton(handle: Long, deviceId: Int, keyCode: Int, pressed: Boolean)
nativePadAxis(handle: Long, deviceId: Int, axis: Int, value: Float)          // 0 X, 1 Y
// one engine per process, so the polls carry no handle:
nativeState(): Int          // 0 created, 1 starting, 2 running, 3 ended, 4 failed
nativeStage(): Int
nativeStageText(): String?
nativeExitCode(): Int
nativeTakeError(): String?
nativeFirstFramePresented(): Boolean
nativePollIme(): Int       // -1 none, 0 hide, 1 show
nativePollKeepScreenOn(): Boolean
nativePollFullscreen(): Boolean
```

`nativeMessageDismissed` is reserved and not declared yet: nothing in this slice
would call it, and a name the Rust side does not export is better left out than
guessed.

The library is loaded lazily (`EngineBridge.load()`), so a build without the
engine still installs and shows its error screen instead of crashing at class
load.

## Start ordering: no surface, no start

`nativeStart` is **not** called until `nativeSurface` has returned 0 for a
generation. `EngineHost.startGame` only records the request; `startIfReady`
(a main-thread call, from the activity's poll loop) performs the start when the
engine owns a window. A surface that fails to attach, or that is destroyed while
attaching, never starts the game.

The start-up overlay ends on `nativeFirstFramePresented` — the first **game**
frame — not on state 2 and not on a refresh: a refresh frame or a message box
during the start-up must keep the start-up screen up.

## Surface generations

The platform creates and destroys surfaces on the main thread while an attach may
block (the engine probes the GPU there), so:

* every native surface call runs on one dedicated executor; the main thread never
  waits for an attach;
* generations grow monotonically and are never reused;
* `surfaceGone` is called exactly once per attached generation, always after
  `surface` returned 0, never concurrently with it;
* a generation destroyed **before** its attach ran is never attached;
* a generation destroyed **while** its attach was outstanding is released in the
  same serialized task, as soon as the attach returns, because the platform's
  `Surface` is invalid by then (the queued release is a no-op afterwards);
* `resize` only reaches the attached generation; its answer is logged, not
  retried;
* activity destroy flushes that queue (bounded, 2 s) before `nativeStop` /
  `nativeDestroy`, so no attach can land after the engine is gone;
* an activity recreated for a configuration change only releases the surface
  (`releaseAttached`) — the engine and the game keep running.

These are tests: `engine/test/.../SurfaceCoordinatorTest.kt`.

## One game per process, and how it ends

`EngineProcess` holds the `:engine` process's single `EngineHost`. The activity
binds to it in `onCreate`, so a recreated activity (or a second `onCreate` after
a process-level restart) attaches a new surface generation instead of starting a
second game; `startGame` refuses a second game and logs it. Normal exit
(`nativeState` 3) and Back/Leave call `terminate()`: the activity finishes,
`EngineProcess.release()` stops and destroys the engine. The launcher is a
different process and is never touched.

`onPause` pauses the game for real (`nativeSetGamePaused(true)`) — the picture
nobody can see must not keep running its soundtrack. The pause menu is the
host's: Continue (`false`), fast-forward chips (`nativeSetSpeed`), Leave.

## Input, IME, insets

* keys: `onKeyDown`/`onKeyUp` (not `dispatchKeyEvent`: androidx keeps that
  override for predictive back, lint's `RestrictedApi`), gamepad-sourced events
  become `nativePadButton`, others `nativeKey`; axes become `nativePadAxis`;
* touches on the picture become `nativeTouch` with the pointer's id and pixel
  coordinates; input is dropped while paused;
* the IME is driven by `nativePollIme`; committed text goes through
  `nativeText` (append-only: `TextRelay` sends only the new suffix, and a
  deletion inside the IME's buffer is not guessed — that needs a key event or a
  contract extension);
* the overlay lays itself out inside `WindowInsets.safeDrawing`; the surface is
  full-bleed; `nativePollKeepScreenOn`/`nativePollFullscreen` drive the window
  flags and the system bars;
* the virtual pad and its editor are a separate slice: `EngineScreen` already
  takes a `padSlot` composable and the host has `HostActions`, so the pad never
  needs to know the engine exists.

## The launcher's intent

`GameActivity` is `android:exported="false"`, `android:process=":engine"`,
`singleTask`, `taskAffinity="dev.susanoo.app.engine"`. The launcher
(`dev.susanoo.app.launcher.EngineIntent`) starts it by component:

```kotlin
Intent(context, GameActivity::class.java).apply {
    putExtra(GameActivity.EXTRA_GAME_DIR, gameDir.absolutePath)  // required
    putExtra(GameActivity.EXTRA_GAME_TITLE, title)                // optional
    putExtra(GameActivity.EXTRA_FAST_FORWARD, "1,2,4")            // optional
}
```

No result comes back; the game finishes itself and the launcher resumes. One
game per `:engine` process: a second launch is delivered to `onNewIntent` and
ignored until the first finishes. A missing/empty game folder, or a missing
engine library, shows the activity's error screen.

Debug builds only: `android/compose/app/src/debug/AndroidManifest.xml` exports
the activity so adb can exercise it without a launcher:

```sh
adb shell am start -n dev.susanoo.app/.engine.GameActivity \
  -e dev.susanoo.app.engine.extra.GAME_DIR /sdcard/Games/Test
```

Release builds never see that file and keep the activity private.

## Controls

`GameActivity` builds one `GameControls` once the engine has its handle, and
every input of the game goes through it:

- on-screen pad and Extra Keys bar: `GameControlsOverlay` (`padSlot`) →
  `GameControls.onScreenEvents` → `EngineControlsSink` → `EngineHost`;
- physical pads: `dispatchToEngine` / `onGenericMotionEvent` →
  `physicalButton` / `physicalAxis` (via `padButton` / `padStick`); hot-plug from an `InputDeviceListener`
  (`padAdded` / `padRemoved`, and the devices present at start);
- lifecycle: `pauseChanged(true)` before the engine stops taking input,
  `focusLost()` on focus loss and at terminate, `startGame()` at the first game
  frame; the on-screen stick's real axes are forwarded as they are;
- release: everything the engine has down from this router is let go, once,
  before the gate closes (`pauseChanged(true)` before `setGamePaused(true)`,
  `focusLost()`, the picker opening, leaving the game): pad buttons passed
  through, shortcut keys, every key of every holder (keyboards, the on-screen
  pad: a key goes down with its first holder and up with its last), and every
  non-zero stick axis of every device, back to zero. A key's release carries
  the modifiers of its press. A device leaving (`inputDeviceRemoved`) releases
  the keys it held; a pad leaving forgets its axes and is announced as before;
- `>>`: a tap toggles 1x and the remembered multiplier; a hold of 500 ms opens
  the picker (modal: no game input while it is up). The default multiplier is
  the setting's (3x) and the picker offers 2x..5x. The pause menu's chips and the
  panel's row are 1x..5x by default. With the launcher's `EXTRA_FAST_FORWARD`,
  that list is the policy for the picker, the chips and the panel alike: only
  whole multipliers above 1x are kept, and a value outside the picker is
  refused, never remembered;
- shortcuts: the pause menu's `SHORTCUTS` (only while paused) opens
  `ShortcutsEditorScreen` for the game's own `shortcuts.json`; Done reloads the
  file into the session (unsaved edits are dropped);
- engine keys (`KeyHolds`, `EngineKeys`): the engine keeps one key state per
  key, so ownership is per engine key, not per channel. A keyboard key code
  and a shortcut's scancode of the same key (Android 32 and HID 7 for D) are
  one holder set: the keyboard's release does not lift a pad-held shortcut,
  and the pad's release does not lift a keyboard-held key. `EngineKeys` mirrors
  `engine_jni.rs`'s `android_scancode`; a key code with no scancode has a slot
  above the scancode range;
- hat (`HatDirections`): a pad's hat arrives as motion (ABS_HAT0X/Y), not as
  keys; each direction becomes a D-pad edge through the pad path;
- soft keyboard (`SoftKeyboard`): the engine's poll is one-shot, so NONE is no
  request and only HIDE hides. The input field is attached only while the
  keyboard is wanted; pause, focus loss, leaving and Back take it down. A
  request made while paused is not carried out;
- pad keys (`PadKeyPairs`): a D-pad or gamepad key is the pad's when its device
  registers a pad source, not when its event says so (a mixed device's D-pad
  arrives with the keyboard source). Arrows, modifiers and letters of a plain
  keyboard stay keys. The up follows the classification of its down;
- second screen: `SecondScreenController` (mode from the setting, phase from the
  engine's state, foreground from `onResume`/`onPause`); the panel shows the
  speed row, `KEY`, and the pad when the pad is on it. The pad is on one screen
  at a time, and a move releases what it held.

Stable test tags: `EngineTags` (existing) and `GameControlsTags` (the overlay's
pad, bar, picker, panel and editor areas).

The on-screen stick is sent as the four arrow keys past ±500, not as a virtual
pad device: a virtual device would post `PadAdded` to the engine.

### Shortcut debug contract

Debug mode is explicit: `GameActivity.EXTRA_DEBUG_CONTROLS` (Boolean) in a
debuggable build, for example
`adb shell am start -n dev.susanoo.app/.engine.GameActivity --ez dev.susanoo.app.engine.extra.DEBUG_CONTROLS true …`.
Its lines go to logcat under the tag `SusanooControls`, and carry metadata only
(counts, the directory's leaf name, the engine button index and the key's
scancode, never a path or a key's label):

- `shortcuts: loaded <N> for <leaf>`: N editable rows read from the game's file;
- `shortcuts: no data directory for this game`;
- `shortcuts: not read (<ExceptionClass>) for <leaf>; none in use, nothing written`;
- `shortcuts: pad button <B> sends key <D>`: a press of a mapped pad button,
  once per press (not per repeat); B is the button's index, D the scancode.

## Tests

```sh
nix develop .#android --option builders '' -c bash -c '
  gradle --project-dir android/compose --no-daemon :app:testDebugUnitTest :app:lintDebug'
```

They run on the JVM against `FakeTransport` (and, for the controls, a recording
sink): the router's rules, the layout regions, the speed policy, the setup's file
handling, create/start ordering (including
"no start before a 0 from `nativeSurface`"), one-game-per-process, pause gating
of input, poll mapping and error taking, close ordering (release → stop →
destroy), generation monotonicity, stale/superseded attaches, destroy during an
in-flight attach, resize targeting, shutdown, the IME relay and the speed list.

What they cannot cover: the engine's own behaviour (that needs `engine/jni` and
a real game), and the picture itself.
