# The libretro core

Susanoo is also a **libretro core**: `libsusanoo_libretro.so` exports libretro
API version 1's `retro_*` entry points and runs an RPG Maker XP / VX / VX Ace
game behind a frontend. The frontend it exists for is **PokeDaisy's PC fan
games** on Android; nothing here changes the Android application, which keeps
using `libsusanoo.so` and its JNI session.

| Piece | Where |
|---|---|
| The core | `crates/susanoo-libretro` (`cdylib` + `rlib`), artifact `libsusanoo_libretro.so` |
| The engine it embeds | `susanoo-app` and the crates below it — the same engine as the APK, Ruby VM included |
| The host side | PokeDaisy's `app/src/main/cpp/pk_susanoo.c` (the libretro host) and `pk_susanoo_jni.c` (the GL thread); not in this repository |

An Android host must keep working exactly as before: this crate is a separate
`cdylib`, no JNI symbol or engine behaviour changed, and the APK's
`libsusanoo.so` is built by the same `android/compose/build-apk.sh`.

## Runtimes: the native engine by default, WASM optional

The core runs a game in **one** of two runtimes, chosen at build time.

**Native (the default, `RUNTIME=native`)** — the same engine the Android
application links: CRuby 3.1 and the Rust engine and renderer, in this
process, on the engine's own thread (`crates/susanoo-libretro/src/native_runtime.rs`).
`retro_load_game` starts that thread, asks the engine for a data root and a
preload before its start-up reads either, and waits for the engine's
`Graphics`; the frame sink hands every presented picture to the frontend. This
is the supported runtime and the one PokeDaisy loads: the artifact carries the
native CRuby statically (no `libruby.so` is needed beside it) and refuses a
game when that is missing (`build-android.sh` fails such a build).

**WASM (optional, unsupported, `RUNTIME=wasm`)** — the game as a WASI module
(`crates/susanoo-guest`) embedded as a Wasmtime AOT image together with the Ruby
standard library, booted per ABI. The core steps it on the libretro caller's
thread; rendering (wgpu/Vulkan or GLES), RetroPad mapping, callbacks, audio
output and the companion mailbox stay native. It is kept buildable for the
save-state path and the shared session layer, and it is **not** what a release
of this core ships.

Both are alternatives behind one `Core` and one small seam
(`Game::boot`, `step`, `mix`, `key`, `reset`, `fast`, `stop`, the settings
writer), so the lifecycle — the frame gate, the pacing, the save directory
rules, the shutdown and the join — is written once. Only the game's own
execution differs. A build with neither feature does not compile; a build with
both selects the WASM one (that is what `--all-features` does).

The WASM core links **no native CRuby**: no code in it reaches the native
engine, so the linker drops CRuby and the static archive's extension table with
it, and the Ruby a game runs on is the guest's. `build-android.sh` enforces
that, and requires the guest's AOT module and Ruby archive to be embedded byte
for byte.

The game is mounted read-only (`/game` in the guest); the frontend's save
directory is the game's `System.data_directory` and, for the guest, the
writable `/save` mount. Regular saves use that directory.

### Save states (WASM runtime only)

`retro_serialize_size` answers 0 in the native runtime: a CRuby heap is not a
memory image, so there is nothing to hand a frontend, and
`retro_unserialize` refuses everything. The host's equivalent for a native game
is the game's own save, asked for through the companion channel (`SAVE`, below).

In the WASM runtime, `retro_serialize_size` answers the exact size of the frame waiting to be saved
(0 when there is none) and both serializer calls carry an envelope of:

```
"SUSRET01" | audio owed (f64) | pad mask (u32) | SHA-256 of the rest (32 B)
           | zlib( "SUSWAS01" | identity (32 B) | clock (u64)
                    | memory length (u32) | next bitmap id | texture count
                    | CPU-bitmap count | screen | textures | CPU bitmaps
                    | linear memory )
```

