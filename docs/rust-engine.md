# The engine in Rust — state and rules

Susanoo is an **Android-only** application. Its engine is Rust: the RGSS
classes, the script runner, the event loop, the frame cycle, the configuration,
the file system, the bitmap store and the scene records are in this workspace.
A packaged game runs as a WebAssembly module: the engine and its Ruby VM
(CRuby 3.4 for WASI, `crates/susanoo-guest`) are one WASI reactor that Wasmtime
runs, with the native renderer, sound card and app data on the Android side.
mkxp-z's CRuby 3.1 fork (`runtime/ruby-android`) is a build-time input only: a
release APK contains no native engine and therefore no native CRuby (the
linker drops it with the `cfg`-excluded native thread). There is no C++ engine,
no `libmkxp-z.so`, no `dlopen` and no C ABI.

## What ships and what runs where

| Piece | Where | State |
|---|---|---|
| **The application**: one Kotlin Jetpack Compose Android app, `dev.susanoo.app` | `android/compose/` (Gradle build), `android/compose/app/src/main/` (manifest, `kotlin/dev/susanoo/app/`) | the single user-facing app: one icon, one `LauncherActivity` |
| Launcher: library, folder picker, settings, Controls entry | `android/compose/app/src/main/kotlin/dev/susanoo/app/launcher/`, `.../data/` | Kotlin with Compose; JVM-tested |
| Game host: the engine's own `Activity` (`GameActivity`, process `:engine`), start-up, pause, errors, soft keyboard | `engine/kotlin/dev/susanoo/app/engine/` | Kotlin; started only by an explicit intent from the launcher; one game per process |
| On-screen pad, Extra Keys bar, per-game shortcut editor | `android/compose/app/src/main/kotlin/dev/susanoo/app/controls/` | Kotlin model and Compose screens; `GameActivity` routes their input through `GameControls` |
| Second screen (`Presentation`) | `android/compose/app/src/main/kotlin/dev/susanoo/app/display/` | Shared pixel theme; launcher and boot backdrop, then `GamePanelControls` with shared input, the optional pad and the game's own data (party, bag, dex, money, badges, map) |
| The engine library: `libsusanoo.so` | `crates/susanoo-app` (JNI session in `engine_jni.rs`, presenting into `main_surface.rs`) and the crates below | Rust, loaded by `GameActivity` through `EngineBridge` |
| Ruby | `runtime/ruby-android` (CRuby 3.1 fork, native comparison engine) and the guest's CRuby 3.4 WASI reactor | the guest's Ruby is the runtime of a packaged game and is embedded in the module; CRuby 3.1 is a build-time input (not linked into a release APK) for the development comparison engine; the Linux harness uses host Ruby |
| MIDI SoundFont | GeneralUser GS from `SUSANOO_SOUNDFONT` | embedded in `libsusanoo.so` on Android; the Linux harness uses a file |
| Fonts | `runtime/fonts` | Liberation Sans and WenQuanYi Micro Hei, bundled (licence notices: see `NOTICE` and `runtime/fonts/README.md`) |
| Developer harness | `crates/susanoo-app/examples/run_engine.rs`, `tests/runner/`, `tests/rbsurface/` | headless on the host, no window, no display server; **developer-only, not a product** |
| Other platforms (desktop, iOS, web, …) | — | **not supported**. No desktop application, window toolkit or CLI exists in the tree |

The packaging path is owned by **[docs/android.md](android.md)**, which is the
canonical reference for building, signing and installing the APK. This file does
not repeat its commands.

The main game overlay and the second screen share one `GameControls` router.
Only one display hosts the on-screen pad at a time; the secondary window stays
non-focusable so the physical pad continues to target `GameActivity`.
Device and emulator evidence is tracked separately in [milestones.md](milestones.md).

## Architecture

```
Kotlin host (android/compose, engine/kotlin)     the launcher, the game's Activity,
   │                                             the pad and the screens: all UI
   │  EngineBridge (JNI, engine/kotlin ↔ engine_jni.rs)
crates/susanoo-app      the engine: JNI session, start-up, event loop, frame
   │                    cycle, configuration, VFS, bitmap store, scene records,
   │                    script runner, Ruby VM, presenting (main_surface.rs)
   │
Ruby game scripts
   │  (MRI 3.1, mkxp-z's fork, embedded — runtime/ruby-android)
crates/susanoo-ruby     Ruby classes written in Rust (magnus), typed data and
   │                    allocators; a Ruby exception is raised inside a
   │                    magnus call, never across a Rust frame
   ├─ susanoo-scene      RGSS objects: Table, Sprite, Plane, Window, WindowVX,
   │                     both Tilemaps, viewport effects and the draw order
   ├─ susanoo-render     wgpu renderer (Vulkan first, OpenGL ES fallback):
   │                     quads, blends, targets, transitions, bitmap operations
   ├─ susanoo-audio, susanoo-font, susanoo-input, susanoo-movie,
   │  susanoo-core (VFS, regions, Marshal forms, settings, saves), rgss, rmarshal
```

The workspace members are `susanoo-core`, `susanoo-app`, `susanoo-render`,
`susanoo-audio`, `susanoo-movie`, `susanoo-font`, `susanoo-input`, `rgss`,
`rmarshal`, `susanoo-ruby`, `susanoo-scene`, `susanoo-libretro` and
`susanoo-guest` (`Cargo.toml`). There is no UI crate: the egui library, the winit loop and the
desktop application were removed by the engine-only cutover.

`susanoo-libretro` is not part of the Android application: it is the same engine
built as a libretro core (`libsusanoo_libretro.so`, `docs/libretro.md`) for
PokeDaisy's PC game screen, with no JNI and software pictures. Its default
runtime is this engine: the core starts `startup_host::run` on its own thread,
sets the data root and the trusted preload first, and takes one presented
picture per `retro_run` through the frame sink (`native_runtime.rs`). The WASI
guest is the core's optional, unsupported runtime (`RUNTIME=wasm`).

The [WASI guest](../crates/susanoo-guest/README.md) compiles these same
engine modules and RGSS classes into a CRuby reactor, and it is the Android
application's runtime: Wasmtime runs the reactor and forwards the graphics
operations to the native renderer. Every packaged APK embeds it (`wasm-host`, `WASM=1`, the
default). A release
build starts a game in the guest and nowhere else: `debug.susanoo.backend=native`
is refused there (`engine_jni/backend.rs`). The native engine is kept as the
reference for comparisons and is reachable only in a development build
(`PROFILE=debug`) that names it explicitly. The guest carries Ruby 3.4 as a
WASM module; the native engine's CRuby 3.1 is still linked into
`libsusanoo.so` because the two share the crate that defines the RGSS surface,
not because a release run uses it (see `docs/android.md`, *The native engine in
a release APK*).

A host that runs the guest itself can play its sound without the guest's own
mixer being reachable from the callback: `guest_audio` opens a device at the
guest's fixed 48 kHz and the stepping host pushes each step's frames into a
bounded, lock-free ring that cpal's callback drains (silence while the game is
paused, a cleared queue for a new session). libretro does not use it — the
frontend pulls the mix and sends it itself — the Android WASI backend does
(`engine_jni/wasm`), and a device that cannot play 48 kHz gets no stream.

### Rules of the architecture

1. **Only the Ruby-owned boundary calls Ruby.** The classes are Rust; a Ruby
   exception is a `longjmp`, so it is raised inside a `magnus` call and never
   crosses a Rust frame. A game that must stop is a `SystemExit`/`Reset`
   value in a `MkxpzRubyFailure` (`ruby_host.rs`, `graphics_engine.rs`).
2. **Every `extern "C"` entry point in Rust is panic-safe.** That includes every
   JNI export in `engine_jni.rs`. Wrap it in `catch_unwind`; abort or return an
   error value, never unwind into CRuby or the JVM.
3. **No C++ boundary.** The host's tables are Rust statics
   (`audio::HOST_AUDIO`, `scene_host::HOST_SCENES`, ...), and `engine::install`
   hands `susanoo-ruby` what it needs. The packet structs still use
   `#[repr(C)]` because they cross Rust function pointers; their layout and
   opcode order are pinned by `crates/susanoo-app/tests/render_abi.rs`.
4. **One scene plan for all display objects.** `MkxpzHostScene` (a Rust
   static) creates, sets, updates and describes a record; `describe` returns
   `MkxpzSceneItem`s — quads, and the start/end of offscreen targets — which
   `frame_host.rs` submits. A scene's members are a list of
   `MkxpzSceneEntry`s in draw order, and every class is a `HOST` record. A
   class drawn in several pieces (a tilemap: ground plus z-layers) also
   `prepare`s once a frame and names its `layers`. GPU work is a plan of data
   (`tilemap::AtlasOp`, `tilemap::Pixels`), executed by `render.rs`; the
   object never touches the device. An item can be an action, not a quad:
   `item::SNAPSHOT` copies the frame drawn so far (`quad::SNAPSHOT`).
5. **Never let a Rust frame sit between a Ruby raise and its handler.**
   A `longjmp` through Rust is undefined behaviour, so the frame sequencer
   only hands data (or an order) and never calls back into a frame that may
   raise.
6. **The engine draws the game and nothing else.** The launcher, the pad, the
   pause menu, the start-up splash and the error dialogs belong to the Kotlin
   host. The engine reports its start-up stage, its state, its first presented
   frame and its requests (soft keyboard, screen-on) for the host to poll
   (`engine_jni.rs`, module documentation).
7. `susanoo-core` knows nothing about Android, JNI or any window or UI toolkit.
   That is a rule, not a suggestion.

### Threads and the window

The Kotlin UI thread calls the JNI entry points; they only push into queues and
read atomics, except `EngineBridge.nativeStart` (a few small files) and
`nativeCreate` (binds the process). The engine runs on its own `engine-jni`
thread. The native surface is the `ANativeWindow` of the `SurfaceView` the host
passes in; `main_surface.rs` owns it and `susanoo-render` presents into it
(`docs/renderer.md`, *A surface without a window*). Window requests from the
engine are `window::Op` values that the host's session applies; the window
itself is never touched from the engine's thread.

One engine runs per process: the Ruby VM and the tables are made once. A second
`nativeStart` in the same process answers `START_ALREADY_RAN`, and the host
restarts its `:engine` process for another game.

A host with no surface can still pull the engine's frames: `frame_sink.rs` hands
every presented picture to a sink and lets the sink decide when the render
thread goes on. The libretro core uses it to make one `retro_run` one frame
(`docs/libretro.md`); the Android application installs no sink and is
unaffected.

Input enters through the same queue (`window::post_event`, read by
`event_loop.rs`): the host translates its key, pointer and pad events, and the
engine's key latch (`input.rs`, `susanoo_core::key_latch`) takes one snapshot per
`Input.update`. `docs/gamepad.md` and `docs/shortcuts.md` describe the pad and the
shortcuts.

### Verification

- **Host gates** (`AGENTS.md`): `cargo fmt --all --check`, `cargo clippy
  --workspace --all-targets -- -D warnings`, `cargo nextest run --workspace`,
  `cargo deny check`. The engine-only commit `3800370` reports 1166 tests passed
  when it was made; that is the commit's own record, not a re-run for this file.
- **Headless engine run** (developer harness): `crates/susanoo-app/examples/run_engine.rs`
  runs one game folder through the engine on the host, with no window and no
  display server. `tests/runner/` and `tests/rbsurface/` drive the same example
  and compare dumps.
- **Kotlin host**: JVM unit tests under `android/compose` (`gradle
  :app:testDebugUnitTest`, see `android/compose/README.md`). They need no device.
- **Golden frames** (`tests/golden/{xp,vx}/<scene>.png`): the reference frames
  of the two test games. Their last recorded emulator run predates the Kotlin
  host; see `tests/golden/` before quoting a result.
- **Test games**: `tests/game/make.sh` (RGSS1) and `tests/game/make-vx.sh`
  (RGSS3) generate the fixtures.
- **Devices**: a phone is used **only on the owner's explicit request**. No result
  on a phone or an emulator is claimed for the current tree in this file.

### A class that is more than one scene element

A tilemap is drawn as the ground plus up to 21 z-layers, and those interleave
with sprites by z, so the facade keeps one scene element per layer — that part
belongs to the scene graph (Phase A step 3), not to the tilemap. The ABI
therefore has calls next to `describe`:

- `prepare(object, frame)` — once per frame, before anything is drawn: bring
  the atlas and the tile quads up to date, then ask the renderer for the
  texture work. A tilemap passes NULL: the host keeps what it points at and
  gathers the frame itself, letting go of the bitmaps disposed since the last
  frame and comparing the pixel change counters of the rest.
- `layers(object, out, max)` — the layers that have quads, so the facade can
  show the right elements and give each its z (RGSS1 only: a VX tilemap has
  exactly two elements).
- `tilemapItems(object, layer)` and `tilemapVXItems(object, layer)` — one
  layer's items, described from the frame the host gathered (`layer` `-1` for
  the ground, and one per z-layer for RGSS1; `0` the ground and `1` over the
  player for VX). No tilemap marshals a frame of its own any more, as no window
  does: a hosted record describes its part (`describeHosted`).

The same shape fits any class that draws itself in several pieces.

## The two clocks, and fast-forward's pace

Fast-forward asks one question that the port answered with a single clock:
what does a game *measure* with, and what does the host measure with?

**The host's clock** is `shared_host::run_time()` — monotonic seconds since the
run started. The frame pacing (`FPSLimiter`), `Input`'s press/repeat timing,
`Graphics.average_frame_rate` and the frame clock's samples are the real
machine, and fast-forward does not change what the machine is.

