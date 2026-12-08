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

## Build

Host (desktop, for the tests and for a frontend on this machine):

```sh
nix develop .#rust --option builders '' -c cargo build -p susanoo-libretro --release
# target/release/libsusanoo_libretro.so
```

The host artifact links the host Ruby of `runtime/ruby-host` (the desktop
harness's Ruby), so it needs that build once: `runtime/ruby-host/build.sh all`.

Android (the PokeDaisy artifact), both ABIs:

```sh
nix develop .#default --option builders '' -c ./crates/susanoo-libretro/build-android.sh
# android/out/libretro/x86_64/libsusanoo_libretro.so
# android/out/libretro/arm64-v8a/libsusanoo_libretro.so
```

`ABIS=x86_64` builds one ABI; `API` (default 28) and `PROFILE` (default
`release`) are the same knobs as `android/compose/build-apk.sh`. Ruby for the
target ABI is `runtime/ruby-android/install/<abi>` and is linked **statically**
(as in the APK), so the core needs no other Susanoo library beside it. The
script refuses an artifact that does not export every entry point, that needs a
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

Hardware rendering (`SET_HW_RENDER`) is never requested,
`retro_get_memory_data`/`retro_get_memory_size` answer null/0, and
`retro_cheat_set`/`retro_cheat_reset` do nothing. `retro_reset` resets the game
(F12's own path). Save states are real: `retro_serialize_size` answers the
container's capacity while a game runs, and `retro_serialize`/`retro_unserialize`
take and restore the game's Ruby-level state (see "Save states" below).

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

The game's own saves are the game's saves. A **save state** is a different
thing — the running game's Ruby-level state, taken between frames — and it has
its own section below.

## Save states

A state is the **game's Ruby-level state**, not the engine's process memory: the
running game's `$game_*` globals and the known Essentials ones (`$PokemonGlobal`,
`$PokemonBag`, `$PokemonStorage`, `$PokemonSystem`, `$PokemonMap`,
`$PokemonTemp`, `$player`/`$Trainer`, `$bag`, `$stats`), Marshal'd as one payload
(the objects the globals share stay shared) and put back into the same VM. That
is the level the games' own save systems use — Essentials v19 and newer Marshal
the same globals — so a state reads back the way the game's own save does. The
engine's picture, mixer and GPU resources are not part of it: they are rebuilt
from those globals at the next frame.

| Piece | Where |
|---|---|
| The container: magic, format, game fingerprint, payload length, 64-byte header | `crates/susanoo-libretro/src/state.rs` |
| The state's Ruby: what is captured, when it is safe, the scene rebuild | `crates/susanoo-app/src/quicksave.rb` |
| The transport between the frontend's thread and the game's | `crates/susanoo-app/src/quicksave.rs` |
| Tests | `state.rs`'s unit tests; `tests/states.rs` (a real game, `#[ignore]`); `crates/susanoo-app/tests/quicksave_vm.rs` (a real VM) |

### The calls

- **`retro_serialize_size`** answers **16 MiB** (`state::CAPACITY`) once a game
  is loaded, 0 before it. It is one number for the whole session, as libretro
  requires: a state is written into that buffer with its header and the rest is
  zeroed, and a state larger than 16 MiB − 64 bytes is refused, never truncated.
  A frontend may write the whole buffer to a file — PokeDaisy does
  (`pk_susanoo.c`'s `susanoo_state_save`) — and an old or foreign state is
  refused by its header, not by the file's size.
- **`retro_serialize(data, size)`** takes a state and answers `true`, or `false`
  with the reason logged. Call it **on the thread that calls `retro_run`** (the
  frontend's GL thread), between two frames: another thread is refused with an
  error. It costs one game frame of latency, not a frame: the frame the engine
  was waiting on is taken into the core and the next `retro_run` shows it, so
  nothing is dropped and the engine keeps its one-frame-per-`retro_run` pacing.
- **`retro_unserialize(data, size)`** puts one back and answers `true` or
  `false`. The container is validated (`SUSQSTAT`, format 1, this game's
  fingerprint, a whole payload) **before** the game is touched.

The state is taken and applied by the game's own thread at its next
`Graphics.update`, never by the calling thread: Ruby may raise at any point, and
a Ruby exception is a `longjmp` that must not cross a Rust frame
(`docs/rust-engine.md`, rules 1 and 2). The call waits up to 10 s
(`STATE_TIMEOUT`) for that frame.

### When a state is refused

Both calls answer `false`, log a `WARN` line, and change nothing (for a load:
nothing has been assigned) when:

- the game is **not on the field**: a battle, a message window, a menu, a
  running event (a cut scene, a warp) or a transition. The game's own thread
  decides this (`quicksave.rb`'s `field_free?`, from what the stock engines
  have) and it is checked at the frame the state is applied in;
- the game has no RGSS state at all (`$game_map`, `$game_player`, `$game_party`
  or `$game_system` is not set): there is nothing to resume;
- the capture fails (Marshal raised), or a state cannot be read back
  (Marshal.load raised, another payload version, a required global missing);
- the container does not match: another game's fingerprint, another format,
  unknown flags, a truncated or oversized state;
- the game does not reach a frame boundary in 10 s: a script stuck in Ruby, or
  one that never calls `Graphics.update`, is refused rather than hung on;
- the caller's buffer is too small for the state, or the call comes from
  another thread than the one that runs the game.

Libretro's serializer is a `bool`, so the reason is the log line. The engine's
codes (`crates/susanoo-app/src/quicksave.rs`) are:

| code | meaning |
|---:|---|
| 10 | not on the field (a battle, a message, a menu, an event, a transition) |
| 11 | no RGSS state to save (a required `$game_*` global is not set) |
| 12 | the capture failed (Marshal raised) |
| 13 | the state could not be read or applied |
| 14 | no game, or the quick save is not installed |
| 15 | a request is already pending (one at a time) |
| 16 | the game did not reach a frame boundary in time |
| 17 | the state is larger than the container allows |

### The game's fingerprint

The header carries a SHA-256 over the engine version, the game's canonical
folder, `Game.ini` and every script pack the engines have (`Data/Scripts.rxdata`,
`.rvdata`, `.rvdata2`), hashed once at load. A state of another game — another
folder, another `Game.ini`, other scripts, another engine version — is refused
before the game sees a byte. Two copies of one game in two folders are two
games.

### A global that cannot be marshalled

A `$game_*` global holding a graphics object, a Proc or anything else Marshal
refuses is left out of the state and named in the take's log line
(`left out: $game_cache`). That global keeps the running game's value when a
state is loaded, which is right for a cache and wrong for nothing else. A
*required* global that cannot be marshalled refuses the whole take.

### The scene a load rebuilds

The stock engines' scenes leave as soon as `$scene` names another object, so a
load assigns the globals and then `$scene = Scene_Map.new` at the frame
boundary: the new `Scene_Map` builds its sprites from the restored `$game_map`,
`$game_player` and `$game_party`, with the events where the state left them.
`$game_map.setup` is deliberately **not** called — it would reload the map data
and lose the event state that was just restored.

### Game-side hooks (`SusanooQuickSaveGame`)

A game whose scene, field policy or state needs more brings its own, from its
app-owned preload (before the game's scripts). Every method is optional and
replaces one default:

```ruby
# In the preload, e.g. PokeDaisy's pokedaisy_companion.rb.
module SusanooQuickSaveGame
  module_function

  # May a state be taken (and restored) now? The default: `$scene` is a
  # Scene_Map, no battle, no message, no menu, no transition and no running event.
  def field_free?
    # The preload's own "field is free" guard (the one its snapshot's "field"
    # key carries) is the right answer here.
    $game_temp && !$game_temp.message_window_showing
  end

  # Globals of this game that are state but do not start with `$game_`.
  # (`$game_*` globals and the known Essentials ones are always taken.)
  def extra_globals
    ["$PokemonSystem"]
  end

  # How the map comes back. The default is `$scene = Scene_Map.new`.
  def rebuild
    $scene = Scene_Map.new
    $game_map.need_refresh = true if $game_map.respond_to?(:need_refresh=)
  end
end
```

A preload that defines none of them gets the stock behaviour. **Not verified in
a real Essentials game**: the scene rebuild is the one part every game can need
differently, and a game that shows a black or half-built map after a load is the
case this hook exists for.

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
channel's three C functions so the linker keeps them exported from this
`cdylib` (see below).

**The companion read/submit ABI is exported from the same library** the
frontend loads as the core — verified with `llvm-nm -D --defined-only` on the
final `libsusanoo_libretro.so` (release and Android):

```text
susanoo_companion_protocol()
susanoo_companion_read(after_seq, buf, cap, out)
susanoo_companion_submit(pick)
```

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
- **Save states are the game's Ruby state, not a process snapshot.** A game
  whose globals cannot be marshalled, or that is played mostly inside a menu, is
  refused rather than half-saved (see "Save states"). Loads are only offered on
  the field. Neither has been run in a real Essentials game yet.
- **No cheats, memory maps, rewind, or hardware rendering.**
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

`tests/states.rs` builds a game whose state is its own `$game_*` globals, takes
a state with `retro_serialize`, lets the game move on, restores it with
`retro_unserialize`, and checks the saved globals are back, that a state of
another game (a flipped fingerprint), another format, a truncated one and one
taken while a message window is up are refused, and that the game's folder is
still untouched. It needs the same offscreen GPU adapter as `lifecycle.rs`, so
it runs with `--run-ignored all`.

`tests/lifecycle.rs` builds a tiny RGSS1 game (a `Game.ini`, a
`Data/Scripts.rxdata` written as Marshal + zlib, a WAV tone), runs it through
the exported entry points, and checks one picture per `retro_run` in the
game's own colour, the sound in the audio callback, the pad reaching the game
as Enter, the game's save in the frontend's directory, the game's folder left
untouched, the core's `SHUTDOWN`, the second-load refusal, and that
`retro_unload_game` joins the engine. `tests/preload.rs` checks the companion
seam end to end: the host names a preload file, and the game sees what it
defined.
