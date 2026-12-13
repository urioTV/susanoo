# Changelog

All notable changes to this project are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses
[Semantic Versioning](https://semver.org/); before 1.0 a minor version may break
anything.

## [Unreleased]

### Changed

- The libretro core (`libsusanoo_libretro.so`) runs games in the **native
  engine** — CRuby 3.1 and the Rust renderer in its own process — by default
  again: `RUNTIME=native`, the native thread, the frame gate, the data
  directory, the trusted preload and the companion channel as before. The WASI
  guest is now the optional, unsupported `RUNTIME=wasm` build, and it is the
  only one with `retro_serialize`/`retro_unserialize`; the native runtime
  reports `retro_serialize_size` 0. Fast-forward
  (`susanoo_libretro_fast`), the audio top-up
  (`susanoo_libretro_audio_more`), `retro_reset` and the picture's geometry work
  in both. `crates/susanoo-libretro/Cargo.toml` gains `native-runtime` (default)
  and keeps `wasm-runtime` optional.
- The engine settings writer is `susanoo::engine_config::EngineConfig`,
  reachable without the `wasm-host` feature, so both runtimes write the same
  file.
- The Android engine now embeds Ruby in `libsusanoo.so`. Host apps ship one
  engine library per ABI instead of packaging a separate `libruby.so`.
- The default GeneralUser GS SoundFont is embedded in the Android engine, so
  hosts also get MIDI playback without packaging a separate asset.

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

[0.1.1]: https://github.com/urioTV/susanoo/releases/tag/v0.1.1
[0.1.0]: https://github.com/urioTV/susanoo/releases/tag/v0.1.0
