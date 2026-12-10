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

## The game runs as a WASM module

`./crates/susanoo-libretro/build-android.sh` embeds the WASI engine
(`crates/susanoo-guest`) as a Wasmtime AOT module together with the Ruby
standard library. The build compiles the guest once, then precompiles the same
module for each Android ABI. The core steps it on the libretro caller's thread;
rendering (wgpu/Vulkan or GLES), RetroPad mapping, callbacks, audio output and
the companion mailbox remain native.

There is no other game runtime: `retro_load_game` boots the guest and refuses
the game when the core has no module (a build without
`SUSANOO_GUEST_AOT`/`SUSANOO_GUEST_STDLIB`). The core links **no native
CRuby**: no code in it reaches the native engine, so the linker drops CRuby and
the static archive's extension table with it, and the Ruby a game runs on is the
guest's — the same as a release APK (`docs/android.md`, *The native engine in a
release APK*). `build-android.sh` enforces both halves: the artifact must not
carry the CRuby extension marker, and it must embed this ABI's AOT module and
the Ruby standard library byte for byte.

The game is mounted read-only and the frontend's existing save directory is
mounted at `/save`. Regular saves use that directory.

### Save states

`retro_serialize_size` answers the exact size of the frame waiting to be saved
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
# target/release/libsusanoo_libretro.so
```

The host build needs the host Ruby of `runtime/ruby-host` (the desktop
harness's Ruby) once: `runtime/ruby-host/build.sh all`. It is a **build-time**
input for `susanoo-ruby` (rb-sys), not a linked runtime: the desktop library
carries no native CRuby either. A desktop core that should run a game needs the
WASI guest embedded, exactly as on Android — the AOT module for the host triple
and the Ruby archive from `crates/susanoo-guest/build-artifacts.sh
x86_64-unknown-linux-gnu`, passed as `SUSANOO_GUEST_AOT` and
`SUSANOO_GUEST_STDLIB`; without them `retro_load_game` refuses the game.

Android (the PokeDaisy artifact), both ABIs:

```sh
nix develop .#default --option builders '' -c ./crates/susanoo-libretro/build-android.sh
# android/out/libretro/x86_64/libsusanoo_libretro.so
# android/out/libretro/arm64-v8a/libsusanoo_libretro.so
```

`ABIS=x86_64` builds one ABI; `API` (default 28) and `PROFILE` (default
`release`) are the same knobs as `android/compose/build-apk.sh`. Ruby for the
target ABI, `runtime/ruby-android/install/<abi>`, is a **build-time** input
only: `susanoo-app` is one crate for both sides, so `susanoo-ruby` (rb-sys) is
compiled for the target, and no byte of it ships. The core needs no other
Susanoo library beside it. The script refuses an artifact that links the native
CRuby, that does not embed this ABI's WASI guest (the AOT module and the Ruby
archive, byte for byte), that does not export every entry point, that needs a
non-system shared library, or that lost the companion ABI (below).

Installing into PokeDaisy is PokeDaisy's build step, not this repository's: the
app loads the library from **its own** native library folder, so the file goes
to `app/src/main/jniLibs/<abi>/libsusanoo_libretro.so` in that tree (or into
the APK's `lib/<abi>/`). Its SONAME is `libsusanoo_libretro.so`.

The APK's `libsusanoo.so` is *not* a libretro core and is not meant to be
loaded as one: the two artifacts share the engine code, not a file.

## The contract with the frontend

`retro_game_info.path` is the game's `Game.ini` (a folder is accepted too); the
folder around it is the game. `need_fullpath` is true and `data` is ignored.

The core asks the frontend for:

| Command | Use |
|---|---|
| `GET_SYSTEM_DIRECTORY` | reported and logged; nothing is installed from it yet |
| `GET_SAVE_DIRECTORY` | **required**: the game's `System.data_directory` and the game's own saves live here, never in the game's folder |
| `SET_PIXEL_FORMAT` | software **XRGB8888** only; a frontend that refuses it fails the load |
| `GET_LOG_INTERFACE` | diagnostics (a frontend may drop `INFO`; warns and errors always matter) |
| `SET_GEOMETRY` | when the game changes its screen size (`Graphics.resize_screen`) |
| `SHUTDOWN` | once, when the game ends |

Hardware rendering (`SET_HW_RENDER`) is never requested, `retro_get_memory_data`
and `retro_get_memory_size` answer null/0, and `retro_cheat_set`/
`retro_cheat_reset` do nothing. `retro_reset` resets the game (F12's own path).
Save states are the guest's (see below): `retro_serialize_size` answers 0 while
no frame can be saved.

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
off at load (`graphics_host::set_frame_limit`), a slow game frame is a slow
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
- nothing is written into the game's folder. A game that opens a save by a
  *relative* path (`File.open("Save1.rxdata", "wb")`, the stock RPG Maker XP
  save screen) still writes into the game's folder, exactly as it does in
  Susanoo's Android app: the engine's working directory is the game's, and its
  file system mount is what makes the assets load. Games that use
  `System.data_directory` (all the Essentials-based ones) are covered.

Save states are the guest's memory (see *Save states* above); a frame that
cannot be saved reports `retro_serialize_size` 0 and PokeDaisy's host then never
takes one. the engine's own saves are the game's saves.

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
set). The path must be absolute — a relative one is refused with a warning and
the environment's root stands — and it **is** the data directory:

| What | Where |
|---|---|
| the path cache | `<dir>/cache/paths/<hash>.paths` |
| a game's save identity | `<dir>/saves/<game>-<id>/` |
| the settings file | `<dir>/settings.json` |
| run directories, when a host uses them | `<dir>/runs/...` |

The directory is made at load if it is missing. With neither the setter nor the
variable, the engine's environment default stands exactly as before (the
desktop harness's `$XDG_DATA_HOME/susanoo` or `~/.local/share/susanoo`), and the
Android application's JNI path keeps using its `Context`: this extension exists
for a core. Nothing is written into the game's folder either way.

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

## One game per process

CRuby runs once per process: `ruby_cleanup` is final and the engine's own
tables are made once (`engine::install`). `retro_load_game` therefore succeeds
once; a second game in the same process is refused with a logged reason, and a
frontend must start a new process for another game (PokeDaisy's PC game screen
already runs in its own process and ends with its game).

`retro_unload_game` asks the game to quit (the same quit event the Android
host sends), releases the frame sink, and **waits for the engine's thread to
finish** (up to 20 seconds) before returning, so the library is never unloaded
under a running Rust or Ruby frame. If the thread does not stop — a script
stuck in a loop that never reaches a frame — the core logs an error and leaves
the thread alone instead of freeing anything under it; the process must end.
(`startup_host` itself ends the process after ten seconds without the RGSS
thread's acknowledgement; a core cannot prevent that, and a frontend that wants
to survive it should run the core in its own process, as PokeDaisy does.)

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
- **MIDI is silent without a SoundFont.** The Android app ships a General MIDI
  bank in its assets; the core has no asset channel, so `Audio` MIDI playback
  is silent unless the environment provides `SUSANOO_SOUNDFONT`.
- **No cheats, memory maps, rewind, or hardware rendering.** Save states exist
  only in the WASM build: the guest's linear memory, the native bitmaps and the
  composed frame, refused while a non-preopened file is open and bound to a
  fingerprint of the build, the Ruby standard library, the engine configuration
  and every game file.
- **`av_info`'s `fps` is the start-up frame rate**; a game that changes it later
  is paced at the old rate by the frontend.
- **A stuck script can end the process** (the engine's own quit rule, above).
- **Frame rate of the picture is the frontend's**: a 40 fps game on a 60 Hz
  screen produces frames only when the frontend asks; PokeDaisy's host paces by
  `av_info`.
- **The Android artifact also carries the engine's JNI exports**
  (`Java_dev_susanoo_app_engine_EngineBridge_*`), because it is the same engine
  library: a core frontend never calls them. The application's own
  `libsusanoo.so` is untouched.

## Verification

```sh
# Everything but the two GPU tests, plus the unit tests:
nix develop .#rust --option builders '' -c cargo nextest run -p susanoo-libretro

# The real callbacks and a real game (an offscreen GPU adapter is needed):
nix develop .#rust --option builders '' -c \
  LD_LIBRARY_PATH=/run/opengl-driver/lib cargo nextest run -p susanoo-libretro \
  --run-ignored all

# The Android artifact (symbols, static Ruby, system-only DT_NEEDED):
nix develop .#default --option builders '' -c ./crates/susanoo-libretro/build-android.sh
```

`tests/lifecycle.rs` builds a tiny RGSS1 game (a `Game.ini`, a
`Data/Scripts.rxdata` written as Marshal + zlib, a WAV tone), runs it through
the exported entry points, and checks one picture per `retro_run` in the
game's own colour, the sound in the audio callback, the pad reaching the game
as Enter, the game's save in the frontend's directory, the game's folder left
untouched, the core's `SHUTDOWN`, the second-load refusal, and that
`retro_unload_game` joins the engine. `tests/preload.rs` checks the companion
seam end to end: the host names a preload file, and the game sees what it
defined.