- Only a suspended frame with an idle Asyncify state, the root stack pointer and
  no non-preopened WASI descriptor is saveable: a game holding a file open at its
  frame boundary reports size 0 rather than a state it could not restore.
- The identity is the build's AOT module, the bundled Ruby standard library, the
  engine configuration, the trusted preload's path and a digest of every file in
  the game's folder. A game folder with links or devices has no identity, so it
  has no states either.
- Loading boots a fresh guest from the same mounts and writes the memory, the
  bitmaps and the picture into it. A refused state (another build, a tampered
  blob, a game folder that changed) leaves the running game untouched.
- A state is as large as the game: the guest's linear memory holds its bitmaps
  and caches. The PokeDaisy fixture's is about 40 MB, a large Essentials game's
  (Infinite Fusion) about 760 MB, and the envelope is capped at 1 GiB.
- The monotonic clock keeps its epoch, so the restored game's timers continue.
- Not restored: the companion channel's snapshot and pending pick (cleared on
  load), audio positions beyond the owed frame count, and any descriptor a game
  held open (refused at save instead).

## Build

Host (desktop, for the tests and for a frontend on this machine):

```sh
nix develop .#rust --option builders '' -c cargo build -p susanoo-libretro --release
# target/release/libsusanoo_libretro.so: the native runtime, CRuby static
```

