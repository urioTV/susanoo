# Changelog

All notable changes to this project are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses
[Semantic Versioning](https://semver.org/); before 1.0 a minor version may break
anything.

## [0.2.1]

### Added

- Release builds also build the Android **libretro core** for both ABIs
  (arm64-v8a, x86_64; native runtime, CRuby linked statically) and attach it to
  the release: `susanoo-libretro-<version>-android.zip` (the libraries,
  `include/susanoo_companion.h`, `LICENSE`, `NOTICE` and `libretro/PACKAGE.md`
  as the README) and `susanoo-libretro-<version>-symbols.zip` (unstripped
  libraries for crash logs). Hosts such as PokeDaisy no longer have to build the
  core themselves to consume a Susanoo release.

### Fixed

- The WASI guest downloads pinned by the standalone APK's build retry transient
  network failures, and the zlib source comes from its GitHub release instead of
  zlib.net — a single failed download had failed the release build.

## [0.2.0]

### Added

- **A libretro core** (`libsusanoo_libretro.so`, arm64-v8a and x86_64;
  `docs/libretro.md`): Susanoo as an RPG Maker XP, VX and VX Ace core for host
  applications. The native runtime embeds CRuby 3.1 and the Rust engine
  statically, opens a game on its own thread, installs the frame sink before the
  engine starts, and takes the frontend's preload script
  (`susanoo_libretro_set_preload`) and data root
  (`susanoo_libretro_set_data_dir`). Fast-forward (`susanoo_libretro_fast`) and
  the audio top-up (`susanoo_libretro_audio_more`) are exported as well, and the
  picture's geometry is reported to the frontend. The WASI guest stays available
  as an optional, unsupported `RUNTIME=wasm` build — the only one with
  `retro_serialize`/`retro_unserialize`; the native runtime reports
  `retro_serialize_size` 0.
- **The companion channel** (`crates/susanoo-app/include/susanoo_companion.h`):
  a typed, versioned channel between a host application's Ruby preload and the
  engine. Snapshots are JSON with the menu incarnation they describe (battle,
  battler, menu and its token), read atomically by the host, and picks are
  typed (`action`, `fight`, `switch`, `back`) against the context the channel
  showed. Requests let the host ask the game to run its own routine — save,
  heal, open the PC, fly, flash, repel, bike, rod, wild encounters — through a
  bounded request queue (`susanoo_companion_request` /
  `susanoo_companion_request_result`), with the game's answer code: accepted,
  not now, unsupported, failed, or expired. Any code from 1 to 1023 is carried,
  so a host can add field actions without a new Susanoo release.
- **Stock RGSS saves follow the host's data directory**: with a data directory
  named by the host, the game's own saves are routed there (a dedicated
  `susanoo/saves` folder inside a game's folder is accepted as an explicit
  portable save home in the native runtime; every other folder inside a game is
  still refused).
- PokeDaisy fixture: a synthetic RGSS1 game under `tests/pokedaisy/` covering
  the field, menu, a battle driven by companion picks, save and reload, and the
  field actions, with an opt-in battle soak that counts resolved battles in the
  game's own log.

### Changed

- The libretro core (`libsusanoo_libretro.so`) runs games in the **native
  engine** — CRuby 3.1 and the Rust renderer in its own process — by default:
  `RUNTIME=native`, the native thread, the frame gate, the data directory, the
  trusted preload and the companion channel. The WASI guest is the optional,
  unsupported `RUNTIME=wasm` build. `crates/susanoo-libretro/Cargo.toml` gains
  `native-runtime` (default) and keeps `wasm-runtime` optional.
- The engine settings writer is `susanoo::engine_config::EngineConfig`,
  reachable without the `wasm-host` feature, so both runtimes write the same
  file.
- The Android engine now embeds Ruby in `libsusanoo.so`. Host apps ship one
  engine library per ABI instead of packaging a separate `libruby.so`.
- The default GeneralUser GS SoundFont is embedded in the Android engine, so
  hosts also get MIDI playback without packaging a separate asset.

### Fixed

