# Susanoo libretro core @VERSION@ for Android

The RPG Maker XP / VX / VX Ace engine from
[Susanoo](https://github.com/urioTV/susanoo) as a libretro core for Android host
applications, built for both ABIs. These are the same libraries the Susanoo
@VERSION@ release builds from the pinned sources.

**This is not a stable API yet.** The libretro entry points and the companion
channel below follow the rules in `docs/libretro.md` of the source tree at the
tag `v@VERSION@`; the exact symbols and extension names can change between
releases until 1.0. If you are integrating, please open an issue so the interface
can grow around a real use.

## Contents

| Path | What |
|---|---|
| `jniLibs/<abi>/libsusanoo_libretro.so` | the core: libretro API version 1, the native engine (CRuby 3.1 linked statically), the companion channel and the Susanoo extensions |
| `include/susanoo_companion.h` | the C header of the companion channel (`susanoo_companion_*`: protocol, snapshot reads, picks and requests) |
| `LICENSE`, `NOTICE` | GPL-3.0-or-later, and the third-party components |

ABIs: `arm64-v8a` (devices) and `x86_64` (emulators, Chromebooks). Android 9
(API 28) or later. The native core links no shared Ruby, C++ runtime or SoundFont
library, so the single library per ABI is all that ships beside the host's own
code.

## Wiring it into an app

1. Copy `jniLibs/` into your module's `src/main/jniLibs/` (or the APK's `lib/`).
2. Load the library and drive it through the standard libretro API
   (`retro_set_environment`, `retro_init`, `retro_load_game` with the game's
   `Game.ini` as `retro_game_info.path`, `retro_run`, `retro_unload_game`,
   `retro_deinit`). The environment must supply a writable save directory
   (`GET_SAVE_DIRECTORY`) outside the game's folder and accept XRGB8888 software
   frames; hardware rendering is refused.
3. Optionally install a trusted preload before `retro_load_game`
   (`susanoo_libretro_set_preload`), name the engine's data root
   (`susanoo_libretro_set_data_dir`), and use the pacing extensions
   (`susanoo_libretro_fast`, `susanoo_libretro_audio_more`).
4. Read what a game publishes through `susanoo_companion_read` /
   `susanoo_companion_submit` / `susanoo_companion_request`. The companion needs
   the host's preload script on the game's side; without one the core still runs
   the game and the companion functions answer "no companion".

`docs/libretro.md` at `v@VERSION@` is the full contract, including the save
directory rules, the frame cycle and the companion channel.

## Crash reports

`susanoo-libretro-@VERSION@-symbols.zip` (attached to the same release) holds
the same libraries with their symbols. Resolve an address from a crash log with:

```sh
llvm-addr2line -f -C -e arm64-v8a/libsusanoo_libretro.so 0x<offset>
```

## Licence

Susanoo is free software under the GNU General Public License, version 3 or
later. An application that links this core is a combined work and must be
distributed under the GPL as well. See `LICENSE` and `NOTICE`.