The host build needs the host Ruby of `runtime/ruby-host` (the desktop
harness's Ruby) once: `runtime/ruby-host/build.sh all`. It is a **build-time**
input for `susanoo-ruby` (rb-sys); the default build links the result into the
library, so a desktop core runs a game with no other file beside it. The
optional WASM build needs no linked Ruby: it embeds the WASI guest instead
(`cargo build -p susanoo-libretro --no-default-features --features
pokedaisy-companion,wasm-runtime` with `SUSANOO_GUEST_AOT` and
`SUSANOO_GUEST_STDLIB` from `crates/susanoo-guest/build-artifacts.sh
x86_64-unknown-linux-gnu`).

Android (the PokeDaisy artifact), both ABIs, native by default:

```sh
nix develop .#default --option builders '' -c ./crates/susanoo-libretro/build-android.sh
# android/out/libretro/x86_64/libsusanoo_libretro.so
# android/out/libretro/arm64-v8a/libsusanoo_libretro.so

# The optional, unsupported guest core:
RUNTIME=wasm ABIS=x86_64 ./crates/susanoo-libretro/build-android.sh
```

`ABIS=x86_64` builds one ABI; `API` (default 28) and `PROFILE` (default
`release`) are the same knobs as `android/compose/build-apk.sh`. `SYMBOLS_DIR=<dir>`
keeps an unstripped copy per ABI under `<dir>/<abi>/` before the packaged core is
stripped (`PROFILE=debug` never strips). Ruby for the
target ABI, `runtime/ruby-android/install/<abi>`, is needed to compile
`susanoo-ruby` for the target in both modes; `RUNTIME=native` also links it in,
and the script fails a native artifact that does not carry the native CRuby
extension marker, or a WASM one that does. The WASM mode additionally requires
this ABI's AOT module and the Ruby archive to be embedded byte for byte. Both
modes check the same artifact rules: every libretro entry point, the companion
ABI and the core's own extensions exported by name; system libraries only in
`DT_NEEDED` (no `libruby.so`, no `libc++_shared.so`); the expected SONAME. The
rb-sys invalidation (a rebuilt `libruby-static.a`) and the target `rbconfig`
wrapper are the same in both modes.

Release builds attach the core for host applications as
`susanoo-libretro-<version>-android.zip` (both ABIs, `include/susanoo_companion.h`,
`LICENSE`, `NOTICE` and `libretro/PACKAGE.md` rendered to `README.md`), with the
unstripped libraries in `susanoo-libretro-<version>-symbols.zip`. The Android
release workflow builds them beside the APK.

Installing into PokeDaisy is PokeDaisy's build step, not this repository's: the
app loads the library from **its own** native library folder, so the file goes
to `app/src/main/jniLibs/<abi>/libsusanoo_libretro.so` in that tree (or into
the APK's `lib/<abi>/`). Its SONAME is `libsusanoo_libretro.so`.

The APK's `libsusanoo.so` is *not* a libretro core and is not meant to be
loaded as one: the two artifacts share the engine code, not a file. A process
must load **one** Ruby-bearing library: a native core links CRuby statically, so
PokeDaisy loads `libsusanoo_libretro.so` alone (it does).

## The contract with the frontend

`retro_game_info.path` is the game's `Game.ini` (a folder is accepted too); the
folder around it is the game. `need_fullpath` is true and `data` is ignored.

The core asks the frontend for:

| Command | Use |
|---|---|
| `GET_SYSTEM_DIRECTORY` | reported and logged; nothing is installed from it yet |
| `GET_SAVE_DIRECTORY` | **required**: it must exist (the core makes it), and it may be neither the game's folder nor inside it; the game's `System.data_directory` and the game's own saves live here |
| `SET_PIXEL_FORMAT` | software **XRGB8888** only; a frontend that refuses it fails the load |
| `GET_LOG_INTERFACE` | diagnostics (a frontend may drop `INFO`; warns and errors always matter) |
| `SET_GEOMETRY` | when the game changes its screen size (`Graphics.resize_screen`) |
| `SHUTDOWN` | once, when the game ends |

Hardware rendering (`SET_HW_RENDER`) is never requested, `retro_get_memory_data`
and `retro_get_memory_size` answer null/0, and `retro_cheat_set`/
`retro_cheat_reset` do nothing. `retro_reset` resets the game (F12's own path).
Save states are the WASM runtime's only (see below): the native runtime answers
`retro_serialize_size` 0 and refuses every `retro_unserialize`.

## One frame per `retro_run`

The engine runs the game on its own thread, as it does on Android. Its frame
cycle hands every finished picture to a **frame sink**
(`susanoo-app/src/frame_sink.rs`) and waits; `retro_run`

1. polls the frontend's input and turns the RetroPad into the game's keys,
2. takes the picture the engine published (the sink is released for the next
   one), reads the size and `video`s it as XRGB8888 rows,
3. pulls one frame's worth of the engine's mix (48 kHz, int16 stereo) out of
   `retro_audio_sample_batch`,
4. and announces a size change or the end of the game, if there is one.

So **the frontend owns the pacing**: the engine's own frame clock is switched
off at load (`graphics_host::set_external_pacing(true)`), a slow game frame is a slow
`retro_run`, and a frontend that stops calling `retro_run` pauses the game
(the engine's thread is parked in the sink, holding no lock). A frontend that
calls `retro_run` faster than the game's frame rate runs the game faster only
as far as the game itself measures time; PokeDaisy paces at
`retro_get_system_av_info`'s `fps`.

`retro_get_system_av_info` answers the game's screen (`Graphics.width` ×
`Graphics.height`, 640×480 for RPG Maker XP), its frame rate (40 for RGSS1, 60
for RGSS2/3, from the engine's configuration) and 48000 Hz. These are read
after the engine's `Graphics` exists, i.e. after `retro_load_game` has waited
for it (up to 30 seconds; a longer start-up is not a failure, the first
`retro_run` then waits for the first picture). A game that changes its frame
rate later is not reflected in `av_info` (the host's pacing would need
`SET_SYSTEM_AV_INFO`); its picture size is.

The picture is read back from the frame the engine composed
(`render::capture_screen_rgba`) with the wgpu device the engine already uses
(Vulkan first, OpenGL ES when Vulkan cannot open a device). `SUSANOO_FRAME_TIMING=1`
(Android: `setprop debug.susanoo.frame_timing 1`) logs each readback's cost.

## Saves

The frontend's save directory owns everything the game writes:

- the game's `System.data_directory` (and the user's `mkxp.json`) is
  `<save dir>`, so the save systems that use it — Essentials v19 and newer,
  Reborn and Rejuvenation — write their normal saves there;
- the engine's host configuration the core needs (`susanooDataPath`, vsync off,
  the frame clock off, F12 reset on) is written once per load to
  `<save dir>/susanoo-libretro.json` and passed as `--mkxpz-config=`;
- by default the host's save directory is outside the game's folder. A game that opens a save by a
  *relative* path (`File.open("Save1.rxdata", "wb")`, the stock RPG Maker XP
  save screen) still writes into the game's folder, exactly as it does in
  Susanoo's Android app: the engine's working directory is the game's, and its
  file system mount is what makes the assets load. Games that use
  `System.data_directory` (all the Essentials-based ones) are covered.

The save directory is checked before the engine starts, and a relative one is
resolved against the **frontend's** working directory first (the engine changes
that directory to the game's folder, so an unresolved relative path would put
the game's saves and the settings file inside the game):

| The frontend's save directory | Native runtime | WASM runtime |
|---|---|---|
| exactly `<game>/susanoo/saves` | loaded as an explicit portable save location | refused |
| the game's folder or any other directory inside it | refused | refused |
| a **parent** of the game (e.g. the host's files root, with games under it) | **loaded**, with a warning: the engine's writes are pinned to the save directory and the data root, so the game stays untouched | refused: that directory is the guest's writable `/save` mount, so the guest could write the game's own files |
| anywhere else (the ordinary `…/save` beside the game) | loaded | loaded |

Save states are the guest's memory (see *Save states* above); the native runtime
reports `retro_serialize_size` 0, so PokeDaisy's host never takes one and asks
the game to save through the companion channel instead. The engine's own saves
are the game's saves.

## The engine's own data directory

The engine keeps its *own* files — the path cache, its run directories, a game's
save identity, the settings file — under a data root, separate from a game's
saves. On Android the application sets that root from its `Context` (`HOME` and
`XDG_DATA_HOME`, `host::prepare_android_storage_in`). A libretro core has no
`Context`; with no root the engine falls back to its working directory — which
on this path is the **game's folder**, where a real run wrote
`<game>/susanoo/cache/paths/<hash>.paths`. So the frontend names it, before
`retro_load_game`:

```c
/* Optional extension, not a libretro entry point: resolve it with dlsym. */
void susanoo_libretro_set_data_dir(const char *path); /* NULL or "" clears */
uint32_t susanoo_libretro_api_version(void);          /* 2 */
```

or, for a host that cannot resolve extra symbols,
`SUSANOO_LIBRETRO_DATA_DIR=<absolute path>` (the C setter wins when both are
set). The path must be absolute, in both ways in: a relative one is refused with
a warning (`set` and `configured` enforce it) and the fallback below stands. It
**is** the data directory:

| What | Where |
|---|---|
| the path cache | `<dir>/cache/paths/<hash>.paths` |
| a game's save identity | `<dir>/saves/<game>-<id>/` |
| the settings file | `<dir>/settings.json` |
| run directories, when a host uses them | `<dir>/runs/...` |

The host names the directory once; it stays named for every game that process
loads (a runtime that can boot again keeps it), and only a null
`susanoo_libretro_set_data_dir` forgets it. The directory is made at load if it
is missing. With neither the setter nor the variable, the load uses
`<save dir>/.susanoo` — the frontend's own directory, so
the engine's files are beside the game's saves and never beside the game. A
directory *inside* the game's folder is refused with a warning even when the
host named it, and the same fallback stands: nothing is written into a game.
The Android application's JNI path keeps using its `Context`; this extension
exists for a core.

## Input

The RetroPad becomes the PC keyboard these games were made for, one fixed key
per button (the layout a frontend's PC-game UI describes):

| bit | RetroPad | key | bit | RetroPad | key |
|----:|----------|-----|----:|----------|-----|
| 0 | B | Escape | 8 | A | Enter |
| 1 | Y | A | 9 | X | Left Shift |
| 2 | SELECT | — | 10 | L | Q |
| 3 | START | Left Alt | 11 | R | W |
| 4 | D-pad up | Up | 12 | L2 | Left Ctrl |
| 5 | D-pad down | Down | 13 | R2 | Right Shift |
| 6 | D-pad left | Left | 14 | L3 | S |
| 7 | D-pad right | Right | 15 | R3 | D |

The pad is read once per `retro_run` through `retro_input_poll` and
`retro_input_state` (`RETRO_DEVICE_JOYPAD`, and the bitmask when the frontend
supports it), and only the changes are posted to the engine as key events —
the same events the Android host's soft keyboard and controllers send. Enter is
RGSS `Input::C` (confirm), Escape is `Input::B` (the menu), Alt is the
Essentials/Reborn speed-up; a game that binds its own keys (page keys, the
debug menu) sees the rest.

## Fast forward, the sound top-up and the picture's geometry

Three host-driven controls sit beside the libretro ABI. A frontend resolves
them with `dlsym`, exactly as the preload and the data-directory setters:

```c
/* Optional extensions, not libretro entry points. */
int32_t  susanoo_libretro_fast(int32_t present_every);  /* 0 off, 0/-1/-2 */
int32_t  susanoo_libretro_audio_more(uint32_t frames);  /* frames sent, -1 */
uint32_t susanoo_libretro_api_version(void);            /* 2 */
```

- **`susanoo_libretro_fast(n)`** draws one engine step in `n` and runs the rest
  without a picture: the game's own loop, its input and its clock still run
  every step (`graphics_host::set_fast_forward`), so nothing inside the game is
  skipped and `Graphics.frame_count` moves `n` times per `retro_run`. `0` turns
  it off. Answers `0`, `-1` without a game, `-2` if the runtime refused. The
  sound keeps the frontend's pacing: one frame's worth is pulled per
  `retro_run`, so a fast-forwarded game's audio lags — that is what
  `susanoo_libretro_audio_more` is for (both runtimes behave the same way).
- **`susanoo_libretro_audio_more(n)`** mixes `n` stereo frames now and sends
  them through the batch callback, at most a quarter second at once. A
  frontend whose steps fell behind the clock tops the sound up to the time that
  passed instead of stuttering. Answers the frames sent, `0` without a batch
  callback, `-1` without a game.
- **Geometry** is the picture's size, not an export: a game that changes it
  (`Graphics.resize_screen`) makes the core announce the new size with
  `SET_GEOMETRY` before it draws the picture, and `retro_get_system_av_info`
  answers the size the game started with. A frontend that resizes its
  destination on `SET_GEOMETRY` shows a larger screen; a host that wants a game
  to grow asks the game through the companion channel (PokeDaisy's EXPAND is
  request `11`) and gets the geometry change for free.

## One game per process

CRuby runs once per process: `ruby_cleanup` is final and the engine's own
tables are made once (`engine::install`). `retro_load_game` therefore succeeds
once; a second game in the same process is refused with a logged reason, and a
frontend must start a new process for another game (PokeDaisy's PC game screen
already runs in its own process and ends with its game).

`retro_unload_game` releases the frame gate first (the engine's render thread is
parked in the sink until the frontend takes the picture, and a quit cannot reach
a loop that never gets its frame back), then asks the game to quit (the same
quit event the Android host sends), and **waits for the engine's thread to
finish** (up to 20 seconds) before returning, so the library is never unloaded
under a running Rust or Ruby frame. It is safe to call twice.

The 20 seconds are a backstop for a thread stuck **outside** the engine's own
quit handshake (in a driver call, say). A script stuck in a loop that never
reaches a frame never gets that far: `startup_host` waits ten seconds for the
RGSS thread's acknowledgement and then calls `std::process::abort()`
(`crates/susanoo-app/src/startup_host.rs`), so the process ends with
**SIGABRT** — a frontend's crash reporter will see an abort, not a clean
`retro_unload_game`. A core cannot prevent that, and the "leave the thread
running" branch above is not reached in that case. A frontend that must survive
a stuck game runs the core in its own process, as PokeDaisy does.

`retro_run` after the end answers nothing and repeats `SHUTDOWN` only once.

## The companion seam (PokeDaisy's app-owned preload)

The core can install **one trusted Ruby preload**, a file of the *application's*
(the companion's `SusanooCompanionChannel` user), before the game's own scripts
run. It is opt-in and never discovered in the game's folder.

**Name it before `retro_load_game`**, either way:

```c
/* Optional extension, not a libretro entry point: resolve it with dlsym. */
void susanoo_libretro_set_preload(const char *ruby_path); /* NULL or "" clears */
uint32_t susanoo_libretro_api_version(void);              /* 2 */
```

(`susanoo_libretro_api_version` is 2 since the data directory setter joined the
preload setter; a host may check it before calling either.)

or, for a host that cannot resolve extra symbols, with the environment variable
`SUSANOO_LIBRETRO_PRELOAD=<ruby_path>` (the C setter wins when both are set).

The path should be absolute: the core reads the file at `retro_load_game`,
before the engine changes the process's working directory. It must be a regular,
UTF-8 file of at most 1 MiB. A missing or unreadable file is a **warning**,
never a failed load.

The hook, exactly: `retro_load_game` → `preload::source()` → and, once the
feature below is on, `susanoo::companion::enable_pokedaisy_preload(source)`
(`crates/susanoo-libretro/src/lib.rs`, `opt_into_companion_channel`), before the
engine's thread is started. From there the engine's own `companion::install`
defines `SusanooCompanionChannel` and evaluates the preload **instead of** the
launcher's companion script (`crates/susanoo-app/src/companion.rs`).

That bridge is the Cargo feature `pokedaisy-companion`, on by default. It is
the seam to the companion branch (`agent/susanoo-companion`): the feature is
what calls `enable_pokedaisy_preload`, and `keep_companion_abi` references the
channel's five C functions so the linker keeps them exported from this
`cdylib` (see below).

**The companion read/submit/request ABI is exported from the same library** the
frontend loads as the core — verified with `llvm-nm -D --defined-only` on the
final `libsusanoo_libretro.so` (release and Android):

```text
susanoo_companion_protocol()
susanoo_companion_read(after_seq, buf, cap, out)
susanoo_companion_submit(pick)
susanoo_companion_request(request, arg, out_id)          /* save, heal or open the PC, the game's own way */
susanoo_companion_request_result(id, out_code)           /* the game's own code */
```

The last two are how a frontend asks the game to run one of its own routines —
save, heal the party, open its storage PC (`SUSANOO_COMPANION_REQUEST_*`) —
instead of save-stating the core (there is no `retro_serialize`), and how it reads
back the number the game answered with; `docs/companion-channel.md`, *Requests*,
has the codes and the preload side.

Their C header is `crates/susanoo-app/include/susanoo_companion.h`; the protocol
and the pick/refusal codes are documented in `docs/companion-channel.md`. The
core only references those symbols (never defines them), so there are no
duplicate exports.

## Limits

- **Android rendering is not verified here.** The core opens a wgpu device
  (Vulkan first; the OpenGL ES fallback needs an EGL context a libretro core in
  the app's process may or may not be able to make). All the evidence in this
  repository is from the host; device validation belongs to the owner.
- **MIDI plays from the bank baked into the library.** The engine embeds the
  General MIDI bank at build time on Android (`include_bytes!` of
  `SUSANOO_SOUNDFONT`, which the Nix devshell sets and
  `android/compose/build-apk.sh` packs for the APK), so an Android core's
  `Audio` MIDI works with nothing beside it — the variable is a **build-time**
  input, not a runtime one. A desktop build reads the bank from the path
  `SUSANOO_SOUNDFONT` names at run time (the devshell sets it too).
- **No cheats, memory maps, rewind, or hardware rendering.** Save states exist
  only in the optional WASM build: the guest's linear memory, the native bitmaps and the
  composed frame, refused while a non-preopened file is open and bound to a
  fingerprint of the build, the Ruby standard library, the engine configuration
  and every game file.
- **`av_info`'s `fps` is the start-up frame rate**; a game that changes it later
  is paced at the old rate by the frontend.
- **A stuck script can end the process** (the engine's own quit rule, above).
- **Frame rate of the picture is the frontend's**: a 40 fps game on a 60 Hz
  screen produces frames only when the frontend asks; PokeDaisy's host paces by
  `av_info`.
- **The native runtime's Ruby standard library is the build's.** The native
  engine's `$:` comes from the CRuby its build compiled in (a build-host path)
  and from the game's configured `rubyLoadpath`; a game that `require`s a
  standard-library `.rb` gets it in the guest and may not get it natively.
  Essentials games (Infinite Fusion included) do not do that.
- **Nothing is written into the game's folder**, but a game that opens a
  relative path itself (`File.open("Save1.rxdata", "wb")`, the stock RPG Maker
  XP save screen) still writes into its own folder — the engine's working
  directory is the game's, as on Android.
- **The Android artifact also carries the engine's JNI exports**
  (`Java_dev_susanoo_app_engine_EngineBridge_*`), because it is the same engine
  library: a core frontend never calls them. The application's own
  `libsusanoo.so` is untouched.

## Verification

```sh
# Everything but the GPU tests, plus the unit tests (the native runtime):
nix develop .#rust --option builders '' -c cargo nextest run -p susanoo-libretro

# The real callbacks and a real game, native CRuby and all (an offscreen GPU
# adapter is needed):
nix develop .#rust --option builders '' -c \
  LD_LIBRARY_PATH=/run/opengl-driver/lib cargo nextest run -p susanoo-libretro \
  --run-ignored all

# The optional WASM build: it still compiles and its save-state test still runs
# (with the guest bundle built first, `crates/susanoo-guest/build-artifacts.sh`).
nix develop .#rust --option builders '' -c bash -c '
  # the paths are absolute: build.rs resolves them against the crate's directory
  export SUSANOO_GUEST_AOT=$PWD/target/wasm-guest/out/aot/x86_64-unknown-linux-gnu/susanoo.cwasm
  export SUSANOO_GUEST_STDLIB=$PWD/target/wasm-guest/out/stdlib.tar.gz
  cargo nextest run -p susanoo-libretro --no-default-features \
    --features pokedaisy-companion,wasm-runtime --run-ignored all'

# The Android artifact (native CRuby present, symbols, system-only DT_NEEDED):
nix develop .#default --option builders '' -c ./crates/susanoo-libretro/build-android.sh

# The optional guest artifact (no native CRuby, the module embedded):
nix develop .#default --option builders '' -c bash -c \
  'RUNTIME=wasm ABIS=x86_64 ./crates/susanoo-libretro/build-android.sh'
```

`tests/lifecycle.rs` builds a tiny RGSS1 game (a `Game.ini`, a
`Data/Scripts.rxdata` written as Marshal + zlib, a WAV tone), runs it through
the exported entry points, and checks one picture per `retro_run` in the
game's own colour, the sound in the audio callback, the pad reaching the game
as Enter, the game's save in the frontend's directory, the path cache under the
host's data directory, the game's folder left untouched, the core's `SHUTDOWN`,
the second-load refusal, that the native runtime reports no save states, and
that `retro_unload_game` joins the engine. `tests/preload.rs` checks the
companion seam end to end: the host names a preload file, and the game sees what
it defined. `tests/native_runtime.rs` checks the host's controls: fast-forward
runs several game steps per presented picture, the audio top-up sends exactly
the frames asked for, `retro_reset` restarts the game's script without a second
load, and unload joins, repeats and refuses another game.
`tests/state.rs` is the WASM runtime's save-state suite and is compiled only in
that build. Every test drives one game and CRuby runs once per process, so they
are run by nextest (one process per test).
