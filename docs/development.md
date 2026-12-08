# Development

How Susanoo is built, laid out and tested. The project's rules for changing the
engine are in [rust-engine.md](rust-engine.md); how to contribute is in
[CONTRIBUTING.md](../CONTRIBUTING.md).

## Design decisions

| Area | Decision |
|---|---|
| Platform | **Android only**: one Kotlin Compose app, one launcher icon. Other platforms are unsupported |
| Engine | **Rust**, derived from mkxp-z (GPLv2+): the classes, the Ruby VM, the runner and the frame cycle; no C++ engine library |
| Ruby | **CRuby 3.1**, mkxp-z's fork, embedded and cross-built per ABI (`runtime/ruby-android`); every RGSS class is Rust (`crates/susanoo-ruby`) |
| Host UI | **Jetpack Compose** (`android/compose`): launcher, game overlay (start-up, pause, errors), on-screen controls, second screen |
| Engine boundary | **JNI** (`engine/kotlin` ↔ `crates/susanoo-app/src/engine_jni.rs`); the engine draws the game and nothing else |
| Rendering | `susanoo-render` on **wgpu**, Vulkan first and OpenGL ES when Vulkan cannot present to the app's `SurfaceView` (`docs/renderer.md`) |
| Look | pixel art: the game's own picture, fitted and letterboxed; the host's controls are Compose |
| Licence | **GPL-3.0-or-later** (unavoidable when linking mkxp-z) |
| Encrypted `runtime.dat` | **not reverse-engineered** — we build our own engine |

## How the engine was made

