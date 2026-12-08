# Susanoo engine @VERSION@ for Android

The RPG Maker XP / VX / VX Ace engine from
[Susanoo](https://github.com/urioTV/susanoo), built for embedding in another
Android application. These are the same libraries the Susanoo @VERSION@ APK
ships.

**This is not a stable API yet.** The JNI surface below is what Susanoo's own
app uses, and it can change between releases until 1.0. If you are integrating,
please open an issue so the interface can grow around a real use.

## Contents

| Path | What |
|---|---|
| `jniLibs/<abi>/libsusanoo.so` | the engine (Rust): RGSS classes, renderer, audio, input, the JNI entry points |
| `jniLibs/<abi>/libruby.so` | mkxp-z's CRuby 3.1 fork, which runs the game's scripts; `libsusanoo.so` links it |
| `assets/soundfonts/` | the GeneralUser GS SoundFont the engine renders MIDI with, and its licence |
| `kotlin/dev/susanoo/app/engine/EngineBridge.kt` | the Kotlin declarations of every JNI entry point |
| `LICENSE`, `NOTICE` | GPL-3.0-or-later, and the third-party components |

ABIs: `arm64-v8a` (devices) and `x86_64` (emulators, Chromebooks). Android 9
(API 28) or later. The renderer uses Vulkan and falls back to OpenGL ES 3.

## Wiring it into an app

1. Copy `jniLibs/` into your module's `src/main/jniLibs/` and
   `assets/soundfonts/` into `src/main/assets/soundfonts/` (keep the file name
   `GeneralUser-GS.sf2`; without it, MIDI music is silent and everything else
   plays).
2. Add `EngineBridge.kt` to your sources **unchanged, in the package
   `dev.susanoo.app.engine`**. The JNI symbols are named after that class
   (`Java_dev_susanoo_app_engine_EngineBridge_native…`), so it cannot be
   renamed or moved.
3. Call `EngineBridge.load()` once, then drive one session:
   `nativeCreate(context, density)` → hand it a `Surface` with
   `nativeSurface(handle, surface, w, h, generation)` → only after that returns
   `0`, `nativeStart(handle, gameDir, title)` → forward input, poll
   `nativeState` / `nativeFirstFramePresented` each frame → `nativeStop`,
   `nativeDestroy`.
4. Run the engine in **its own process** (`android:process=":engine"` on the
   activity that hosts it). The Ruby VM is created once per process: a second
   game in the same process is ignored, so leaving a game means ending that
   process.

The full rules (surface generations, threading, start ordering, what each
return value means) are in `engine/README.md` of the source tree at the tag
`v@VERSION@`; `engine/kotlin/dev/susanoo/app/engine/EngineHost.kt` and
`GameActivity.kt` are the reference host.

## Game data from the engine

`nativePollCompanion(handle)` returns a JSON snapshot of what a Pokémon
Essentials game knows about itself: party (with paths to the game's own icon
images), bag, Pokédex counts, money, badges, map and play time, plus the battle
menu the game is waiting on. `nativeCompanionAction(handle, kind, index)` answers
that menu. A game that is not Essentials publishes nothing. The engine only
reads the game's state; the snapshot is a view, not a save editor.

## Crash reports

`susanoo-engine-@VERSION@-symbols.zip` (attached to the same release) holds the
same libraries with their symbols. Resolve an address from a crash log with:

```sh
llvm-addr2line -f -C -e arm64-v8a/libsusanoo.so 0x<offset>
```

## Licence

Susanoo is free software under the GNU General Public License, version 3 or
later. An application that links this engine is a combined work and must be
distributed under the GPL as well. The SoundFont and the third-party components
keep their own licences; see `NOTICE`.
