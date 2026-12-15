<div align="center">

# Susanoo

**An open-source player for RPG Maker XP, VX and VX Ace games on Android.**

A Rust engine ported from [mkxp-z](https://github.com/mkxp-z/mkxp-z), a Jetpack
Compose front end built for gamepads, and first-class support for dual-screen
handhelds.

[![CI](https://github.com/urioTV/susanoo/actions/workflows/ci.yml/badge.svg)](https://github.com/urioTV/susanoo/actions/workflows/ci.yml)
[![Licence: GPL-3.0-or-later](https://img.shields.io/badge/licence-GPL--3.0--or--later-blue.svg)](LICENSE)
![Platform: Android 9+](https://img.shields.io/badge/platform-Android%209%2B-3ddc84.svg)
![Status: 0.2.1, pre-release](https://img.shields.io/badge/status-0.2.1%20pre--release-orange.svg)

<img src="docs/screenshots/library.png" alt="The library: a shelf of game cases with the focused game's cover blurred behind it" width="820">

</div>

## Screenshots

Captured on an AYN Thor (a dual-screen Android handheld) with Pokémon Infinite
Fusion.

| In game | Two screens |
|:---:|:---:|
| <img src="docs/screenshots/game.png" alt="Infinite Fusion running full screen" width="480"> | <img src="docs/screenshots/dual-screen.png" alt="The game on the top screen, the party on the bottom screen" width="360"> |

**The second screen.** The bottom screen holds the controls for the game: pause,
speed, keyboard, extra keys and the on-screen pad. For Pokémon Essentials games
it also shows the party, bag, Pokédex and trainer info, read from the running
game. The party icons are the game's own sprites, and they animate as they do in
the game:

<p align="center">
  <img src="docs/screenshots/panel-party.gif" alt="The PARTY page: six Pokémon with animated icons, levels and HP bars" width="520">
</p>

<p align="center">
  <img src="docs/screenshots/panel-pages.png" alt="The GAME, PARTY, BAG and INFO pages of the second screen" width="100%">
</p>

In a battle the bottom screen takes over the command menu (Fight, Bag, Pokémon,
Run) and the move list with types and PP. The game carries out the choice
itself, Mega Evolution included, and touching the top screen hands the turn
back.

## Features

- **RGSS1, RGSS2 and RGSS3** — RPG Maker XP, VX and VX Ace — on a Rust engine,
  with mkxp-z's Ruby 3.1 as the only C dependency.
- **Vulkan first, OpenGL ES as the fallback**, through wgpu; pixel-exact
  reference frames keep the drawing honest.
- **Audio and video**: OGG, MP3, WAV, MIDI (a General MIDI SoundFont is bundled),
  Ogg Theora movies, encrypted `.rgssad` / `.rgss2a` / `.rgss3a` archives.
- **A library built for a controller**: a shelf of game cases with covers,
  favourites, search and folder scanning. Every screen works with a pad.
- **On-screen gamepad** with an editor and presets, per-game keyboard shortcuts,
  fast-forward up to 5x, and a pause menu.
- **Dual-screen handhelds**: controls and game data on the second screen, and
  battles played from it.
- **Your files stay yours**: Susanoo never writes into a game's folder. Its
  settings, caches and companion data live in the app's own directory, and a
  game's saves are where the game puts them.

## Status

Susanoo **0.2** is the current public pre-release series: the engine
runs real games (Infinite Fusion is the reference game: title, loading a save,
the overworld and battles), but there is no store listing and no promise of
compatibility beyond what is tested. Known gaps:

- **Android only** (Android 9+, arm64-v8a and x86_64). There is no desktop app.
- The test games cover RGSS1 and RGSS3; RGSS2 (VX) runs on the same engine but
  has had less use.
- **One game per process**: leaving a game restarts the engine's process.
- The library needs shared-storage access ("All files access" on Android 11+) to
  scan game folders.
- A `Game.ini` in an encoding the detector cannot recognise can show a mangled
  title.
- The OpenGL ES fallback can differ from Vulkan in a few pixels of filtering.

## Getting started

**Download** the APK from the [latest release](https://github.com/urioTV/susanoo/releases/latest)
and open it on the device. To build the release sources yourself, use the
`release` branch (or check out a specific version tag). `main` is for ongoing
development.

```sh
git clone --branch release https://github.com/urioTV/susanoo.git && cd susanoo

# Host Ruby for the cross-build, then Ruby for Android (arm64 shown)
nix develop .#engine -c ./runtime/ruby-host/build.sh all
ABI=arm64-v8a nix develop .#default -c ./runtime/ruby-android/build.sh all

# the APK
ABIS=arm64-v8a nix develop .#default -c ./android/compose/build-apk.sh
adb install android/compose/out/susanoo-compose.apk
```

Everything runs in [Nix](https://nixos.org) devshells, so nothing else needs to
be installed. The `default` profile brings the Android SDK and NDK (several GB
on first use; it accepts Google's SDK licence). Signing, the emulator and
troubleshooting are in **[docs/android.md](docs/android.md)**.

On the device: open **Susanoo**, grant storage access, then press **Scan** or add
the folder that holds your games. A game is any folder with a `Game.ini` or a
`Game.exe` in it.

## How it works

```
Kotlin / Jetpack Compose     launcher, game activity, overlays, on-screen pad, second screen
        │  JNI
Rust engine (crates/)        event loop, frame cycle, file system, scene, renderer, audio
        │  magnus
Ruby 3.1 (mkxp-z's fork)     the game's own scripts, with every RGSS class written in Rust
```

The engine started as mkxp-z's C++ and was ported to Rust one subsystem at a
time, with the game-visible behaviour as the contract: exceptions, object
identity, draw order, input timing, file lookup. No C++ remains. The
second-screen data comes from a small script the engine installs next to the
game's own. It reads `$Trainer`, `$PokemonBag` and the game's sprites, and it
never changes them.

The port was AI-assisted: coding agents traced upstream behaviour, ported
subsystems and wrote tests under the maintainer's direction, and every result
was checked against the code, logs and test runs on real hardware.

## Documentation

| | |
|---|---|
| [docs/development.md](docs/development.md) | design decisions, repository layout, devshells, running, testing |
| [docs/rust-engine.md](docs/rust-engine.md) | the engine's state and the rules for changing it |
| [docs/android.md](docs/android.md) | packaging, signing, install, the emulator, troubleshooting |
| [docs/renderer.md](docs/renderer.md) | the wgpu renderer and its Vulkan / OpenGL ES backends |
| [docs/gamepad.md](docs/gamepad.md) · [docs/shortcuts.md](docs/shortcuts.md) | the on-screen pad and per-game shortcuts |
| [docs/milestones.md](docs/milestones.md) | what was verified, and when |
| [engine/PACKAGE.md](engine/PACKAGE.md) | the engine on its own (attached to every release), for apps that embed it |
| [libretro/PACKAGE.md](libretro/PACKAGE.md) | the libretro core (attached to every release), for RPG Maker hosts such as PokeDaisy |
| [docs/history.md](docs/history.md) | how the project got here |

## Contributing

Bug reports, test runs on real devices and pull requests are welcome. Start with
[CONTRIBUTING.md](CONTRIBUTING.md); report security problems privately as
described in [SECURITY.md](SECURITY.md). Changes are listed in
[CHANGELOG.md](CHANGELOG.md).

## Licence

Susanoo is free software under the **GNU General Public License, version 3 or
later** ([LICENSE](LICENSE)). It is derived from
[mkxp-z](https://github.com/mkxp-z/mkxp-z) (GPL-2.0-or-later) and embeds
mkxp-z's fork of CRuby. The bundled fonts and the GeneralUser GS SoundFont keep
their own licences; [NOTICE](NOTICE) lists every third-party component.

Susanoo ships no games and no game assets. RPG Maker is a trademark of its owners;
Pokémon and the screenshots' game content belong to their respective owners. This
project is not affiliated with either.