The engine was rewritten in Rust from mkxp-z in stages, and the Android-only
application was reduced to the Compose host around it. The reasoning and the
stages are in the [historical record](history.md#historical-record) and in
[cpp-free.md](cpp-free.md); the short version is:

- behaviour is the contract: games depend on exceptions, object identity, disposal,
  file lookup, saves, input timing and draw order, so a port must not change what a
  game can observe;
- the C++ was replaced behind temporary boundaries, one part at a time, and the
  boundary was removed once its last consumer had moved;
- Ruby exceptions never cross a Rust frame;
- the engine's library, not a shared object of the old engine, is what ships.

## Architecture

```
Kotlin host (android/compose, engine/kotlin)         launcher, game Activity, overlays,
   │                                                  on-screen controls, second screen
   │  EngineBridge  (JNI: engine/kotlin ↔ engine_jni.rs)
crates/susanoo-app      the engine: JNI session, start-up, event loop, frame cycle,
   │                    configuration, VFS, bitmap store, scene records, script runner,
   │                    Ruby VM, presenting into the native surface (main_surface.rs)
Ruby game scripts (MRI 3.1, mkxp-z's fork, runtime/ruby-android)
   ├─ crates/susanoo-ruby     Ruby classes written in Rust (magnus)
   ├─ susanoo-scene           RGSS objects: Table, Sprite, Plane, Window, Tilemaps, viewports
   ├─ susanoo-render          wgpu renderer (Vulkan, then OpenGL ES)
   ├─ susanoo-audio, susanoo-font, susanoo-input, susanoo-movie
   └─ susanoo-core (VFS, regions, settings, saves, Marshal forms), rgss, rmarshal
```

`susanoo-core` knows nothing about Android or JNI. Full rules and the current
state: [rust-engine.md](rust-engine.md). The renderer:
[renderer.md](renderer.md). The on-screen pad: [gamepad.md](gamepad.md).
Per-game shortcuts: [shortcuts.md](shortcuts.md). Milestones and the
states verified on which date: [milestones.md](milestones.md). The cache
design (startup indexing, asset reuse): [cache.md](cache.md).

## Repository layout

```
.
├── flake.nix              # flake-parts + devshell imports
├── rust-toolchain.toml    # pinned toolchain + Android targets
├── Cargo.toml             # workspace (the engine crates; no UI crate)
├── nix/devshells/         # devshell profiles
│   ├── rust.nix           # toolchain, cargo-nextest/deny, -sys crates
│   ├── android.nix        # NDK, SDK, JDK 21, Gradle, cargo-ndk, compose-build
│   ├── engine.nix         # the CRuby fork's build dependencies
│   ├── emulator.nix       # emulator + API 35 x86_64 image (developer tests)
│   ├── tools.nix          # git, jq, alejandra, deadnix
│   ├── default.nix        # aggregate (what `nix develop` loads)
│   └── ci.nix             # minimal subset for CI
├── crates/
│   ├── susanoo-core/      # UI-free logic, file system, bitmap regions, settings, saves
│   ├── susanoo-app/       # the engine's host: JNI session, start-up, frames, presenting
│   ├── susanoo-audio/     # the RGSS mixer
│   ├── susanoo-font/      # rasterising and SFNT tables for the engine
│   ├── susanoo-input/     # the RGSS Input module
│   ├── susanoo-movie/     # Ogg Theora and Vorbis
│   ├── susanoo-render/    # the renderer: quads on wgpu, Vulkan or GL
│   ├── susanoo-scene/     # RGSS objects behind the engine's facades
│   ├── susanoo-ruby/      # Ruby classes in Rust (magnus)
│   ├── rgss/              # RGSSAD / RGSS2A / RGSS3A reader and extractor
│   ├── rmarshal/          # Ruby Marshal 4.8 parser
│   └── susanoo-libretro/  # the libretro core (PokeDaisy's PC games; docs/libretro.md)
├── engine/
│   ├── kotlin/            # the game host: GameActivity (:engine), EngineBridge, overlays
│   └── test/              # the host's JVM tests (a fake engine; no device)
├── android/
│   ├── compose/           # the Gradle build of the one app: launcher, data, controls, display
│   ├── dev/               # test helpers (launch intent, install, harness)
│   └── emulator.sh        # project-local AVD (developer tests)
├── runtime/
│   ├── fonts/             # Liberation Sans and WenQuanYi Micro Hei
│   ├── ruby-android/      # mkxp-z's Ruby fork, cross-built per ABI
│   └── ruby-host/         # the same Ruby, for the host developer harness
├── tests/
│   ├── game/              # generated test games (RGSS1 and RGSS3)
│   ├── golden/            # reference frames every port must reproduce
│   ├── runner/            # script-runner dumps (headless, host)
│   ├── rbsurface/         # Ruby API surface dumps (headless, host)
│   ├── harness/           # unit checks of the Android test harness (stub adb)
│   ├── android-ui/        # the Compose launcher's UI acceptance (emulator)
│   ├── pad/ pause/ shortcuts/ speed/   # device and emulator scenarios
│   └── …
├── AGENTS.md              # instructions for coding agents
└── docs/                  # see the links above, and android.md, milestones.md
```

## Developer setup

Everything runs in the Nix devshells; nothing is installed imperatively. Pass
`--option builders ''` to `nix`.

```bash
nix develop .#rust      # engine and host crates, no Android SDK
nix develop .#android   # Android SDK, NDK, JDK 21, Gradle (Compose build)
nix develop .#engine    # the CRuby fork's build dependencies
nix develop             # default = everything
nix develop .#emulator  # emulator + API 35 x86_64 image (developer tests only)
nix develop .#tools     # formatting, git, diagnostics
nix develop .#ci        # minimal, for CI
```

With direnv: `direnv allow` (`.envrc` loads `default`).

| Command | Action |
|---|---|
| `rs-test` | `cargo nextest run --workspace` |
| `rs-test-gpu` | the GPU tests (sets `LD_LIBRARY_PATH` for the Vulkan loader) |
| `rs-lint` | `cargo clippy --workspace --all-targets -- -D warnings` |
| `rs-fmt` / `rs-fmt-check` | format / verify formatting |
| `rs-deny` | licence and advisory audit |
| `android-ndk-info` | NDK / SDK / JDK / cargo-ndk |
| `compose-build` / `compose-smoke` | build the Compose app / build, install and check it on the emulator |
| `android-devices` | `adb devices -l` |
| `fmt-all` | alejandra + cargo fmt + taplo |
| `check` | flake + formatting + clippy + tests |

The Gradle build of the app is `android/compose` (Gradle from the devshell, no
wrapper). Building, signing, installing and the device checks are in
**[android.md](android.md)**; this file does not repeat them.

## Running

**On a phone or an emulator:** install the app from its APK as described in
[android.md](android.md). Then open the **Susanoo** icon, grant
shared-storage access on the library screen (on Android 11 and later: "All files
access"; on 9 and 10: storage read), press **Scan** or add a folder, and pick a
game.

**Developer harness.** The engine can run one game on the host, with no window
and no display server. It is for checking the engine, not a product:

```bash
nix develop .#default --option builders '' -c ./runtime/ruby-host/build.sh all   # once
timeout 60 cargo run -p susanoo-app --example run_engine -- <game folder>
```

`crates/susanoo-app/examples/run_engine.rs` says what it does. `RUN_ENGINE_DEBUG=1`
starts the engine's own log. Set `XDG_DATA_HOME` to keep the path cache out of
`~/.local/share`. A game folder is never written to.

## Testing

What runs where, stated as the tree has it. Nothing in this section records a
result for the current tree; the dated records are in
[milestones.md](milestones.md).

| Layer | Where | How |
|---|---|---|
| Rust engine and crates | host | `rs-test`, `rs-lint`, `rs-fmt-check`, `rs-deny` (`AGENTS.md`) |
| Kotlin app and engine host | host (JVM), no device | `gradle :app:testDebugUnitTest` in `android/compose`; `engine/test` |
| Android test harness | host, stub `adb` | `tests/harness/check.sh` |
| Compose launcher UI | emulator | `tests/android-ui/` (developer acceptance; see its README) |
| Engine behaviour on a game | host (headless) | `tests/runner/`, `tests/rbsurface/` through `run_engine` |
| Reference frames | emulator | `tests/golden/check.sh` (see the renderer's notes on GL) |
| Pad, pause, shortcuts, speed | emulator | `tests/pad/`, `tests/pause/`, `tests/shortcuts/`, `tests/speed/` (each README) |

A phone is used only on the owner's explicit request. Emulator runs are developer
checks: they are not a claim about a device.

## Third-party data

Susanoo is GPL-3.0-or-later. Data files it ships keep their own licences; none
of them are linked into the code, they are aggregated with it.

| Data | Licence | Where |
|---|---|---|
| GeneralUser GS 2.0.3 SoundFont (`GeneralUser-GS.sf2`, 30.8 MiB) | GeneralUser GS License v2.0 — free to use in your software projects, redistribution allowed | `crates/susanoo-app/assets/soundfonts/LICENSE-GeneralUser-GS.txt`; embedded in Android `libsusanoo.so`; only the licence is an APK asset. The bank is never committed to git |
| Liberation Sans (OFL-1.1), WenQuanYi Micro Hei (Apache-2.0) | as their README says | `runtime/fonts/README.md` and `runtime/fonts/LICENSE.OFL-1.1.txt` |

The SoundFont comes from `nixpkgs` (`soundfont-generaluser-gs`) and reaches the
build through `SUSANOO_SOUNDFONT` in the devshells. Alternatives considered:
TimGM6mb (GPL-2-only, which cannot be combined with a GPL-3.0 application, and no
longer packaged in nixpkgs) and FluidR3_GM (MIT, but ~140 MB). GeneralUser GS is
the smallest General MIDI bank nixpkgs carries that is redistributable inside a GPL
application.

The Terminus font that the earlier egui interface shipped is no longer in the
tree with `susanoo-ui`; its licence note is in [history.md](history.md).

## Legal note

`flake.nix` sets `android_sdk.accept_license = true`, which means accepting
Google's Android SDK licence. If you do not accept it, remove that flag — the
`rust`, `tools` and `ci` profiles remain usable without Android.