**The game's clock** is `shared_host::game_time()`: the same seconds,
accumulated at the multiplier in force (`GameClock`, folded on every read, so a
change of speed applies to the interval *after* it and the value never jumps or
runs backwards). `Graphics.delta`, `System.delta`, `System.uptime` and the
bitmap animations a frame steps answer it, so a game that paces itself by the
clock runs at the multiplier exactly like the frame-driven code next to it — at
1× it *is* `run_time`. `Graphics.delta` and `System.delta` are **microseconds**
though: that is the unit and the function upstream `mkxp-z` defines
(`SharedState::runTime` and `Graphics::getDelta` are `unsigned long long`
microseconds, which is why games divide by a million), and the conversion is
the binding's (`graphics_engine::MICROSECONDS`,
`engine_module::MICROSECONDS`). `System.uptime` — Susanoo's own addition — is
the same clock in seconds. Nothing in Ruby's own time is touched: `Time.now`,
`Process.clock_gettime` and `File.mtime` stay the host's real clock, so a game
that times itself with those is **not** fast-forwarded (saves, network, logs
and the RTC must not be).

**The pace belongs to the steps, not to the pictures.** `Graphics.update`
composites and presents one frame per call, and the surface presents in `Fifo`
(`set_swap_interval` is deliberately a no-op: vertical sync is the present
mode's business), so a frame shown costs the display's own time on top of the
frame budget. Multiplied past what the display can take, that budget would be
spent on pictures alone and the game would run at the display's rate — one
frame in `SKIP_FLOOR`+1 is therefore *stepped* and not presented while
fast-forward is on: `Graphics.update` returns without compositing (the game's
loop still runs, `Input.update` is still taken, `Graphics.frame_count` still
moves), which is upstream's own frame-skip branch, reached for the
multiplier's reason instead of the configuration's `frameSkip`. A device that
cannot keep up with the multiplier still shows a frame in thirteen, so the
picture never freezes. Measured: `tests/speed` (`probe.rb` walks the way
Infinite Fusion's `Game_Character#update_move` walks) and the numbers in that
README.


## Historical record: the migration, the egui desktop and the waves

Everything from here to the end describes how the engine left C++ and how the
earlier, desktop-and-egui application was built. It is kept because the
rationale is here, and it is **not** the current state. Read it with these
differences in mind:

- `runtime/mkxp-z`, `susanoo-host*.h`, `susanoo-host.cpp`, `libmkxp-z.so` and the
  Meson build were removed; `binding/` and `display/` were the C++ tree.
- `susanoo-ui` (egui), `winit`, `apps/desktop`, `SUSANOO_PLATFORM=mobile` and
  `android/app` (the NativeActivity shell) belonged to the application before the
  engine-only cutover. They are no longer in the workspace.
- "Phone" and "emulator" results recorded below were made on the build of their
  date. They are not re-verified by this file.
- Test counts and dates are the ones written at the time.

### Ruby bindings in Rust

Wave 1 of moving the Ruby glue to Rust (`crates/susanoo-ruby`). The rule
"Rust never calls Ruby" (above) now has one exception: Rust may call Ruby
through `magnus` and `rb-sys`, for the classes below. The C++ objects stay in
the engine; the methods move.

**The recipe.** A class moves complete: name, parent, constants, every method
with its real arity (the C++ defines them with `-1` and scans its own
arguments, so Rust does too), the argument coercions, the exception classes
and messages, the return values, quirks included. The state stays where it is:
the engine object Ruby holds in its typed data. Rust reaches it through the
engine's table (below); it never keeps a second copy.

**The foundation** (`crates/susanoo-ruby/src/binding.rs`) reproduces
`binding-util.h`: `scan` is `rb_get_args` (same messages, same check order;
extra arguments are accepted and ignored, as the measured C++ build did), `arity_range` and
`count` are the arity messages, `object`/`checked_object` are
`getPrivateData`/`getPrivateDataCheck`, `disposed_message` is
`raiseDisposedAccess`, `init_args` is `INIT_FUN`'s default rule, `dump`/`load`
are `serializable-binding.h`, `init_copy` is `INITCOPY_FUN`, `equal` is
`EQUAL_FUN`. Raw `rb-sys` calls that may raise go through `protect_raw`.

**The ABI added** (append only; `runtime/mkxp-z/src/susanoo-host-ruby.h`,
exported from `susanoo-host.cpp`): `mkxpz_engine_ruby()` returns
`MkxpzEngineRuby`, which is now two calls only — the RGSS version and the
engine's exception class. `crates/susanoo-ruby/src/engine.rs` mirrors it field
for field and `engine.rs`'s test pins the layout. The host reads the symbol in
`install_tables` and hands it to `susanoo_ruby::define`. Rule: no call raises a
Ruby exception (Rust raises).

**Where the objects and the classes live.** The four value classes are the
host's objects and the Rust crate's classes: `crates/susanoo-ruby/src/typed.rs`
owns the `rb_data_type_t`, the allocators and the free functions (a Ruby object
of one of the four carries the host's handle), `values.rs` is the
`ValueObjects` trait the methods call, and `crates/susanoo-app/src/
values_host.rs` implements it over `etc_host` and `susanoo_scene::Table`
(values, clamping and the Marshal forms, from `susanoo_core::rgss_data`). The
classes are made by `MkxpzHostRuby::defineValues` (called before the engine's
font binding, which wraps `Color` objects while it starts); the font binding
asks for the typed data through `MkxpzHostRuby::valueDataType`. Rust then adds
the methods (`etc.rs`, `table.rs`).

**Handles, not raw pointers.** A `values::Handle` is a non-null pointer *and*
its class; only its `unsafe` constructor, documented with the liveness
contract, can make one, and every `ValueObjects` method takes handles and
slices. Nothing in the value path takes a bare pointer and dereferences it from
safe code. Two places say in the type system what the C++ left implicit:
`ValueObjects::destroy` and `Handle::raw` are `unsafe` (a `Handle` is `Copy`,
so nothing else stops a second release or a pointer kept past its owner), and
their contracts require an *owned* object — never one the engine borrows.

**The engine may borrow the address.** A scene element's `src_rect`, `color`,
`tone` and a tilemap's `map_data` are the very boxes the Ruby object's typed
data holds. `initialize_copy` therefore never replaces the receiver's object:
when it already has one, the values are copied into it (for `Table`, its sizes
and values too), so the address the engine reads stays valid. `adopt` (which
frees the old object) is only for a fresh `Object#allocate` or `_load`'s
`rb_obj_alloc`. The same rule fixes two reusable hazards: a method takes the
handle *after* its argument coercions (Ruby's `to_int`/`to_f` can run game code
that reinitialises the receiver), and the scene setters that change the engine
before the instance variable check `rb_check_frozen` first, so a frozen
receiver cannot leave a borrowed object without an owner. One limit stays
(and was the C++'s): the instance variable is the owner, so a game that
overwrites or removes `@src_rect`/`@map_data` with `instance_variable_set`
can still detach a borrowed object. `Color`, `Tone` and `Rect` register
`inspect`/`to_s` with a null-safe entry point (`etc.rs`): Ruby's core calls
them through `rb_funcallv(obj, id, 0, NULL)` while it builds a frozen error,
and magnus's usual wrapper would pass that `NULL` to
`slice::from_raw_parts`.

**What a ported class looks like.** A `define` that adds methods with
`method!(f, -1)`, and each method: `object(...)` (disposal check first), then
`scan(...)` for its arguments, then one engine call. See `etc.rs`'s `initialize`
and `set_all` for the pattern.

**How to verify one.** `cargo test -p susanoo-ruby` (the foundation's unit
tests and `tests/vm.rs`, which runs in a real VM against a stub engine table:
arity, messages, disposal order). Then the emulator golden tests (Lead).



### Wave 3: Font and Graphics

The two classes that need the engine's threads, and the ones that need the
least new state. `Font`'s attributes already live in the host
(`font_host.rs`); a Ruby `Font` is a thin engine object holding the host's id
and two `Color`s. `Graphics` already asks the host for the frame clock, the fade
and transition arithmetic and the screen geometry (`MkxpzHostGraphics`,
`graphics_host.rs`).

**Their own ABI, not the shared one.** A wave adds its own table next to
`susanoo-host-ruby.h` rather than extending `MkxpzEngineRuby`, so two waves can
land without touching each other's table. `Graphics` has one
(`susanoo-host-ruby-graphics.h`, `mkxpz_engine_ruby_graphics()`), exported from
the binding's `.cpp`, mirrored field for field in `graphics.rs`, pinned by a
layout test, and read in `install_tables` (`crates/susanoo-app/src/engine.rs`).
Unlike the value classes' table, it **does** raise: a call that can fail raises
the Ruby exception the C++ raised (an engine `Exception` through `raiseRbExc`),
and Rust calls it inside `protect_raw`, so the exception comes back as a
`magnus` error with the same class and message. A C++ exception may not cross
the ABI into Rust, so every call that can throw catches it.

`Font` had one too (`susanoo-host-ruby-font.h`) **until 2026-11-21**, when the
object, its typed data and its colours became the host's: the table is gone, and
so is `display/font.cpp` (see *Font — done* below).

**What stayed in C++.** For `Graphics`: only where
the threads meet — the render lock (`GFX_LOCK`/`GFX_UNLOCK`, thread-safe mode),
`drop_gvl_guard` for the calls that wait for the render thread (`update`,
`freeze`, `transition`, `wait`, `fadeout`, `fadein`, `play_movie`,
`screenshot`), the engine-`Exception` guard, and wrapping the `Bitmap` that
`snapToBitmap` returns. The module functions are Rust's, defined with
`define_module_function` so they are private instance methods too, as
`rb_define_module_function` made them. There is no wrong-thread exception in
this engine, before or after the port.

**Two messages the C++ had that Ruby's own do not.** `rb_check_argc` prints
`wrong number of arguments (N for M)`, not Ruby's `(given N, expected M)`, so
`font.rs` keeps its own `check_argc`. And `rb_error_arity` prints a single
number when `min == max` (`expected 1`, not `expected 1..1`), which
`rb_scan_args`' fixed counts produce — `graphics.rs`'s `scan_args` uses
`binding::arity` for those and `binding::arity_range` otherwise.
### Wave 7 — the file module, HTTP and Win32API

Wave 7 moved four C++ files whole: `filesystem-binding.cpp` (`FileInt`,
`Kernel.load_data`/`save_data`, the `Marshal.load` wrapper),
`http-binding.cpp` (`HTTPLite`, `HTTPLite::JSON`) and `miniffi-binding.cpp`
with `miniffi.cpp` (`MiniFFI`, which a game calls `Win32API`). The Ruby surface
had to stay identical; the state stayed where it was, in the host.

**The ABI added** (append only; `runtime/mkxp-z/src/susanoo-host-ruby-host.h`,
exported from `filesystem-binding.cpp`): `mkxpz_engine_ruby_host()` returns
`MkxpzEngineRubyHost`, four calls: the host's VFS, HTTP and JSON tables
(`MkxpzHostVfs`, `MkxpzHostHttp`, `MkxpzHostJson`, the tables the host already
had) and the engine's open of a game file, normalised as `openReadRaw`
normalises it. `crates/susanoo-ruby/src/host.rs` mirrors it field for field,
installs it once, and adds what the C++ had around those calls: `without_gvl`
for the reads and requests the C++ made with `rb_thread_call_without_gvl`, and
`until_nul`, because the C++ passed Ruby strings to the host as C strings.

**Where the classes live.** `filesystem.rs` (`FileInt < IO`,
`FileInt::Stat`, `FileInt::Constants`, `Kernel.load_data`, `Kernel.save_data`,
`Marshal.load`), `http.rs` (`HTTPLite`, `HTTPLite::JSON`) and `miniffi.rs`
(`MiniFFI`, and `Win32API` as a second name for it). Each is one `define` in
`lib.rs`, one line per module.

**What stayed in C++.** `filesystem-binding.cpp` keeps the getter above and
`kernelLoadDataInt`, which reads `Scripts.rxdata` before the Ruby host hook has
run; `http-binding.cpp` keeps `json2rb`/`rb2json`, the conversions the CFG
methods of `binding-mri.cpp` call. Both go away with `binding-mri.cpp`
(wave 8). Wave 7 took 787 of the 7.9k lines in `binding/`.

**Two things this wave had to reproduce exactly**, because a game can see them:
`FileInt` writes through the engine's own file system while `load_data` reads
through the VFS, so `save_data` followed by `load_data` of an absolute path
still raises `Errno::ENOENT` (a *save name* — one bare component with an RPG
Maker save extension — is the save overlay's, below); and `Win32API` raises the
dynamic loader's own text for a missing library and a missing symbol, not a
message of its own.

**The save overlay** (later, `docs/saves.md`). The stock RGSS save screens open
their saves with Ruby's own `File.open`/`Dir.glob` and a bare name
(`Save1.rxdata`), which resolve against the working directory — the game's
folder, where Susanoo must write nothing. `filesystem.rs` therefore keeps
Ruby's `File.open`/`File.new`/`exist?`/`file?`/`mtime`/`delete`/`binread`,
`FileTest.exist?`/`file?` and `Dir.glob` under `__susanoo_*` aliases and defines
wrappers that map those names to `System.data_directory` (the per-game save
directory the host already names) and forward everything else — arguments,
keyword hash and block — to Ruby's own method. `Kernel.save_data`/`load_data`
do the same for the RGSS save API. Reads only add the save root as a place a
name can come from, so packaged data and saves from earlier versions still load
and are never moved. `docs/saves.md` lists the names, the covered calls, the
refused roots and every gap.

**What a game can see differently.** Nothing in the surface dump. Outside it:
`Win32API`'s state lives in the object's typed data, so the C++'s `_func`,
`_libname`, `_imports` and `_exports` instance variables are gone; a `String`
passed as a `P` argument is copied (with the NUL terminator `RSTRING_PTR` has),
so a function that writes through that pointer no longer changes the Ruby
string; any `Integer` is taken as an address where the C++ took only a `Fixnum`;
an unknown export letter is void (`0`) where the C++ used an uninitialised code;
and a `P` export that returns NULL gives `nil` where the C++ passed NULL to
`rb_utf8_str_new_cstr`.

**How to verify one.** `cargo nextest run -p susanoo-ruby`: `tests/wave7.rs`
runs `FileInt`, `load_data`/`save_data`, `Marshal.load` and `Win32API` in a real
VM, and `tests/save_routing.rs` runs the save overlay against a temporary game
folder and save root (`docs/saves.md`). `Win32API` calls `strlen` and `strcmp`
in `libc.so.6` through `dlopen`, and checks both arity messages and both loader
messages. Then `tests/rbsurface/check.sh` (1035 lines) and the emulator goldens
(Lead).

### Wave 8 — the engine's own modules

`binding-mri.cpp` held two things that look alike and are not: the Ruby surface
of the engine's own modules, and the VM the engine starts. The surface moved to
`crates/susanoo-ruby/src/engine_module.rs`; the VM moved too on 2026-11-22
(`crates/susanoo-ruby/src/vm.rs`, below). `module_rpg.cpp` (4 lines) went with
the surface.

**What moved**: the `System` module and all thirty-one module functions it
defined (`delta`/`uptime`, `data_directory`, `window_title` and its setter,
`show_settings`, `puts`, `desensitize`, `platform`, the ten `is_*` questions,
`user_language`, `user_name`, `game_title`, `power_state`, `nproc`, `memory`,
`reload_cache`, `mount`, `unmount`, `file_exist?`, `launch`,
`default_font_family=`, `parse_csv`, `VERSION`); `CFG` (`[]`, `[]=`,
`to_hash`); the `Kernel` methods the engine adds — `print`/`p` from RGSS1 and 2,
`rgss_main`/`rgss_stop`/`msgbox`/`msgbox_p` from RGSS3, and `caller` with the
alias of Ruby's own; `String#to_utf8` and `String#to_utf8!`; the globals
`MKXP`, `DEBUG` (RGSS1) or `TEST` (RGSS2 and up) and `BTEST`; `RGSS_VERSION`;
the evaluation of `module RPG`; and the `require 'zlib'` kick.

**What stayed then, and what has moved since.** The VM lifecycle was the
engine's thread and host contract, not a binding rule:
`ruby_sysinit`/`ruby_init`/`ruby_options` with the JIT flags, the default
encodings, `ARGV` and the load paths, `ruby_cleanup`, and the host's classes
defined last so they may replace any class the engine made. **The VM is Rust's
now** (`crates/susanoo-ruby/src/vm.rs` and
`runVm`, `docs/cpp-free.md`, "The VM"): the same order through `rb-sys` (not
`magnus::embed::init`, which cannot carry the JIT options and ties cleanup to a
guard), the class definitions in `mriBindingInit`'s order, and cleanup followed
by the `rqTermAck` callback. `Terminate` and `Reset` stay C++ exceptions: they
are a `longjmp`, so they must never pass through a Rust frame. The script
runner (`Scripts.rxdata` through zlib, the section names, the preload and
postload scripts, the `Reset` loop, the backtrace data and the error box) is
`crates/susanoo-ruby/src/runner.rs` since 2026-11-22 (`docs/cpp-free.md`, "The
script runner"). `binding/ruby-bootstrap.cpp` is 825 lines: the `Graphics`
half, the engine's own tables and the `ScriptBinding` bridge.

**The ABI added**, one header:
`runtime/mkxp-z/src/susanoo-host-ruby-module.h`, exported from
`binding/ruby-bootstrap.cpp` as `mkxpz_engine_ruby_module()`.
`MkxpzEngineRubyModule` is 41 fields, append only: the clock and the version
string, the platform answers, the host's system table behind `systemImpl`'
s functions, the configuration (`gameTitle`, `windowTitle`, `userConfPath`, the
editor flags, the merged options as an owned JSON handle and one member of
them), the file system (`dataDirectory`, `fileExists`, `desensitize`, `mount`,
`unmount`, `reloadPathCache`), the font state, the window loop
(`requestWindowRename`, `requestSettingsMenu`, `showMessageBox`,
`checkShutdown`, `checkReset`), `Graphics::update`, the postload scripts, the
`module RPG` source, `Debug()`, the host's CSV, encoding and JSON tables, and
the command line `System.launch` runs. Nothing here is a new host table: each
call is the C++ method of the same name over a table the host already owned.

**No C++ exception crosses the ABI.** A call that can raise (`mount`,
`unmount`, `checkShutdown`, `checkReset`, `graphicsUpdate`) catches the engine's
`Exception` and leaves its class and text in `MkxpzRubyFailure`; Rust raises the
same Ruby class with the same message, through `excToRbExc` (which
`binding-util.cpp` now declares `extern` instead of keeping internal). Two small
engine additions made the rest possible: `json::value::owned_handle()`
(`util/json-value.h`), an owned copy of a host JSON value, which is what `CFG`
reads as `to_hash` and as one member, and the `module_rpgN_len` arrays now
compiled into the bootstrap instead of a file of their own.

**Behaviour reproduced quirk by quirk.** `print` and `p` do not print: they show
a message box, `print` concatenating `to_s` of each argument with no separator
and `p` concatenating `inspect` with a newline after every one, the last
included; both then run the engine's per-frame checks. Every method is defined
with arity -1, so `System.delta(1, 2)` still answers; the argument counts are
`rb_scan_args`' (`given N, expected M`, or `expected 1..3` for a range) while
`System.puts` keeps `rb_get_args`' plain `wrong number of arguments`; the
methods that used `SafeStringValue` still convert through `to_str` (so
`System.mount(1)` raises Ruby's `no implicit conversion of Integer into String`
while `System.puts(1)` raises `Argument 0: Expected string`);
`rgss_main` runs the configuration's postload scripts and then the block again
and again while the block raises the engine's `Reset`, resetting `Audio` and
`Graphics` with the same text; `Kernel#caller` calls the alias of Ruby's own and
drops the helper's frame and the eval's before blanking `:in `<main>``;
`CFG[name] = value` writes the user's settings file with a two-space indent and
`CFG[name]` prefers the file over the merged options.

**What a game can see differently.** Nothing in the surface dump
(`tests/rbsurface/check.sh`, 1035 lines, unchanged). Outside it: a user settings
file that does not parse. `CFG[]` used to let a C++ `std::runtime_error` out of
an unguarded method, which ended the process; it now raises `MKXPError` with the
parser's reason. The rest is only in the log: `System.launch` with arguments
writes the same "Arguments are not supported with xdg-open. Ignoring." line, and
a failed `require 'zlib'` prints its message through the same `Debug()`.

**How to verify one.** `cargo nextest run -p susanoo-ruby`: `tests/wave8.rs`
runs in a real VM against a stub table and checks what the dump cannot see — what
`print`, `p`, `msgbox` and `System.puts` actually write, that
`System.show_settings` and `System.window_title=` reach the engine, how
`rgss_main` loops on a reset and how `rgss_stop` stops, and every argument rule
above. Then `tests/rbsurface/check.sh` (1035 lines) and the emulator goldens
(Lead).

#### Waves 5 and 6: the scene elements and the tilemaps

`Sprite`, `Plane`, `Viewport`, `Window` (RGSS1 and RGSS2/3), `Tilemap` (RGSS1,
with `TilemapAutotiles`, and RGSS2/3, with `Tilemap::BitmapArray`) now have
their Ruby surface in `crates/susanoo-ruby`; the seven `binding/*-binding.cpp`
files are gone. `Sprite`, `Plane`, `Viewport` and both `Window`s have gone one step further
since: their *objects* are the host's too (no C++ class at all), and they reach
it through their own Rust traits (`SpriteObjects`, `PlaneObjects`,
`ViewportObjects`, `WindowObjects`) instead of the table below.

**The ABI is its own header**
(`runtime/mkxp-z/src/susanoo-host-ruby-scene.h`, exported by
`mkxpz_engine_ruby_scene()` from `binding/scene-ruby.cpp`): `MkxpzEngineRubyScene`
gives Rust the elements' typed data and allocators, one `create`, one
`initAttribs`, `getInt`/`setInt`, `getFloat`/`setFloat`, `getBool`/`setBool`,
`getObject`/`setObject`/`setValue`, `disposed`/`dispose`, `update`,
`width`/`height` and `setBitmapAt`, plus the calls a hosted element's record
needs (`screenScene`, `viewportScene`, `disposeHosted`). `flash` is gone with
the last class that reached it through this table (a sprite's and a viewport's
are their own record's). Every one of
them is the element's own getter or setter — the same call the deleted binding
made — so no attribute, clamp or notification is written twice. The host
installs the table in `engine.rs` with one added line;
`crates/susanoo-ruby/src/scene.rs` mirrors it and pins the layout. `moveWindow`,
`open` and `closed` were RGSS2/3's window's and went with it.

**Where the classes live.** `binding/scene-ruby.cpp` keeps what cannot be in
Rust: the `rb_data_type_t` of each class that is still a facade
(`Tilemap`, `TilemapVX`, `TilemapAutotiles`, `BitmapArray`), the allocators
(`classAllocate`), and the class objects themselves, created by
`tilemapBindingInit()`/`tilemapVXBindingInit()`, so the boot order is untouched.
Rust reopens each class and adds the methods, as wave 1 did for the value
classes; `Sprite`, `Plane`, `Viewport` and both `Window`s are defined by
`crates/susanoo-ruby` outright (`define_class` with its own `rb_data_type_t` and
allocator, from `scene::define`), so no `*BindingInit` names them. `Viewport`'s
type is still asked for by the engine (`MKXPZ_RUBY_VIEWPORT` in
`valueDataType`): a `viewport=` argument is checked against it.

**The methods** are in `sprite.rs`, `plane.rs`, `viewport.rs`, `window.rs`,
`window_vx.rs`, `tilemap.rs` and `tilemap_vx.rs`; the shared glue and the
property macro (`int`/`float`/`bool`/`object`/`value`, one arm per C++ macro) in
`scene.rs`. The quirks kept:

- a property setter is `rb_check_argc(1)` first
  (`wrong number of arguments (2 for 1)`), then disposal, then the coercion,
  and returns its argument as it came; `z=` and `visible=` are the
  `SceneElement` pair instead: `rb_get_args`, and the *coerced* value comes
  back (`sprite.z = 2.9` returns `2`);
- `viewport=` and `initialize` scan `|o`/`o`, so extra arguments are accepted
  and only the first counts; a non-nil viewport must be a `Viewport`;
- the object properties (`bitmap`, `viewport`, `windowskin`, `tileset`,
  `map_data`, ...) are instance variables read back as the same Ruby object,
  with nil clearing the engine's pointer (`src_rect=`, `color=`, `tone=`,
  `cursor_rect=` copy into the element's own object instead);
- a `Tilemap` wraps its `autotiles` as a view with its own `array` of seven
  nils and a `tilemap` back-reference; RGSS3's `Tilemap` does the same for
  `bitmap_array` with nine (under `Tilemap::BitmapArray`), and a reinitialise
  clears the old view first;
- RGSS3's `Window.new` reads x, y, width and height only when exactly four
  arguments are given (any other count leaves them zero and raises nothing),
  makes its `contents` through `Bitmap.new(1, 1)` so the bitmap has the same
  property objects, and defines `move`, `open?`, `close?`, `arrows_visible`,
  `padding`, `padding_bottom` and `tone` only from RGSS3; `Tilemap`'s flags
  table is `flags` from RGSS3 and `passages` before it; `Viewport.new` with no
  argument exists only from RGSS3.

**One difference on purpose.** `DEF_GFX_PROP_OBJ_VAL` and `flash` took the
argument's object with `getPrivateDataCheck` and then dereferenced it, so a
value class that holds no object (`Rect.allocate`) crashed the C++. Rust raises
`RGSSError: disposed rect` instead, as wave 1 does. The surface dump cannot see
it because there is no object to observe.

**What C++ remains, and why.** Only `binding/scene-ruby.cpp`: the typed data,
the allocators, the class objects and the two switches that call the element's
own method. `binding/disposable-binding.h` stays for `bitmap-binding.cpp` (wave
4); `sceneelement-binding.h`, `flashable-binding.h` and
`viewportelement-binding.h` are deleted with the elements that used them.

**How to verify it.** `cargo nextest run -p susanoo-ruby` (the unit tests pin
the kind and property numbers and the table layout; the VM test defines the
classes against a stub table and checks Sprite's 70 methods, the argument
errors, the return conventions and the RGSS3 class shapes), then the referee:
`tests/rbsurface/check.sh` must print `the Ruby surface is unchanged`.

### Where things stand

#### File system policy — done

`filesystem.cpp` fell from 768 to 667 lines: the C++ path cache is gone.
`FileSystemPrivate` keeps one flag, and the engine's `openRead` asks the host
which files a name can mean instead of walking a folder's name list itself.

- **The cache.** `files.rs` builds the two tables the engine used to keep (a
  lower-case to mixed-case path map, and per-folder lists of lower-case names)
  from the same inputs: the host's listing of the game folder
  (`pathcache::list`, in its byte order, archives inline) and, when the search
  path reaches outside that folder (patches, RTPs), the search path itself,
  walked exactly as `cacheEnumCB` walked it. The candidate order is therefore
  the order the engine tried files in, including the case where both `x.OGG`
  and `x.mid` exist (mixed-case byte order, not lower-case order).
- **The lookup.** `MkxpzHostFiles::candidates` returns pairs of path and
  extension, already in tried order; `openRead` opens each through the host,
  hands it to the `OpenHandler` and stops at the first that parses. A name with
  no candidate raises as before, and an unopenable candidate is the PhysFS
  error the engine raised before.
- **The font scan.** `MkxpzHostFiles::fonts` returns the `.ttf`/`.otf` files of
  any case-insensitive `Fonts` folder in the order the font sets want them.
- **`System.reload_cache`** still works: `createPathCache`/`reloadPathCache`
  ask the host for the folder's list, which rebuilds the cache. With
  `pathCache` off nothing is asked and lookups fall back to the engine's own
  PhysFS enumeration, as before.
- **Without a host** the engine does not start: `FileSystem` throws, since
  the host's file system is the only one left (`physfs-host.h` is gone).

`util/boost-hash.h` stays only because `binding/binding-mri.cpp` still uses
`BoostHash` for script names; `filesystem.cpp` no longer includes it.

#### Done in Rust

| Area | Where | Replaced in C++ |
|---|---|---|
| audio, mixing, MIDI, output | `susanoo-audio`, `susanoo-app/src/audio.rs` (cpal) | OpenAL, SDL_sound, FluidSynth, SDL's audio device (deleted) |
| window, event loop, soft keyboard | `susanoo-app/src/window.rs`, `events.rs`, `event_loop.rs`, `sync_host.rs` | SDL2: `SDLActivity` and its Java, `sdl.rs` glue, the engine's SDL window (deleted); the engine's dispatch loop and its request queue (`eventthread.cpp`'s, 799 → 318), and the sync state that stops its threads for the background (`SyncPoint`, the flags, the window-size messages: 318 → 211); `eventthread.cpp` itself is deleted 2026-11-22 |
| run start/stop, the RGSS thread and its handshake | `susanoo-app/src/startup_host.rs` (over `shared_host.rs`, `event_loop.rs`, `sync_host.rs`, `ruby_host.rs`) | `main.cpp` (deleted 2026-11-22): `mkxpz_main`, the start-up plan's steps, the two threads, the ack wait and the shutdown handshake |
| text drawing, font tables | `susanoo-font` | SDL_ttf, FreeType use |
| images | `susanoo-app/src/bitmap_decode.rs` (`images.rs` keeps the codecs and the encoder) | SDL_image |
| movies | `susanoo-movie` | theoraplay & codecs |
| file system, archives | `susanoo-core/src/vfs.rs`, `rgss` | PhysFS, RGSS archivers (deleted) |
| file system policy: path cache, extension lookup, font scan | `susanoo-core/src/pathcache.rs`, `susanoo-app/src/files.rs` | `FileSystemPrivate`, `cacheEnumCB`, `openReadEnumCB`, `findFontsFolderCB` |
| Input module logic | `susanoo-input` | `input.cpp`'s state machine |
| bitmap regions | `susanoo-core/src/region.rs` | pixman |
| text encodings | `susanoo-app/src/encoding.rs` | uchardet |
| Marshal forms | `susanoo-core/src/rgss_data.rs` | `etc.cpp`, `table.cpp` serialisation |
| HTTPLite (with TLS) | `susanoo-app/src/http_host.rs` (ureq, rustls) | httplib, LUrlParser (deleted, −9.8k) |
| rendering, presenting | `susanoo-render`, `susanoo-app/src/render.rs` | the engine's whole graphics layer |
| `Bitmap` | `susanoo-scene/src/bitmap.rs`, `bitmap_child.rs`; `susanoo-app/src/bitmap_host.rs`, `bitmap_text.rs`, `bitmap_decode.rs`; the **object** in `susanoo-ruby/src/bitmap.rs` | all object state, typed data, allocator, `dispose`, arguments, CPU effects, text layout, GIFs, hires twins, the change counter and child paging; `display/bitmap.cpp` and `MkxpzEngineRubyBitmap` are gone, `display/bitmap.h` is an id + `Surface` facade |
| bitmap pixel store | `susanoo-app/src/render.rs` (bitmap functions of `MkxpzHostRender`) | texture/CPU allocation and ownership; C++ holds no bitmap pixels |
| `Table` | `susanoo-scene/src/table.rs` | `etc/table.cpp` → facade |
| `Tilemap` (XP) | `susanoo-scene/src/tilemap.rs`, `tileatlas.rs`, `autotiles.rs`, `refs.rs` | `tilemap.cpp` 1635 → 581 lines, the atlas in `gl/tileatlas.cpp`; since 2026-11-21 also the tileset, autotiles, tables, colour and tone it holds, the prepared state (disposed and changed bitmaps) and every layer's frame (`tilemapItems`), the facade's `draw()` one call |
| `Tilemap` (VX/Ace) | `susanoo-scene/src/tilemap_vx.rs`, `autotiles_vx.rs`, `refs.rs` | `tilemapvx.cpp` 669 → 378, `gl/tileatlasvx.cpp` 774 and `autotilesvx.cpp` 615 deleted; since 2026-11-21 also the nine images, map_data, flags and flash_data it holds, the atlas' texture, the prepared state (disposed and changed bitmaps) and both layers' frames (`tilemapVXItems`) |
| `Viewport` | `susanoo-scene/src/viewport.rs`, `refs.rs`; the **object** in `susanoo-ruby/src/viewport.rs` and `scene_host.rs`'s `Hosted` record | the effect block of `graphics.cpp`'s `requestViewportRender` and `HostRender::gray`; 2026-11-21: the rectangle, colour and tone it holds, the geometry its rectangle feeds and its own frame; 2026-11-22: the class, typed data, allocator, free function and every method, plus the scene record its children register in (`hostedScene`/`hostedViewportSync`/`hostedViewportItems`), the engine's nested composite in `Scene`, and `disposeHostedElement`'s RGSS1 cascade |
| `Sprite` | `susanoo-scene/src/sprite.rs`, `refs.rs`; the **object** in `susanoo-ruby/src/sprite.rs` and `scene_host.rs`'s `Hosted` record | `sprite.cpp` 1258 → 235 lines, then the facade, its typed data and allocator, every `MkxpzEngineRubyScene` case and `showEngineSprite`/`hideEngineSprite` deleted (2026-11-22): a Ruby `Sprite` is one host record — the flash and the three value objects an engine-made sprite draws with included — the plan names it (`MKXPZ_SCENE_ENTRY_HOST`), and the two sprites a movie plays with are made through `MkxpzHostScene::engineSprite` |
| `Plane` | `susanoo-scene/src/plane.rs`, `refs.rs`; the **object** in `susanoo-ruby/src/plane.rs` and `scene_host.rs`'s `Hosted` record | `plane.cpp` 446 → 160, then the facade, its typed data, its allocator and every `MkxpzEngineRubyScene` case deleted: a Ruby `Plane` is one host record, and the plan names it (`MKXPZ_SCENE_ENTRY_HOST`) |
| `Window` (XP) | `susanoo-scene/src/window.rs`, `susanoo-ruby/src/window.rs`, `refs.rs` | `window.cpp` 1084 → 0: the class, typed data, allocator and methods are Rust's, its record is the host's, and its two scene elements (base at z, controls at z + 2) are two plan entries of one record |
| `Window` (VX/Ace) | `susanoo-scene/src/window_vx.rs`, `susanoo-ruby/src/window_vx.rs`, `refs.rs` | `windowvx.cpp` 1293 → 0: the same record and class, with the tone, `move`/`open?`/`close?` and one scene element |

Also removed: every non-hosted build path (`unifdef` of `MKXPZ_HOST_*`,
Steam, Windows, macOS), the settings menu, dead audio and crypto sources
(−8.5k lines together), and the C++ of everything already in Rust — the
tile atlases and autotile tables included. The former graphics backend is
also gone. `src/` + `binding/` now contain about 23.7k lines of C/C++, headers and facade includes.

#### What C++ still does (15.2k lines in `src/` + `binding/`, including headers and includes)

The per-area counts below are from before the 2026-11-21/22 waves; the areas
that moved since say so.

| Area | Lines | Fate |
|---|---|---|
| `binding/` | 5.2k | the Ruby glue after waves 1, 3, 7 and 8: `tables.cpp` (binding-util's RbData and exceptions and the Graphics half), the bootstrap (the VM and the script runner), the ABI headers, `scene-ruby.cpp` (now with both remaining tilemap facades and the `ViewportElement` base) and the facades waves 3 and 7 kept. The value classes', `Font`'s, `Bitmap`'s, `Plane`'s, `Sprite`'s, `Viewport`'s and both `Window`s' typed data, allocators and objects are Rust's |
| `display/graphics.cpp` | gone | **deleted 2026-11-22**: the frame loop, the screen's record, the locks, the disposables, the fades, the transition and the movie shim are `crates/susanoo-app/src/graphics_engine.rs`; the engine keeps `susanoo-host-graphics.h`'s table (GVL, lock and the two `longjmp`s) |
| `display/tilemap.cpp` | gone | its facade is `binding/scene-ruby.cpp`'s now (the file held only that class), over `susanoo-scene/src/tilemap.rs` |
| `display/tilemapvx.cpp` | gone | the same, over `susanoo-scene/src/tilemap_vx.rs` |
| `display/viewport.cpp` | gone | its effects, rectangle, geometry and (since 2026-11-22) the whole class are `susanoo-scene/src/viewport.rs`'s and `susanoo-ruby/src/viewport.rs`'s; the clip/children/effects order is the plan's (`Scene`'s nested composite), and the RGSS1 cascade's *executor* is `disposeHostedElement`'s C++ frames — its child list and the plan it follows are the host's (`susanoo-scene/src/scene.rs`, `sceneCascadePlan`) |
| `input/` | 2 381 | facade over `MkxpzHostInput`; pad axes and the mouse come from the host's own events (`event_loop.rs` feeds `devices::observe`, Phase B step 9) |
| `util/`, `filesystem/` | ~9.2k | shrink: config JSON, startup; the event loop, the run and the entry point are Rust's (2026-11-22) |
| `etc/` | 1 223 | mostly facades already (`table.cpp`), the rest is `Color`/`Tone`/`Rect`/`Vec` |
| `audio/`, `net/`, `system/` | 584 | leftovers (what the host does not cover) |
| vendored C++ libraries | 0 | **all gone**: `ghc/filesystem` (5 689), `json5pp` (2 179), `rapidcsv` (1 917), `sigslot` (1 611) and libnsgif (1 923) are deleted |

### The plan

Each step ends with: Rust gates green, engine built for x86_64, APK on the
emulator, both test games passing, all 16 goldens at 0 differing pixels,
Infinite Fusion's title and intro rendering, a commit, the docs updated.

#### Phase A — the rest of the scene (display classes)

1. ~~**Tilemap (XP).**~~ Done (see below): `susanoo-scene/src/tilemap.rs`, and
   since 2026-11-21 its facade keeps no state either (`docs/cpp-free.md`, "A
   Tilemap's own state").
   The atlas is built by the scene object as a plan of uploads and unscaled
   copies ([`tilemap::AtlasOp`]) which `crates/susanoo-app/src/render.rs`
   executes — the object never touches the GPU, and the renderer never knows
   what a tilemap is. A tileset too tall for one texture ("mega surface",
   `Bitmap::megaSurface`) reaches the object as RGBA rows and goes into the
   atlas through `AtlasOp::CopyPixels`; the renderer cuts the rows, uploads a
   temporary and copies it in. Two Goldens prove it: `xp/tilemap` and
   `xp/tilemap_mega`, the same picture from a 64-row tileset and from a
   20000-row one whose drawn rows sit at both ends.
2. ~~**TilemapVX.**~~ Done: `susanoo-scene/src/tilemap_vx.rs` and
   `autotiles_vx.rs`. The atlas is a fixed 1024x2048 texture built the same
   way (the nine images copied in, plus a generated shadow set uploaded
   through `AtlasOp::Upload`), `readTiles` produces the ground and
   above-player quads, and the animation shifts each corner as
   `tilemapvx.vert` does. A detail worth knowing: the shadow set is
   **half-opacity black**, not grey — `0x80808080 & 0xff000000` keeps only
   the alpha. Goldens: all three VX scenes, pixel-identical. Since 2026-11-21
   the facade keeps no state either: the nine images, map_data, flags and
   flash_data are the host's references (`susanoo-scene/src/refs.rs`), the
   atlas' texture is the object's own (the host hands it out in `create` and
   frees it in `destroy`, where the C++ `HostRender::newTextureId` was), the
   prepared state is `tilemap_vx::observe_bitmaps`, and the two elements ask
   for one layer each through `tilemapVXItems`; `MkxpzTilemapVXFrame` is gone
   with its last caller.
3. ~~**Viewport and the scene graph.**~~ Done: the effects
   (`susanoo-scene/src/viewport.rs`: the grey snapshot, the tone's add and
   subtract, the colour and the flash, decided and ordered there; goldens
   `xp/viewport_effects` and `xp/viewport`, unchanged) and, on 2026-11-21, the
   scene base itself. `susanoo-scene/src/scene.rs` owns a scene's record: the
   member list, the geometry its elements draw in, and the one membership link
   that is written on both sides — `register` (which is also what a reparent
   does), `detach` and `detach_members` — so a scene and its elements may be
   destroyed in either order and neither is left naming a record that no
   longer exists. The creation stamp is the record's as well (`elementCreate`
   takes no stamp), and it is still the last tie-break after z and, for RGSS2+,
   a sprite's y (`order`, with `rects_intersect` beside it; the RGSS2+
   condition exists once, in `Sprite::sort_y`). The frame's **composition
   plan** is Rust's too: `scenePlan` hands the engine one `MkxpzSceneEntry` per
   visible member, in draw order, `Scene::composite` draws them itself (a C++
   facade's virtual, or a hosted record the engine describes through the host),
   and since 2026-11-22 an entry says which of the two it is. Nothing calls
   back into C++ from Rust, so the exception bridge the old callback needed
   (`mkxpz_element_draw`, `pendingElementDraw`, `raiseElementDraw`) is deleted
   with `Scene`'s and `SceneElement`'s state, and a `throw` from an element's
   `draw()` now unwinds through C++ frames to Graphics' own guard — which
   catches it *with* the GVL, unlike the old `raiseRbExc` from the no-GVL
   region. The elements' own `draw()`/`onGeometryChange` stay C++ until their
   wave — except `Sprite`'s, `Plane`'s and `Viewport`'s, whose frames gather
   nothing: a sprite's and a plane's state (`bitmap`, `pattern`, `src_rect`,
   `color`, `tone`) and the frame built from it are the host's
   (`susanoo-scene/src/refs.rs`, `Object::own_items`), and `draw()` is one call
   (`MkxpzHostScene::ownItems`); a viewport's rectangle, colour, tone, geometry
   and effects are the host's too (`hostedViewportSync`/`hostedViewportItems`),
   and the engine's plan itself draws its clip, its children's plan and its
   effects (`Scene`'s `drawViewportRecord`; see *Viewport* below). Since
   2026-11-22 `Viewport` has no C++ class at all, and a viewport's RGSS1
   cascade runs in `disposeHostedElement`'s C++ frames.
4. ~~**Bitmap.**~~ Done in full (B1–B5 below), including hires and mega
   bitmap child paging. Only the Ruby-facing facade stays in C++.
5. ~~**Graphics.**~~ Done in full (see *Graphics — done* below): the frame
   clock, frame skip, geometry and layout, brightness, `freeze`, `transition`,
   the fades and the movie player live in Rust. The facade keeps the engine
   thread plumbing, the scene tree and the compositing call.
6. ~~**Delete the engine's graphics API.**~~ Done: the engine draws nothing
   itself any more — no shader layer, no texture pool, no vertex buffers, no
   context of its own, and the app's interface goes through the renderer too.
   `crates/susanoo-render` speaks Vulkan first and OpenGL ES when Vulkan
   cannot give it a device or a surface for the window (`docs/renderer.md`,
   *Backends*); both run the same pipelines, and a machine that offers neither
   cannot run the app. Only the drawing loop itself is C++, because a Rust
   frame between a C++ `throw` and its handler would be undefined behaviour.
7. ~~**Font and fonttext.**~~ Done (see *Font — done* below). `fonttext.h` and
   `fonttext.cpp` are deleted; the face is the host's handle.

#### Bitmap — B1–B5 complete

`bitmap.cpp` fell from 4 038 lines before B1 to a 402-line facade: the
209-line facade plus the text and child packet filling that
`bitmap-marshal.inc` (deleted) held. No bitmap algorithm, animation state,
pixel allocation, text layout or text packet rule remains in C++.

- **B1 — storage.** `render.rs` owns textures and oversized CPU images.
  CPU operations are tiled in both dimensions, with overlapping borders for
  blur; source crops exceeding the device limit are tiled too. Static GPU
  clones stay on the GPU. Surfaces are borrowed views, never pixel owners.
- **B2 — operations.** `susanoo-scene/src/bitmap.rs` implements clipping,
  opacity, blit planning, argument clamping and all kgl CPU passes.
  `bitmap_host.rs` owns taint, dispatch, hires forwarding and invalidation.
- **B3 — pixels and files.** Get/set pixel, raw replacement, independent
  clones, frame snapshots and PNG/JPEG/BMP saving run in Rust. Single GPU
  pixel writes do not trigger readback. The facade only bridges paths and
  streams from the existing filesystem.
- **B4 — text.** `bitmap_text.rs` does measure, UTF-8 trimming, italic
  advance, squeeze, alignment, shadow and outline compositing on
  `susanoo-font`. `bitmap_marshal.rs` builds the packet `bitmap_text.rs`
  takes from the two `Font` objects' ids: the faces, their hires multipliers,
  the `FLAG_*` bits and the colour bytes are Rust's. The facade passes only
  what the engine still holds — the two `Color` objects, the rectangle, the
  alignment and the three config values (`MKXPZ_TEXT_*`) — and no font handle
  crosses the ABI any more. The packet bytes were captured from the deleted
  C++ glue and are compared byte for byte in `bitmap_marshal_tests.rs`.
- **B5 — animation, GIF, hires and paging.** Animation state and frame pixels
  live in Rust; `image` decodes composited GIF frames. The 1 923-line libnsgif
  vendor is deleted. `bitmap_child.rs` plans every child allocation, visibility,
  shrink, wrap and source copy. The host executes those plans. Hires links,
  rectangle scaling, pixel averaging and frame edits are Rust operations.

`MkxpzHostBitmap` is a panic-safe request/reply ABI, with no callbacks into
C++. The object map is mutex-protected; errors return before the facade throws
an engine exception. Ruby-visible Font/Bitmap references and disposal signals
stay with the facade. ABI size/offset and opcode tests cover the packet mirrors.

Verification: 16 unchanged goldens, XP 29/29, VX 3/3, 805 Rust tests;
`bitmap_store` and `bitmap_extended` cover CPU/GPU copies, seams, raw pixels,
GIF frame selection, animation source blits and hires text. An explicit,
headless GPU test checks child rebuilding/invalidation and hires routing
without opening a desktop window. The hires alpha-compression copy/paste bug
(which inverted instead) is fixed and covered by both tests. Transparent hires
pixel averages return zero RGB rather than dividing by zero.

#### Graphics — done

`graphics.cpp` fell from 1 456 lines to a 663-line facade plus 379 lines of
the movie player (Theora glue around the host decoder, which stays on the RGSS
thread). No timing, geometry or brightness arithmetic remains in C++.

`MkxpzHostGraphics` (request: an opcode, five integer arguments and eight
doubles; reply: 32 doubles and a flag word) runs one panic-safe `entry` into
`crates/susanoo-app/src/graphics_host.rs`:

- **Frame clock.** `Limiter` owns the ideal frame time, the delay computation,
  the ideal-difference correction, the frame-skip verdict and the 41-sample
  average frame rate. `Graphics.update` asks the host whether to skip, waits
  with `DELAY`, then reports the frame with `FRAME_DONE` and samples the
  runtime.
- **Geometry.** Low-res and backbuffer sizes, screen size and offsets, the
  backing scale, window size, fixed aspect ratio, integer scaling with
  last-mile handling, and `resize_screen` all live in Rust. Window messages
  arrive as `WINDOW_RESIZED`; the host answers with the rectangle the picture
  should occupy, the facade hands it to `SusanooHost::layout` (the pad can
  move the picture), and `SET_LAYOUT` closes the loop. `SCALE` and
  `RESIZE_WINDOW_CHECK` gate the two resize requests that the event thread
  still performs.
- **Brightness, fades, freeze and transition.** `SET_BRIGHTNESS` normalises to
  0..1; `FADE_BEGIN` captures the starting brightness once (the engine's own
  loop depends on that — a per-step recomputation left `fadeout` short, which
  the new `graphics` sanity scene caught), `FADE_STEP` returns the value for a
  step, `FREEZE` reserves the kept-frame slot and `TRANSITION_BEGIN/STEP/END`
  drive the progress the compositor samples. Since 2026-11-22 the frame that
  uses them is the host's (`frame_host.rs`: the composite, the kept frame, the
  transition item and the flat dim), and the C++ `HostRender` facade is gone.
- **Settings.** Frame rate, frame count, frame skip, thread safety, smooth
  scaling, integer/last-mile scaling, fixed aspect ratio and scale are stored
  in Rust and read back through `STATE`.
- **The arithmetic that was left.** Brightness normalisation (0..255 to
  0..1) and the dim a frozen fade draws come back from `SET_BRIGHTNESS` and
  `FADE_STEP`; the clamped transition `vague` from `TRANSITION_BEGIN`; the
  rounded average frame rate `Input#recalc_repeat` wants from `REPEAT_FPS`;
  a display size divided by the backing scale from `DISPLAY_SIZE`; and the
  movie sprite's scale and origin from `MkxpzHostFilm::layout`.
- **The movie player.** `Graphics.play_movie`'s pacing, the wait for the
  decoder, the soundtrack's late start and its feed to the mixer (about a
  quarter of a second ahead), the two-second audio lookahead and the catch-up
  frame skipping were `Movie`'s 379 lines in `graphics.cpp`; they are
  `crates/susanoo-app/src/movie_player.rs` behind `MkxpzHostFilm`, with the
  pacing rules (`frame_ms`, `behind`, `audio_wants`, `audio_ahead`) as separate
  functions and tests. The engine opens the file, asks what to do next and
  shows the pixels it is given. The old decoder ABI (`MkxpzHostMovie`,
  `theoraplay-host.h`) is gone: the decoder is the host's own
  `movies.rs::Decoder` now.

**The frame cycle is Rust's too (2026-11-22)**: `crates/susanoo-app/src/
frame_host.rs` owns `ScreenScene::composite`, `Scene`'s nested plan,
`drawHosted`/`drawItems`, the tilemap `prepare` loop, the present
(`swapGLBuffer`), and the frame bodies of `freeze`, a transition step and a
fade's frozen step. `display/graphics.cpp` is 1 044 lines (from 1 331) and keeps
only the engine thread plumbing, the scene records' geometry, the render lock,
`Graphics::reset`'s disposable loop and the movie shim. The C++ `HostRender`
forwarding, `display/host-render.h`, the C++ copy of the geometry-change loop
and `Bitmap::updateAnimations`' C++ entry are gone; the host `MkxpzHostFrame`
answers a status and a message instead of throwing, and the facade raises the
`MKXPError` in its own frames.

Verification: 16 unchanged goldens, XP 29/29 (the new `graphics` scene checks
brightness round-trip, `fadeout`/`fadein` reaching 0 and 255, `frame_count`,
`delta` and `average_frame_rate`), VX 3/3, 761 Rust tests, and Infinite Fusion
running with a live rotation (portrait and landscape layout, pad included).
`render_abi.rs` now also pins the Graphics packet sizes/offsets and the opcode
order against the header, and `graphics.cpp` carries the matching
`static_assert`s.

#### `display/graphics.cpp` is gone (2026-11-22)

The last C++ file of the display classes has been deleted: the engine's
`Graphics` is `crates/susanoo-app/src/graphics_engine.rs` now, and the engine
keeps only the three things a Rust frame may not do for it.

**What moved.** The whole state machine, in the C++ order and with the C++
checks: `Graphics.update` (the window-adjust wait, the clock sample, the
shutdown and reset checks, the sync point's halt, the frame decision, the resize
poll, the present and the frame counter); `wait`, `freeze`, `transition` and both
fades (each frame checking the run's flags where the C++ loop did); the screen's
scene record and its geometry (the old `Scene`/`ScreenScene`, now the graphics
engine's record, with `SharedState` holding the record and no `Scene` class left
anywhere); `Graphics.reset` (every live bitmap, then the live disposables in
creation order under the render lock, then the repaint wait); `snap_to_bitmap`
and `screenshot` (the bitmap the caller adopts, the file the engine writes);
`resize_screen`/`resize_window`/`scale`/`center` (the host's arithmetic, the
loop's requests); the movie shim (the file, the frame bitmap, the letterbox and
the two sprites around `movie_player.rs`); and the recursive render lock
(`lock`/`unlock`, taken only in thread-safe mode).

**What the engine keeps** (`runtime/mkxp-z/src/susanoo-host-graphics.h`,
`MkxpzHostGraphicsEngine`): `start`/`finish` (where `SharedState` constructed and
freed its `Graphics`), `run` (one `MKXPZ_RUBY_GRA_*` operation), `waits`/`locked`
(the per-operation GVL and lock rules), `lock`/`unlock` (the C++ disposals),
`repaint` (the message box's repaint wait) and `screenMapping` (the picture's
ratio and offset, which the mouse mapping reads). `binding/ruby-bootstrap.cpp` is
825 → 596 lines: it keeps `rb_thread_call_without_gvl`, the lock around the
operations the binding locked, and the two `longjmp`s (`scriptBinding->terminate`
and `reset`, which an operation's `MKXPZ_GRAPHICS_TERMINATE`/`_RESET` answer
asks for). A failure is the engine's `Exception::Type` and its text in a
`MkxpzGraphicsError`, so Rust raises it as before.

**Deleted with the file**: the C++ `Scene`/`ScreenScene` (`display/scene.h`),
`SyncPoint`'s last C++ caller, `RGSSThreadData::sizeResoRatio`/`screenOffset`
(the graphics engine answers them), `Graphics::lock`'s macro pair
(`GFX_LOCK`/`GFX_UNLOCK` are the table's calls), and
`MkxpzEngineRubyScene` in C++ — the three calls the Ruby scene classes make are
`crates/susanoo-app/src/scene_host.rs`'s `HOST_SCENES` now, installed from
`engine.rs`, and `susanoo-host-ruby-scene.h` went with it (its last caller was
`graphics.cpp`). The bitmap facade followed: `display/bitmap.h`,
`display/surface.h`, `display/pixels.h` and `display/rotate-rect.h` had no
includer left once `Graphics` made its own bitmaps through the host, so
`display/` holds `font.h` alone. C++ (`src` + `binding`, `.cpp` and `.h`) is
**9 497** lines and five `.cpp` files.
`MkxpzHostScene`, `MkxpzHostFrame`, `MkxpzHostFilm`, `MkxpzHostBitmap` and
`SusanooHost::{layout,speed,displaySize}` have no C++ caller left; their
removal is the next ABI step (they are still installed, and Rust calls the
functions directly).

**Left in C++ on purpose** (and the reason the file could still go): the GVL
handover is Ruby's own (`rb_thread_call_without_gvl`) and the render lock is
recursive, which Rust's `Mutex` is not — so the engine lends Rust both, with the
per-operation rules pinned in one table (`graphics_engine.rs`'s
`OP_PROPERTIES`, the C++ table's values).

**Verified**: 1 260 Rust tests (9 new: the operation rules, the failure/status
mapping, the render lock's recursion, the start struct's layout, the screen
record, the property round trip, the movie step, the bitmap handle and the
repaint's early exit), `cargo fmt`/`clippy -D warnings`/`deny`, the desktop
engine builds, the 16 script-runner cases are byte-identical (reset, dispose,
bitmap's `screenshot`/`snap_to_bitmap`, sprites, order), the Ruby surface is
unchanged (1 036 lines), and the XP sanity game runs headless through the new
path: 37 ok, 0 failed — the `movie`, `movie_unsupported`, `transition`,
`transition_map`, `graphics` and `render` steps included.

#### Sprite and Plane — state and frame (2026-11-21)

The first step of `binding/scene-ruby.cpp`'s element classes, and the pattern
the rest of them follow. Both classes' own state is the host's: the objects a
sprite or a plane points at — its `bitmap`, its `pattern`, and the `src_rect`,
`color` and `tone` objects it owns — are `susanoo-scene/src/refs.rs`'s, held as
the engine's addresses and never dereferenced there. So is the **frame** they
draw: `MkxpzHostScene::ownItems` takes the element's flash handle and whether it
(and its viewport) shows, resolves the handles through the stores — the bitmap's
liveness, size, texture and "mega" flag, the value objects' channels, the
configuration's two smoothing choices — builds the frame and describes it.

What the C++ `draw()` did in nine steps of marshalling is now one call:
`SusanooHost::drawOwnFrame(p->host, flashHandle(), drawable)`. `SpritePrivate`
and `PlanePrivate` keep the host handle, the viewport and their `EtcTemps` (the
objects a sprite the engine makes for itself draws with until `initDynAttribs`
gives Ruby its own) — no `Bitmap *`, no `Rect *`, no `Color *`, no `Tone *`. The
`bitmap=` rule moved with the state (the same bitmap is no change, a disposed
one clears the element, a sprite takes the bitmap's whole rectangle as its
source), and the identity of the wrapped `src_rect`/`color`/`tone` objects is
untouched: they are the same host objects, read through the same table.
`src_rect=` is one of the value copies `hosted_set_value` makes
(`refs::SRC_RECT`, `refs::CURSOR_RECT` and `refs::RECT` are all `Rect`
objects): the argument's four numbers are copied into the element's own `Rect`
and the argument is not adopted. That copy is load-bearing — Infinite Fusion
6.9.2 draws each map tile as a sprite and assigns its `src_rect` before
mutating the same object — and `tests/game/main.rb`'s `sprite_src_rect` step
pins it.

Verification: the Ruby surface unchanged (1036 lines), the engine builds, 14 new
Rust tests (the reference slots, the `bitmap=` rule, the frame from a
`Resolved`, the host's `ref`/`setRef`/`ownItems` including their null cases), and
`tests/runner/cases/sprites.rb` — a new runner case that draws sprites and
planes and reads the frame back with `Graphics.snap_to_bitmap`: position,
`src_rect`, zoom around the origin, mirror, opacity, blend types, colour, tone,
flash, wave strips, bush, `z` and RGSS1's creation order, disposal (of the
element and of its bitmap), a viewport's offset and clip, and a plane's tiling
with `ox`/`oy`/zoom/opacity. The same 20 pixel lines before and after the move.

Both `SpritePrivate` and `PlanePrivate` are gone now: the objects themselves are
Rust's (below, "Plane — the first element whose object is Rust's" and "Sprite —
the second element whose object is Rust's"), and what those facades kept is a
`Hosted` record in `crates/susanoo-app/src/scene_host.rs`.

#### Plane — the first element whose object is Rust's (2026-11-22)

The step after the state and the frame: the *object* moves too. Before it, a
Ruby `Plane` held a C++ `Plane *` (a `ViewportElement` and a `Disposable`) whose
private was the host handle; the class, its `rb_data_type_t`, its allocator and
every call `MkxpzEngineRubyScene` made for it lived in `binding/scene-ruby.cpp`.
Now a Ruby `Plane` holds one host record in its typed data and there is no
`Plane` in C++ at all.

**The design that made it possible** is in the plan, not in a bigger table. The
frame's composition plan, a scene's member list, a viewport's RGSS1 children and
the live disposables are lists of `MkxpzSceneEntry` (`{owner, kind, flags}`):
`MKXPZ_SCENE_ENTRY_FACADE` is a C++ facade's subobject the engine calls its own
virtual on, `MKXPZ_SCENE_ENTRY_HOST` is a Rust-owned record the engine reaches
through the host (`describeHosted` describes, the engine submits;
`setHostedGeometry` replaces `onGeometryChange`; `disposeHosted` replaces
`dispose`). A plan entry of the host kind carries
`MKXPZ_SCENE_ENTRY_DRAWABLE` — the element and its scene's own element (a
viewport) are visible — which is the `viewport->getVisible()` the C++ `draw`
read, resolved by `scene_plan` from a new `Scene::set_element` link. The lists
mix the two kinds, so the other six classes keep their facades while they wait.

**Where the object lives.** `crates/susanoo-ruby/src/plane.rs` owns `Plane`'s
class, its typed data, its allocator and its free function (the `Font`/`Bitmap`
pattern) and all the Ruby behaviour: `initialize` (the `|o` viewport, the scene
it registers in, the RGSS1 child join, the `Color`/`Tone` objects it owns),
`dispose`/`disposed?`, `z`/`visible`, `viewport`/`viewport=`, `bitmap`/
`bitmap=`, the six int/float attributes and `color`/`tone`, with the C++'s
check order and return values. `crates/susanoo-app/src/scene_host.rs`'s
`Hosted` record owns what `PlanePrivate`, `SceneElement` and `Disposable` owned:
the scene object (`Option`, because a disposal frees it), the element record
(owner = the record's own address) with its scene and child links, and the
disposable record in the process-wide registry with kind `HOST`. The
`PlaneObjects` trait is the seam (the crate cannot depend on the app), its
implementation is `HOST_PLANES`, installed from `engine.rs` like the bitmap
store.

**Deleted from C++**: the class and its private, `DEF_TYPE`/`DECL_TYPE`,
`allocPlane`, `planeBindingInit`, and the `Plane` cases of `typeOf`,
`disposableOf`, `alloc`, `destroy`, `create`, `initAttribs`, `getInt`, `setInt`,
`getFloat`, `setFloat`, `getBool`, `setBool`, `getObject`, `setObject` and
`setValue`. `scene-ruby.cpp` is 3 279 lines (from 3 444); C++ (`src` +
`binding`, `.cpp` and `.h`) 16 140 (from 16 672). About 180 lines were
Plane-specific; the rest of the delta is the shared plan plumbing the next
classes reuse.

**What stayed, and the one thing that needed the engine.** The scissor pair, the
cascade's executor and the other facades stay in C++: they are the engine's
frames. Three calls were appended to `MkxpzEngineRubyScene`: `screenScene` and
`viewportScene` (the record a plane with no viewport, or with one, registers in
— only C++ knows a `Viewport`'s record) and `disposeHosted`, which takes
`GFX_LOCK` around the host's disposal exactly as `Disposable::dispose` did, so
the free function and `Plane#dispose` cannot free a texture under a frame. No
call raises; a Ruby `longjmp` never enters a Rust frame and a C++ exception
never leaves one.

**Verification**: the Rust gates (fmt, clippy `-D warnings`, 1 187 tests, 8 new
ones for the entry lists, the mixed plan, the hosted record and its disposal),
the desktop engine, `tests/rbsurface/check.sh` unchanged (1 036 lines), and
`tests/runner/check.sh` unchanged (15 cases — `sprites.rb`'s four plane pixel
facts and `dispose.rb`'s cascade and reset facts included). A manual, uncommitted
probe checked the rest of the lifetime: a plane clipped by its viewport,
`viewport=` as a reparent that disposes neither viewport, the new viewport's
cascade disposing it, a second `dispose`, and a `Reset` disposing a live plane
(any property afterwards raises `RGSSError: disposed plane`).

#### Sprite — the second element whose object is Rust's (2026-11-22)

The class that closed the last exception on the switchboard, because it had one
caller that was not a script: `graphics.cpp` showed a movie through two C++
`Sprite`s (`showEngineSprite`), so its facade could not simply be deleted like
`Plane`'s.

**Where the object lives.** `crates/susanoo-ruby/src/sprite.rs` owns the class,
its `rb_data_type_t`, its allocator, its free function and every method, over
`susanoo_ruby::sprite::SpriteObjects`; `crates/susanoo-app/src/scene_host.rs`'s
`HostSprites` implements it over the same `Hosted` record a plane has, with two
fields a sprite adds: the **flash** (`susanoo-scene/src/flashable.rs` — the C++
`Sprite` was a `Flashable`, and `describeHosted` now reads the face from the
record) and the **`EtcTemps`** — the `src_rect`, `Color` and `Tone` an
engine-made sprite draws with, which a movie's sprite keeps for its whole life
and which the record releases. `hosted_set`/`hosted_get` learned the sprite's
own property namespace (`MKXPZ_SPRITE_*`) and `y=` also writes the element's
sprite y (`MKXPZ_SPRITE_SORT_Y`: the RGSS2 tie-break, 0 in RGSS1). `width` and
`height` read the source rectangle through the value objects, and the bitmap
rule (`nullOrDisposed` plus a sprite's source rectangle taking the bitmap's
whole rectangle) is one shared helper, `set_bitmap_reference`.

**The movie's sprites** are the host's too: two appended `MkxpzHostScene`
entries, `engineSprite` (a hosted `Sprite` in the screen's scene with a bitmap,
zoom, position and z — what `showEngineSprite` built) and `freeEngineSprite` (a
disposal under the graphics lock and the record's release — what
`delete sprite` did). There is one implementation of a sprite in the tree.

**Deleted from C++**: the `Sprite` class and `SpritePrivate`, `DEF_TYPE`/
`DECL_TYPE`/`#define SpriteType`, `allocSprite`, `spriteBindingInit`,
`showEngineSprite`/`hideEngineSprite`, every `Sprite` case of the switchboard,
and — with their last caller — its `getFloat`, `setFloat`, `width` and `height`
entries. `binding/scene-ruby.cpp` is 3 279 → 2 782 lines.

**One ordering constraint**: RGSS1's `module RPG` subclasses `::Sprite` while it
is evaluated (`class Sprite < ::Sprite`), so `define` calls `scene::define`
before `engine_module::define`, where the engine's `mriBindingInit` used to
define the class.

**Verification**: the Rust gates (1 194 tests, the sprite's typed data, the
sprite y of RGSS1 and RGSS2, the movie sprite's plan entry/geometry/temps and
disposal, the flash, the source rectangle's size), `tests/runner/check.sh`
unchanged at 15 cases (`sprites.rb` byte-identical), `tests/rbsurface/check.sh`
unchanged, and the XP test game on the desktop at `37 ok, 0 failed` with the
`movie` step.

#### Viewport — the rectangle, the geometry and the effects (2026-11-21)

The same step for the element that is a scene as well as an element, and the
one whose rectangle a script changes *through an object it already holds*.

- **The objects it points at are `refs.rs`'s.** `Viewport#rect`, `#color` and
  `#tone` are the sixth, fourth and fifth reference slots
  (`MKXPZ_SCENE_REF_RECT` appended after the five Sprite and Plane use), so the
  facade holds no `Rect *`, `Color *` or `Tone *` any more: `getRect()` and the
  other two are one `ref` call each, and `initDynAttribs` clones the rectangle
  it was made with into the object Ruby wraps, exactly as `src_rect` does for a
  sprite. The identity Ruby sees is untouched — the same host objects, the same
  instance variables — and the engine names them without owning them, so they
  outlive a disposed viewport that a script still holds.
- **The rectangle is the geometry, and the decision is Rust's.**
  `ViewportPrivate::syncRect` compared the Ruby `Rect` with the scene record's
  rectangle before every draw, and on a difference pushed it through
  `setGeometryRect` + `notifyGeometryChange` + `recomputeOnScreen`.
  `Viewport::sync_rect` (`susanoo-scene/src/viewport.rs`) is that comparison
  against the record — which stays the one owner of the geometry, so nothing is
  duplicated — and the host call `viewportSyncRect(object, scene)` answers
  whether it moved; the engine then notifies the members, and only then. That
  is what keeps `viewport.rect.set(...)` and `viewport.rect.x = 5` working
  exactly as they did (the `viewport` golden is the scene that tests it).
  `ox`/`oy` went the same way: `sceneSetOrigAxis` sets one component of the
  record's origin and says whether anything changed, so `setOX`/`setOY` are two
  lines instead of a read-modify-write dance in C++.
- **Its own frame is `viewportItems`.** `ViewportPrivate::drawEffects` marshalled
  the rectangle, the screen's size, the colour, the tone, the flash and an
  `onScreen` flag into a `MkxpzViewportFrame` and called `drawObject`. The host
  now resolves all of it from the objects the viewport holds
  (`scene_host.rs`'s `viewport_frame`), computes the on-screen test itself
  (`rects_intersect(parent, rect)`, recomputed instead of cached on every change)
  and describes the effects; `MkxpzViewportFrame` is gone with the marshalling.
  The same call hands back the rectangle, so the scissor box the children draw
  inside is the one the host read.
- **What stays in C++, and why.** `Viewport::composite` keeps three things: the
  `emptyFlash()` early return (a hiding flash replaces the children), the
  `pushClip`/`popClip` pair around `Scene::composite()` — drawing is calling a
  C++ virtual, and that is where the frame is — and the RGSS1 child cascade's
  executor (`afterDispose`), which disposes C++ objects and may therefore raise
  in a C++ frame. A Rust frame between that `throw` and Graphics' guard would be
  undefined behaviour, so the executor stays; since 2026-11-22 the list it walks
  and the order it walks it in are the host's (`sceneCascadePlan`,
  `susanoo-scene/src/scene.rs`), and `joinViewport`/`leaveViewport` are one host
  call each. **The class itself moved on 2026-11-22**: what this paragraph says
  stays in C++ is now `Scene`'s nested composite (`drawViewportRecord`) and
  `disposeHostedElement`, both in the engine's frames, and the record owns the
  scene its children register in (`docs/cpp-free.md`, "Viewport with no C++
  object").

Verification: the Ruby surface unchanged (1036 lines), the runner cases
unchanged (12 cases; `sprites` draws an element inside a viewport and reads the
pixels back with `Graphics.snap_to_bitmap`, so the offset and the clip are
checked on every run), the engine builds, and 14 new Rust tests (599 → 613 in
the three crates): the reference slots and their filter, the rectangle/record
sync reported once, the origin component, the geometry as the parent frame, the
effects from the objects the viewport holds, the clip from the rectangle a
script changed in place, the objects outliving the handle, the null cases, the
screen size, and the table's layout. On the desktop, `tests/golden/xp/viewport.png`
re-renders at 0 differing pixels; `viewport_effects` differs only in ±1 channel
steps of the grey, the same rounding the untouched `plane` (42 800 pixels) and
`sprite_effects` (255) scenes show between the device's Vulkan and the desktop's
shadow renderer, so the device goldens remain the referee for those two.

One thing found on the way, left alone on purpose: the effects' port made the
flash 255 times fainter than a sprite's (a viewport's `Flashable::flashColor()`
is already normalised, and `describe` divides by 255 again). It is kept, because
a port does not change what a script sees and no golden covers a viewport
flash; fixing it needs a step of its own.

#### Font — done

`font.cpp` fell from 1 456 lines to 478 (and `fonttext.h`/`fonttext.cpp`, 359
lines, are deleted). Only ids, the Ruby `Color` objects and value marshalling
are left; the registry is the host's.

`MkxpzHostFonts` (`crates/susanoo-app/src/font_host.rs`) keeps what
`SharedFontStatePrivate` and `FontPrivate` held: the substitutions, the family
sets (`regular`/`other` plus the two SFNT groups, with `chosen()`'s
precedence), the size-to-ppem cache, the pool of faces (two per family and
ppem — plain and outlined), the default family, the scale, kerning, hinting,
the configured solid-name list, and every `Font` attribute.

- **Files.** The "Fonts/" scan reads each file once and hands the bytes over;
  upstream re-read it for every new size. The family and style come from the
  file's name table (the plain names, then the SFNT records grouped by
  platform and language), as `initFontSetCB` did.
- **Sizes.** `windows_ppem` decides the pixels per em exactly as before (VDMX,
  else the OS/2 and hhea metrics, 0 for a font that is not scalable, then the
  configured scale with the 1 px and 5 px floors), and the hires multiplier
  applies after. The pure rules are in `susanoo-font/src/registry.rs` with 24
  tests; the stateful part is in `font_host.rs`.
- **Faces.** A face is the opaque handle `MkxpzHostFont` draws with, so
  `bitmap_text.rs` is untouched: `Font#getFaceHandle(outline)` resolves through
  the pool and configures the style and outline the object asks for. The host
  remembers each face's style and outline, as `MKXPZ_TTF_FONT` did.
- **Objects and statics.** A `Font` is an id; size, name, flags, hires
  multiplier and the solid flag live in the host, and the copy the Ruby glue
  makes keeps the faces the original resolved. The integer defaults
  (`default_size`, bold, italic, outline, shadow) and the per-version initial
  names are the host's too; the default colors stay C++ objects, as do the
  per-object colors, because the bindings hand out references to them.
- **Deviations that cannot be seen.** A name is compared after ASCII
  lowercasing only (as `std::tolower` on bytes did), a substitution target has
  to be lowercase to find a set (upstream behaved the same: the sets are keyed
  lowered and a substituted value is not lowered again), and hinting is
  accepted and ignored, as RGSS does.

Verification: 16 unchanged goldens, XP 29/29, VX 3/3, Infinite Fusion on the
emulator, 805 Rust tests; `font_host_tests.rs` covers the scan, presence, a
face at a size, the pool, the bundled fallback, substitutions, object
attributes, an illegal size, the copy, every RGSS version's defaults, the
solid flag, null packets and unknown opcodes.

##### The rest of `Font` — done 2026-11-21

`display/font.cpp` (345 lines) is deleted. What it still held was the last of
the class: the `Font` object, its typed data, its allocator and free function,
and its `Color` objects, which the bindings hand out.

- **The object is the host's.** `crates/susanoo-ruby/src/font.rs` has the typed
  data (`DataType::new`), the allocator (`Font.allocate` holds no font until
  `initialize`) and the free function (the host's object, then the handle).
  A `Font` is one `int id`; the attributes, the faces and four `Color`s are
  `font_host.rs`'s (`Object`). The id's layout is the engine's `Font`
  (`display/font.h`, `static_assert`ed) because `Bitmap` keeps a `Font *`.
- **The colours keep their C++ owners.** The object owns the `Tmp` pair (clones
  of the class defaults, freed with it); `#color`/`#out_color` are clones
  `initDynAttribs` makes and the Ruby `Color` objects own, wrapped by
  `typed::wrap_property`. `Font#color=` and `Font.default_color=` assign the
  values in place (so the class-level colour a game set is what later fonts
  copy), and a new binding run clones the process-lifetime `Tmp` pair again —
  the C++ statics' behaviour exactly.
- **The class is defined from Rust** (`font::define_class`, from
  `MkxpzHostRuby::defineFont` in the place `fontBindingInit` had: after the
  value classes, before the Bitmap binding). Its allocator, its `Color` ivars
  and its per-version `default_name` are made there; the methods stay in
  `font::define`, as the other classes' do.
- **`display/font.h` is a facade with no state**: `SharedFontState` forwards
  the "Fonts/" scan, the default family and the config to `MkxpzHostFonts`, and
  `Font` forwards the id, the two colours and the object's copy to it. The
  bundled fallback font is compiled into the host (`include_bytes!` of
  `runtime/mkxp-z/assets/liberation.ttf`, or with the `cjk-fallback-font`
  feature of `susanoo-app` of `wqymicrohei.ttf`, the choice the meson option
  `cjk_fallback_font` made before the port), so no engine call carries it.
- **What the engine's C++ still calls**: `Font(size)`, `~Font`,
  `operator=`, `hostId()`, `getColor()`, `getOutColor()` and
  `Font::initDefaults` — all of them from `Bitmap`'s text packet, the default
  font and the shared-state bootstrap.

Verification: the Ruby surface unchanged (1036 lines), the engine builds,
`font_host_tests.rs` gained the object/colour test (`create`, the class
defaults, `initDynAttribs` for RGSS1 and RGSS3, `color=` in place, the copy,
the assignment, the clone after a new registry), and `tests/vm.rs` checks the
typed data and the ivar identity (`Font.default_color` is a `Color`,
`Font#color` is each object's own).

##### `Bitmap` — done 2026-11-21

`display/bitmap.cpp` (285 lines) and the engine's `MkxpzEngineRubyBitmap` table
are deleted. What the file still held was the last of the class: the `Bitmap`
object, its typed data, its allocator and free function, its `Font` reference,
its hires/lores twins, its change counter and its `Surface` view.

- **The object is Rust's.** `crates/susanoo-ruby/src/bitmap.rs` has the typed
  data (one `int id`, the host bitmap's), the allocator (`Bitmap.allocate` holds
  nothing until `initialize`), the free function (the host bitmap, then the
  handle), `dispose`/`disposed?` (the pair `disposable-binding.h` had) and every
  method — the same methods that lived there before, now reaching the host
  through `susanoo_ruby::bitmap::Bitmaps` (`crates/susanoo-app/src/bitmap_host.rs`,
  installed in `engine.rs` once) instead of through an engine table. The trait is
  four entries: `run` (one `MkxpzBitmapRequest`), `knobs` (the five `Config`
  values text packets and creation carry, recorded by `config_host.rs`),
  `frame_rate` and `default_font` (the engine's `SharedState::defaultFont`, which
  `sharedstate.cpp` registers with `MKXPZ_FONT_OBJECT_SET_DEFAULT`).
- **The state is the host store's.** A bitmap's `Font` object id, its
  hires/lores twins, its animation and frame cache, its taint and child paging
  were already there; the change counter (`Bitmap::changeCount`, `INFO` field
  11) and the font slot joined them. `dispose` is one `MKXPZ_BITMAP_FREE`, which
  frees the pixels, detaches a lores bitmap's pointer to the twin and disposes
  the twin with it — the C++ `releaseResources`/`afterDispose` pair, with the one
  difference that the `assumingRubyGC` flag is gone (it decided who *deleted* the
  C++ object; with no C++ object both paths dispose the twin).
- **`display/bitmap.h` is a facade with no state.** A `Bitmap` is the host
  bitmap's id (`int`, `static_assert`ed against the Rust handle) and the calls
  the scene elements and `Graphics` make: geometry, `hostTexture`, `megaSurface`
  (one `Surface` view per thread, borrowed from the host's pixels),
  `ensureNonAnimated`, `changeCount`, `hostKeepFrame`, `replaceRaw`,
  `fillRect` (the movie letterbox), `saveToFile`, `dispose`, `isDisposed`, and
  `create`/`load`/`around`/`destroy` for the bitmaps `Graphics` makes itself.
  It is **not** a `Disposable` any more: `isDisposed` asks the host
  (`MKXPZ_BITMAP_ALIVE`), and `Graphics::reset` disposes every live bitmap with
  one `MKXPZ_BITMAP_DISPOSE_ALL` in the place the disposable list's loop had
  them (no disposal of one kind depends on another's, so the order inside the
  loop is not observable).
- **Every host bitmap has an owner, on both sides.** A request is a transaction
  in the store (`bitmap_host.rs`'s `Transaction`, which `Store::execute` opens
  and `Drop` closes): the bitmaps a request creates are recorded and released
  when it fails or panics before its reply, because a caller that got an error
  never learns their ids — `CREATE` with a companion that will not link, `LOAD`
  whose animation is refused, `CLONE` of a twin that fails. A nested request (a
  hires twin's op) rolls back only what it made, and what it did hand over stays
  the outer request's to free. On the engine's side `BitmapOwner`
  (`display/bitmap.h`) is the same rule for the handles `Graphics` makes itself:
  the transition map (which a plain `delete` used to drop without releasing the
  host bitmap), the snapshot, the screenshot and the movie's letterbox, freed on
  every exit including a throw from a host call, with `Bitmap::destroy` freeing
  the handle even when the host refuses the release so that no destructor can
  throw on the way out. The movie's sprites are taken down before the bitmaps
  they show, and `Bitmap::load` frees the twin it linked when the link fails.
- **`Graphics.snap_to_bitmap`** answers the host bitmap's id
  (`MkxpzEngineRubyGraphics::snapToBitmapId`) and Rust makes the Ruby object, its
  typed data and its ivars — the C++ `wrapObject` + `bitmapInitProps` pair.
  `Graphics.screenshot` keeps its own handle around that id.
- **`Bitmap#to_file`** normalises its path in the store through the host's file
  table, as the C++ facade's `FileSystem::normalize(name, 1, 1)` did; without
  that a relative "Graphics/Pictures/x.png" would land next to the process.
- **Three shapes the C++ had that are gone.** The `Hires/<name>` replacement of
  a *loaded* bitmap is looked up once (the C++ constructor recursed into itself,
  which only ever found "Hires/Hires/…" and stopped); the text packet's
  default-font bit is now accurate for the only bitmaps that could draw with the
  default font (C++-made ones never do: every Ruby bitmap gets a `Font` object);
  and `draw_text` bumps the change counter only when the host actually blits
  glyphs (the C++ bumped it even for an empty string, which no tilemap could
  observe: a bitmap whose pixels did not change needs no rebuild).

Verification: the Ruby surface unchanged (1036 lines), the engine builds,
`tests/vm.rs` runs the class against a stub store (argument order, the disposed
message, the load failure's class and text), `bitmap_host_tests.rs` pins the
opcode order against the header, and two new runner cases carry the invariants:
`tests/runner/cases/bitmap.rb` (size, pixels, raw round trip, copies, the Font
identity and value copy, text metrics and drawing, animation, snapshots, the
screenshot, dispose) and `bitmap_hires.rb` (a created twin, `#hires=` detaching
it, the disposal propagating to it, a `Hires/` file as the twin, and an image
without one).

#### What is left in `display/`

As of 2026-11-22 `display/` holds no `.cpp` file at all: the rows below that say
"gone" are the ports recorded above, and `graphics.cpp` is the last one that
went (`display/graphics.cpp` is gone, above).

Every algorithm, state machine and rule of the display classes is in Rust. The
directory keeps the Ruby-facing shells, which cannot move while `binding/` is
C++: an object that Ruby holds must stay a C++ object with these method
signatures.

| File | Lines | What is there |
|---|---|---|
| `graphics.cpp` | gone | **deleted 2026-11-22**: the frame loop, the request flags, the locks, `ScreenScene` and the movie shim are `crates/susanoo-app/src/graphics_engine.rs` |
| `tilemap.cpp`, `tilemapvx.cpp` | gone | both tilemaps are facades in `binding/scene-ruby.cpp`: their objects, tables and atlases are the host's, the frames are `tilemapItems`/`tilemapVXItems` and what is left is the scene elements and the `prepare` hook |
| `viewport.cpp` | 290 | the clip push/pop, the child composite call, frame marshalling |
| `sprite.cpp`, `window.cpp`, `windowvx.cpp`, `plane.cpp`, `bitmap.cpp` | 1 208 → most of it gone | Ruby-visible object pointers and disposal signals; the frames and the objects they point at are the host's |
| `host-render.cpp` | 236 | ABI forwarding: quad templates, `describe` → `drawQuad` |
| headers | ~1 300 | the classes Ruby sees |

Two things stay in C++ **by design**, not by omission:

1. **Each element's `draw()`** (`Viewport::composite` and the element bodies).
   Drawing means calling a virtual method of a C++ object, and the engine does
   it: `Scene::composite` asks the host for the plan and walks it, so a Rust
   frame never sits between a `throw` and its handler. Rust gives the plan
   (`scenePlan`: order, visibility, composition and, for a multi-element
   object, the part each entry draws) and the items (`describe`, and for the
   kinds whose frame the host gathers itself `ownItems`, `viewportItems`,
   `tilemapItems`, `tilemapVXItems` and `describeHosted`).
2. **Thread plumbing.** `Graphics` is the RGSS thread's API: request flags,
   the render lock, disposables and shutdown. It calls the host for every
   decision it used to make.

The scene tree itself is not C++ any more: since 2026-11-21 the member list,
the geometry, the registration and lifetime of the elements, and the frame's
plan are `susanoo-scene/src/{scene,element}.rs` (`docs/cpp-free.md`, *the scene
base*).

What that leaves in those files is arithmetic on ABI fields (`? 1 : 0` for a
flag, `width * height * 4`, the `+ 2` a window's controls element sits above
it) and pointer plumbing — no state machine, no timing, no geometry and no
pixel work. A window is not even a facade any more: its class, typed data and
methods are Rust's, and the host's record keeps its object, its two elements
(base and controls) and what it points at; the offscreen target of its base is
the object's (the host hands out the id and frees it).

#### Window, events and audio output — done

The host owns the window and the event loop: winit 0.30 with android-activity
0.6 (the `native-activity` backend). SDL2 is gone from the engine, from the
APK and from the build. `vendor/winit` is that winit with one Android patch:
a hat-axis D-pad (`AXIS_HAT_X`/`AXIS_HAT_Y`, which Android never turns into
keys) is re-emitted as the D-pad key events it stands for, and a pad's D-pad
key keeps a physical key a keyboard's arrow does not share, so the pad's first
press routes without an A button before it (`vendor/winit/SUSANOO.md`,
`docs/android.md`, *Game controller*).

- **The loop.** `crates/susanoo-app/src/window.rs` implements winit's
  `ApplicationHandler`, translates winit events into the toolkit-free
  `events.rs` `Event` enum (nothing outside `window.rs` knows which window
  system produced them) and into `MkxpzEvent` for the engine. Window calls
  must run on the loop's thread, so the engine's requests (`setTitle`,
  `setFullscreen`, `resizeWindow`, `showCursor`, `setTextInput`, …) are
  queued as `window::Op` and applied there, while the engine's own thread
  runs `event_loop.rs`: it pulls the events from the host's queue, dispatches
  them (keys, focus, the cursor, touches, the app's lifecycle, a close), keeps
  the engine's own request queue and the loop's state (fullscreen, the frame
  counter, the text field), and fills its own engine data
  (`MkxpzEngineEventData`): the configuration and the title a rename writes
  back come from `config_host.rs`, because no C++ runs the loop any more
  (`docs/cpp-free.md`, "The event loop"). The run's synchronisation state it
  halts and wakes — the `SyncPoint`, the flags and the two window-size
  messages — is this crate's as well (`sync_host.rs` behind `MkxpzHostSync`,
  `docs/cpp-free.md`, "The sync state"), and the start-up that creates it and
  runs the loop is `startup_host.rs` ("The start-up and the event thread,
  gone").
- **The ABI.** `MkxpzHostLoop` in `runtime/mkxp-z/src/susanoo-host.h`:
  `setTitle`, `setFullscreen`, `resizeWindow`, `repositionWindow`,
  `centerWindow`, `showCursor`, `setTextInput`, `screenKeyboardShown`,
  `drawableSize`, `displaySize`, `refreshRate`, `disableScreenSaver`,
  `messageBox`; `pollEvent` and `wake` left it on 2026-11-22, when the engine's
  dispatch loop became `event_loop.rs`'s and read the same queue directly. The
  old `mkxpz_set_host_window` entry went with SDL: the engine presents through
  `mkxpz_set_host_window_swap` (a `swap` callback, vsync and the drawable
  size), and an engine without the loop aborts.
- **Keys.** `Event::Key` carries a USB HID usage id (`window::scancode_of`),
  the numbering mkxp-z's key bindings are stored in; the on-screen pad writes
  the same numbers into the host's key state.
- **The soft keyboard.** `NativeActivity` has no editor, so `MainActivity`
  owns an invisible `EditText`: `setTextInput` raises it, and committed text
  comes back through the native `nativeText` callback as `Event::Text`.
- **The Android shell.** `MainActivity extends android.app.NativeActivity`,
  the manifest's `android.app.lib_name` is `susanoo`, and Rust's
  `android_main` (`crates/susanoo-app/src/lib.rs`) runs the loop on the
  activity's thread. The engine can run once per process, so a second
  `android_main` in a live process relaunches the app instead of starting the
  engine twice. The ~5.9k lines of SDL Java under
  `android/app/java/org/libsdl/app/` are deleted; the JNI helpers the app
  still needs (`relaunch`, `vibrate`, `set_keyboard`, `keep_screen_on`,
  `message`, `internal_storage`, storage access) are in
  `crates/susanoo-app/src/android.rs` and reach `MainActivity` through the
  app's class loader (`ndk_context` holds the Application context).
- **Audio output.** `cpal` 0.18 opens the device in `audio.rs`: AAudio on
  Android, ALSA/PipeWire on the desktop. The bundled SoundFont is read from
  the APK's assets through `AAssetManager`, not `SDL_RWFromFile`.
- **The engine's C++.** No SDL header or call is left: `util/datastream.h`
  (`DataStream`) stands where `SDL_RWops` was, `display/surface.h` (`Surface`)
  where `SDL_Surface` was, `eventthread.cpp` is rewritten on `MkxpzEvent`, and
  threads, mutexes and time come from `std` (the graphics render lock is a
  `std::recursive_mutex`, as `SDL_mutex` was recursive). The window icon and
  the dead SDL2 subproject wraps and patches are gone, the macOS SDL views
  (`macos/views`) and `assets/gamecontrollerdb.txt` are deleted, meson has no
  `sdl2` dependency or option, and the engine devshell needs no SDL2 package.
  The last names went too: `util/sdl-util.h` is `util/engine-util.h`,
  `Font::getSdlFont` is `Font::getFaceHandle`, and `Exception::SDLError` is
  `HostError`. The Ruby class that carries it keeps the name `SDLError`, so
  game scripts that rescue it still work.
- **Verified.** At the time the engine had no SDL dependency. The APK now
  packs two native libraries (`libruby.so`, `libsusanoo.so`) instead of the
  four the SDL era carried. 824 Rust tests, clippy `-D warnings`, fmt, `cargo deny`,
  `nix flake check`; 16 golden scenes at 0 differing pixels, XP 29/29, VX
  3/3; Infinite Fusion on the emulator is pixel-identical to the SDL-era
  screenshots in portrait and landscape, and survives rotation.

#### Phase B — window, events, input

8. ~~**winit + android-activity instead of SDL2.**~~ Done (see *Window,
   events and audio output — done*): the host owns the window and the event
   loop and the engine thread pulls events through the ABI. SDL's Java
   (`SDLActivity`, ~5.9k lines), `sdl.rs`, the engine's SDL headers and calls
   and the SDL dependency of the build are gone.
9. **Input**: partly done. `input.cpp` is a facade over `MkxpzHostInput` —
   the state machine, repeat timing, `dir4`/`dir8` and the key-binding file
   are `susanoo-input`'s — and the frame's key state is the host's (`keys`
   hook), but the frame's *sources* are not:
   - pad buttons, pad axes and the mouse are the host's (`devices.rs`,
     `MkxpzHostInput::devices`), and the pad has its source on Android:
     `pad_source.rs` routes a pad's key events to the engine's controller
     buttons and its motion events (winit has no pad API, so a pad's stick
     reaches the window as a "touch" whose coordinates are the stick's axes) to
     the engine's left stick, learns which devices are pads, dedups repeated
     edges, and is what the on-screen pad's hiding listens to. Its D-pad is
     either `KEYCODE_DPAD_*` from the pad or a hat axis that the winit patch
     turns into the same keys, and both route from the very first press. `window.rs`
     translates its events into `MKXPZ_EVENT_PAD_*`, and the activity's input
     device listener reports the hot-plug and the name. The desktop still has
     no source (no gilrs dependency): `docs/gamepad.md`, `docs/android.md`;
   - the clipboard is not ported: `Input.clipboard` and `Input.clipboard=`
     raise `RuntimeError`, because the ABI has nothing to answer with and a
     wrong answer would be worse than none.
   Text input is done: the engine's `MKXPZ_REQUEST_TEXTMODE` goes to the host's
   `setTextInput`, the committed text comes back as `Event::Text` and lands in
   the loop's buffer (`event_loop.rs`), which `Input.getText` reads through
   `EventThread::takeText`. Nothing of the device is C++'s.
10. ~~**Audio output**~~ Done through `cpal` 0.18 instead of
    `SDL_OpenAudioDevice` — not oboe: cpal gives AAudio on Android and
    ALSA/PipeWire on the desktop from one path, and the mixer runs in its
    output callback.

##### What is left in C

Nothing of the engine. The tracked C++ files are gone, and with them the
Meson build (`runtime/mkxp-z` no longer exists), the `susanoo-host*.h` C ABI,
the `dlopen` in `engine.rs` and every `host_*` table. What remains is:

| Piece | Where | Why it stays |
|---|---|---|
| CRuby 3.1 fork | `runtime/ruby-android`, `runtime/ruby-host` | the games are Ruby; `rb-sys`/`magnus` need its headers and library |
| Liberation Sans and WenQuanYi Micro Hei | `runtime/fonts` | the fallback faces, with their existing licence (`LICENSE.mkxp-z-with-https.txt`) |

`crates/susanoo-app/src/engine.rs` no longer loads a library: it installs the
Rust tables, enters the game folder and calls `startup_host::run`. The APK
originally packed `libsusanoo.so` and `libruby.so`; current builds embed Ruby
in the engine library.

#### Phase C — the rest of the core

14. ~~**Start-up, shared state and audio.**~~ Done: `susanoo-host-startup.h`
    (`startup_host.rs`) owns the argv working-directory rule, the ordered
    start-up step list, the ack wait and every message `main.cpp` printed;
    `susanoo-host-shared.h` (`shared_host.rs`) owns the per-frame
    TERMINATE/RESET decision and the preparation order (patches → the
    version's archive → `.` → RTPs → path cache → font sets); `MkxpzHostAudio`'s
    `call` entry (`audio.rs`) owns the `-127` all-tracks form, the track range
    check, the clamps, the SE routing and which file a logical name resolves
    to. `main.cpp` keeps `mkxpz_main`'s signature and the RGSS thread
    handshake; the VM and the script loading are the host's (`runVm`);
    `sharedstate.cpp` kept the object lifetimes and the Ruby calls
    (`terminate`/`reset` are longjmps) until 2026-11-22, when the run itself
    moved too: `shared_host.rs` owns the start (the file system, the font
    registry and the default `Font`, Input, Audio, Graphics, the clock) and the
    end, and `config_host.rs` owns the configuration (see *The shared state is
    gone* above). `sharedstate.cpp` and `sharedstate.h` are deleted. **Finished
    2026-11-22**: the start and the stop themselves moved too — `main.cpp`
    (with `mkxpz_main`, its plan and its two threads) and `eventthread.cpp`
    (with `RGSSThreadData` and `EventThread`) are deleted, and the host's
    start-up performs them (`docs/cpp-free.md`, "The start-up and the event
    thread, gone").


11. ~~**JSON5 in Rust.**~~ Done: `crates/susanoo-app/src/json_host.rs` parses,
    merges and writes JSON5 behind `MkxpzHostJson` (`susanoo-host-json.h`);
    `config.cpp` keeps its option list and `util/json-value.h` keeps its call
    shapes, `http-binding.cpp` and `binding-mri.cpp` convert to and from Ruby
    through the same handles. `json5pp.hpp` is deleted. Differential test
    against the old header: 4 487 of 4 517 documents identical, the 30
    differences all `\x`, `\v`, `\0` or `Infinity` (json5pp rejected them).
12. ~~**Paths and CSV in Rust.**~~ Done: `fs_host.rs` behind `MkxpzHostFs`
    (`filesystemImpl.cpp` forwards: file existence, working directory,
    lexical normalising, the executable's folder), and `csv_host.rs` behind
    `MkxpzHostCsv` for `System.parse_csv` (`util/csv-host.cpp` builds the Ruby
    arrays). `ghc/filesystem.hpp` and `rapidcsv.h` are deleted; 45 of 45
    differential CSV tables identical.
13. ~~**Signals in Rust.**~~ Done: `signals_host.rs` behind
    `MkxpzHostSignals` keeps the subscriptions, their order and the emission
    rules (connect and disconnect during an emission); `util/notifier.h`
    keeps the engine's side — the callbacks, and a connection that survives
    its signal. `sigslot` is deleted and its five signals
    (`Bitmap#modified`, `Table#modified`, `Color`/`Tone#valueChanged`,
    `Disposable#wasDisposed`, `SharedState#prepareDraw`) run through it.
    (Named `notifier.h`, not `signal.h`: `src/util` is on the include path,
    where `signal.h` shadowed the C library's own header on Android.)
14. ~~**`main.cpp`: startup, script loading, RGSS thread.**~~ Done 2026-11-22:
    the start-up and the stop are `startup_host.rs` (over `shared_host.rs`,
    `event_loop.rs`, `sync_host.rs` and the Rust VM), the script loading is
    `ruby_host.rs`/`susanoo-ruby`'s, and `main.cpp`, `eventthread.cpp`,
    `eventthread.h` and `susanoo-host-startup.h` are deleted. What binds Ruby —
    `Terminate`/`Reset`, the message box and the run's two handles — is
    `binding/ruby-bootstrap.cpp`'s (`docs/cpp-free.md`, "The start-up and the
    event thread, gone").
15. ~~**`binding/` to magnus.**~~ Done: the Ruby classes, the typed data, the
    allocators and the engine's own Ruby tables are Rust in
    `crates/susanoo-ruby` and `crates/susanoo-app/src/ruby_host.rs`. There is no
    `binding/` left.

#### Open issues to fix along the way

- Bitmap operations are one GPU submit each; batch them (thousands of
  `fill_rect`s crawl on software Vulkan).
- Desktop presenting (X11/Wayland surfaces) is compiled but untested at run
  time.
- Sprite patterns and the bicubic/Lanczos/xBRZ scalers are flagged, not
  drawn.
- Self-blit and the 64→150 nearest stretch tie column differ from GL by
  design (documented in `docs/renderer.md`).

### Prior art (reviewed 2026-11-15)

- **Bevy, Macroquad**: not used. RGSS scripts own the main loop
  (`Graphics.update`), which both engines invert; their scene models do not
  fit RGSS's z-order, viewports, blend modes and immediate bitmap pixel
  operations; Macroquad has no Vulkan; Bevy renders through the same wgpu we
  already use.
- **rmxp-player** (github.com/doranteseduardo/rmxp-player, MIT in Cargo.toml,
  no LICENSE file): RGSS1 only, no Android, raw rb-sys with global handle
  stores and a per-frame sync of every sprite from Ruby, and a software
  renderer (the `pixels` crate, CPU compositing). Not taken over. Its
  `docs/rgss-parity-tracker.md` is a useful checklist; the source of truth
  for behaviour stays mkxp-z's `binding/` and `display/`, which we have.
- **Luminol** (GPL-3.0): an editor; its wgpu tilemap renderer adds nothing
  over susanoo-render.