- `Font#color=` and `Font#out_color=` no longer break the native font's colour
  lifetime: they copied the channels and replaced the Ruby object that owns the
  colour the font reads, so after a GC collection the font read freed memory
  and the process crashed (`SIGSEGV` in the garbage collector, seen in long
  PokeDaisy sessions). The setter now keeps the original object — the channels
  still apply — and a VM test pins it across a collection.
- The libretro core's save directory follows the runtime's real rules: a save
  directory that is the game's folder or inside it is refused in both runtimes,
  and one that is a *parent* of the game is refused only in the WASM runtime,
  where it is the guest's writable mount — the native runtime loads it with a
  warning (its writes are pinned to the save directory and the data root). A
  relative save directory is resolved against the frontend's working directory
  before the engine changes into the game, and a relative
  `SUSANOO_LIBRETRO_DATA_DIR` is refused with a warning as documented.
- A libretro boot that fails takes its frame sink, gate and engine data root
  with it (a left-over sink made the next start-up open an offscreen device),
  and `retro_unload_game` no longer releases the engine's data root while a
  thread that could not be stopped is still alive. The directory a frontend
  names with `susanoo_libretro_set_data_dir` survives an unload, so a second
  game in a `wasm-runtime` process keeps it.
- `System.data_directory` ends with the path separator games concatenate onto.
- The WASI guest (`RUNTIME=wasm`) no longer leaks a VM tag's jump buffer when an
  exception handler pops it: every `break`, `throw` or exception out of a block
  leaked about 24 KiB of guest heap (Infinite Fusion's map leaked about 250 KiB
  a frame, ending in out-of-memory errors or traps on the Thor). A regression
  probe grew 812 MB over 600 frames before the fix and 0 after it.
- The path cache never caches or trusts a listing without files, and the
  renderer opens its offscreen device before `Bitmap.max_size` is read.
- Large Essentials games that rescue inside a fiber and keep a deep stack run
  again.

## [0.1.1]

### Added

- Every release now carries the engine on its own, for apps that embed it:
  `susanoo-engine-<version>-android.zip` (the native libraries for arm64-v8a
  and x86_64, the SoundFont, the Kotlin JNI bridge and a README on wiring them
  in) and `susanoo-engine-<version>-symbols.zip` (the same libraries with their
  symbols, for crash logs). The interface is not stable before 1.0.

### Changed

- A plain version tag is published as a full release; only a tag with a suffix
  (such as `v0.2.0-beta.1`) is a pre-release.

## [0.1.0] — first public release

The first public state of the tree. Development before it happened in a private
repository; that history is not published (see `docs/history.md`).

### Engine

- RPG Maker XP, VX and VX Ace (RGSS1/2/3) on a Rust engine ported from
  [mkxp-z](https://github.com/mkxp-z/mkxp-z), with mkxp-z's CRuby 3.1 fork as
  the only C dependency. No C++ remains.
- Renderer on wgpu: Vulkan first, OpenGL ES as the fallback.
- Audio (OGG, MP3, WAV, MIDI through a bundled General MIDI SoundFont), movies
  (Ogg Theora/Vorbis), fonts, encrypted archives (RGSSAD/RGSS2A/RGSS3A).
- Pixel-exact reference frames for the drawing primitives (`tests/golden`).

### Android application

- One APK (arm64-v8a, x86_64; Android 9+): a Jetpack Compose launcher and the
  engine in its own process.
- Console-style library shelf with covers, favourites, folder scanning, and full
  gamepad navigation.
- On-screen gamepad with an editor and thirteen presets, keyboard shortcuts,
  fast-forward (1x–5x), pause menu.
- Second-screen support for dual-screen handhelds: game controls on the bottom
  screen, and for Pokémon Essentials games a companion view of the party (with
  the game's own icons), bag, Pokédex and map, and battle commands played from
  the bottom screen.

### Known limitations

- Android only; there is no desktop application.
- See *Status* in `README.md`.

[0.2.1]: https://github.com/urioTV/susanoo/releases/tag/v0.2.1
[0.2.0]: https://github.com/urioTV/susanoo/releases/tag/v0.2.0
[0.1.1]: https://github.com/urioTV/susanoo/releases/tag/v0.1.1
[0.1.0]: https://github.com/urioTV/susanoo/releases/tag/v0.1.0
