# AGENTS.md — instructions for coding agents

Susanoo is an open-source player for RPG Maker XP / VX / VX Ace games
(Rust, egui, wgpu), for Android and the desktop. The mkxp-z engine and its
Ruby VM are Rust in this tree; the only external dependency in C is mkxp-z's
Ruby 3.1 fork. Read this file first, then `README.md` and
**`docs/rust-engine.md`** (the current state and the architecture rules).

## Ground rules

- **Everything in the repository is written in English**: code, comments, docs,
  commit messages, log lines, UI text.
- **Never test on a physical phone** unless that very message explicitly asks
  for it. All testing happens on the
  emulator `emulator-5554`. Scripts pass `-s emulator-5554` / `SERIAL`.
- Do not run Xvfb or open desktop windows in the user's session to test; the
  emulator is the test device.
- **One user-facing application**: one APK and launcher icon. Internal helper
  processes are fine; separate launcher/engine apps are not.
- **Never write into a game folder.** Settings, saves and caches live in
  Susanoo's data directory.
- Licence: GPL-3.0-or-later. Only upstream `mkxp-z/mkxp-z` code may be used —
  no code from Android mkxp-z forks, and no assets or data from closed players.
- **Prefer ready-made libraries** over hand-written code (the user's standing
  rule). Check licences against `deny.toml`.
- Keep the tree clean and pushed: small commits, each one verified.

## Environment (NixOS)

- Everything runs in Nix devshells; nothing is installed imperatively. Always
  pass `--option builders ''` to `nix`.
  - `nix develop .#rust` — Rust gates (fast).
  - `nix develop .#default` — Rust + Android SDK/NDK + Ruby tools, adb.
  - `nix develop .#emulator` — the AVD (`android/emulator.sh start|stop`).
- Plain `cargo` outside nix lacks fmt/clippy/a C compiler — use the devshell.
- The flake sees only files tracked by git: `git add` (or `git add -N`) new
  files before evaluating or building.
- Run long jobs (Ruby build, APK, emulator runs) with generous timeouts;
  they take minutes.
- On NixOS the Vulkan loader is in `/run/opengl-driver/lib`; GPU tests run
  with `rs-test-gpu` (it sets `LD_LIBRARY_PATH`).
- `crates/susanoo-ruby` needs mkxp-z's Ruby: `runtime/ruby-host/build.sh all`
  once (Android: `runtime/ruby-android/build.sh all`). The `rust` devshell
  sets `RUBY`, `LIBCLANG_PATH`, `BINDGEN_EXTRA_CLANG_ARGS_x86_64_unknown_linux_gnu` and
  `LD_LIBRARY_PATH` for it; `android/compose/build-apk.sh` points `RUBY` at
  the target's `rbconfig.rb` and passes that rbconfig's `RBCONFIG_target_os`.
- wgpu must stay on **major 30** (`egui-wgpu` 0.37 depends on `wgpu ^30`), with
  both the `vulkan` and the `gles` feature: the renderer opens Vulkan first and
  OpenGL ES when Vulkan cannot give it a device or a surface for the window
  (`docs/renderer.md`, *Backends*).

## Build, test, run

```sh
# Rust gates (must be green before every commit)
nix develop .#rust --option builders '' -c bash -c '
  cargo fmt --all --check &&
  cargo clippy --workspace --all-targets -- -D warnings &&
  cargo nextest run --workspace &&
  cargo deny check'

# Ruby for the desktop (once; Android: runtime/ruby-android/build.sh all)
nix develop .#default --option builders '' -c ./runtime/ruby-host/build.sh all

# Emulator
nix develop .#emulator --option builders '' -c ./android/emulator.sh start   # background it
nix develop .#emulator --option builders '' -c ./android/emulator.sh stop

# Ruby (x86_64) + debuggable APK + install on the emulator
android/dev/install.sh

# Test games, then the golden check (all scenes must print 0)
tests/game/make.sh /tmp/SusanooTest && tests/game/make-vx.sh /tmp/SusanooTestVX
nix develop .#default --option builders '' -c bash -c '
  adb -s emulator-5554 push /tmp/SusanooTest /tmp/SusanooTestVX /sdcard/Games/'
nix develop .#default --option builders '' -c tests/golden/check.sh
```

A newly pushed game folder appears in the library only after **Scan**. Tests
do not need the library: `android/dev/launch.sh <game-dir> <seconds>` starts one
game by its device path through the debug launch intent
(`android/dev/harness.sh`), and every Android suite uses the same helper, so no
test taps the launcher to start a game.

## Architecture rules (summary of docs/rust-engine.md)

1. **Only the Ruby-owned boundary calls Ruby.** The classes and the engine's
   own Ruby tables are Rust (`magnus`); a Ruby exception is a `longjmp`, so it
   is raised inside a `magnus` call and never crosses a Rust frame. A game that
   must stop is a `SystemExit`/`Reset` **value** in a `MkxpzRubyFailure`, not a
   C++ `throw` (`crates/susanoo-app/src/ruby_host.rs`,
   `crates/susanoo-app/src/graphics_engine.rs`).
2. **Every `extern "C"` entry point in Rust is panic-safe** (`catch_unwind`;
   abort or return an error value). Never unwind into CRuby.
3. **There is no C++ boundary left.** The engine classes, the scene records
   and the host state are Rust; `crates/susanoo-app/src/engine.rs`'s
   `install` hands the tables `susanoo-ruby` needs directly. Packet structs
   (`HostBitmap`, `HostGraphics`, `HostFonts`, ...) still use `#[repr(C)]`
   because they cross Rust function pointers; their field order is pinned by
   `crates/susanoo-app/tests/render_abi.rs`. Append, never reorder.
4. **Display classes are records.** A Ruby object holds a record in
   `scene_host.rs`; plain attributes live in Rust behind `set`/`get`. All of
   them share `MkxpzHostScene` (`crates/susanoo-scene/src/object.rs`,
   `crates/susanoo-app/src/scene_host.rs`); `describe` returns
   `MkxpzSceneItem`s that the host draws.
   A class drawn in several pieces (a tilemap: ground plus z-layers) also uses
   `prepare` (once per frame, before drawing: rebuild, then ask for texture
   work) and `layers` (which pieces exist), and `describe` takes the piece in
   its frame (`susanoo-scene/src/tilemap.rs` is the worked example).
   GPU work a scene object needs is a plan of data (`tilemap::AtlasOp`,
   `tilemap::Pixels`), executed by `render.rs`; the object never touches the
   device and the renderer never learns what a tilemap is.
   An item can also be an action, not a quad: `item::SNAPSHOT` copies the
   frame drawn so far into `quad::SNAPSHOT` (a viewport's grey reads it).
   **Never let Rust call back into a frame that may raise**: a Ruby exception
   is a `longjmp`, and a Rust frame in between is undefined behaviour. Rust
   may only hand data (or an order) to the frame sequencer.
5. `susanoo-core` knows nothing about egui, Android or the window toolkit
   (winit).

## Changing a display class (the recipe)

1. Read the whole class: its Rust object (`crates/susanoo-ruby/src/<class>.rs`
   and `crates/susanoo-scene/src/<class>.rs`) and its host record
   (`crates/susanoo-app/src/scene_host.rs`); note every setter's clamping,
   defaults per RGSS version, dirty flags and what they imply for the picture.
2. Change the object in `crates/susanoo-scene/src/<class>.rs`: a `Prop`
   enum, `set`/`get`, `update` if the class animates, `describe(&Frame)`
   producing `RenderQuad`s or `Item`s. Keep the arithmetic exact (integer
   division, `fmod` wrapping, float casts) — the goldens are pixel-exact.
   Add unit tests for the geometry.
3. Add the kind to `object.rs`, the property enum and frame struct to
   `scene_host.rs`, and the Ruby methods in `crates/susanoo-ruby/src/<class>.rs`.
4. Gates, `android/dev/install.sh`, both test games, `tests/golden/check.sh`
   (every scene 0), Infinite Fusion's title/intro on the emulator if the class
   appears there. Then commit, update `docs/rust-engine.md` and the other docs.
   A change to an existing class must reproduce the *existing* golden; when it
   covers new ground, add a self-checking scene if you can (the mega-tileset
   scene draws the same picture twice, through two different paths).
5. A golden may only change when the change is a deliberate, documented fix;
   regenerate it from a present-mode run and say why in the commit.

## Debugging aids

- Logs: `adb -s emulator-5554 logcat | grep -E 'SANITY|susanoo|mkxp'`.
  `android/dev/launch.sh` (through the harness) clears logcat before starting
  the game.
- Render mode: `adb shell setprop debug.susanoo.render present|off`
  (desktop: `SUSANOO_RENDER`). `present` is the default and the only one that
  draws.
- GPU backend: `adb shell setprop debug.susanoo.gpu_backend vulkan|gl|auto`
  (desktop: `SUSANOO_GPU_BACKEND`; a comma-separated order is allowed, and a
  single name forces that API). Default `auto`: Vulkan, then OpenGL ES when
  Vulkan gives no device or no presentable surface. The start-up log says which
  one won: `gpu: <adapter> via <backend>` and
  `render: presenting with <backend>: …`. `VK_DRIVER_FILES=/nonexistent` (or
  `=gl`) exercises the real fallback offscreen; `docs/renderer.md` has the
  details.
- Rust offsets in logs (`for engine +0x…`): resolve with
  `nix shell nixpkgs#llvm -c llvm-addr2line -f -C -e android/out/lib/x86_64/libsusanoo.so 0x…`
  (desktop: the `target/.../susanoo` binary).
- App data with `run-as` needs a `DEBUGGABLE=1` APK:
  `adb shell run-as dev.susanoo.app ls files/data/susanoo/saves`.

## Known gotchas

- After editing `tests/game/*.rb`, regenerate the game and push it again.
- Two emulator launches in a row: stop the app and wait ~8 s in between.
- The window is winit's (`window.rs`): one `winit::Window` per process,
  borderless fullscreen on Android, and the renderer takes the native handle
  from it through `wgpu` every time it builds a surface. Nothing caches an
  `ANativeWindow` across a pause: `suspended` calls `render::detach()`, which
  bumps the surface `EPOCH`, and `present_picture` makes a new surface when
  the epoch changed. A stale handle draws nothing.
- wgpu 30 presents with `queue.present(frame)`; dropping a `SurfaceTexture`
  discards it (black screen, `dequeueBuffer timed out`).
- Window calls (`set_title`, fullscreen, resize, cursor, text input) must run
  on the loop's thread: the start-up's requests are queued as `window::Op` and
  applied in the loop, never from the engine's own thread.
- `susanoo-input/src/codes.rs` and `scancode.rs` mirror the numbering
  mkxp-z's key-binding files store. The values are data, not leftover names:
  renaming them breaks every saved binding.
- Never sort a quad batch by texture: paint order is the engine's.
- egui 0.37: enable `default_fonts` explicitly; consume
  `FullOutput::textures_delta` before dropping it.
- A quad made with `HostRender::plainQuad` has a zero clip, which means "no
  clip of its own"; only a non-empty clip narrows the scene's.
- The engine's `MKXPError` is not a `StandardError`: test steps rescue
  `Exception`.

## Documentation to keep current

`README.md`, `docs/development.md`, `docs/history.md`, `docs/rust-engine.md` (state and rules), `docs/cpp-free.md` (the
port's history), `docs/milestones.md`, `docs/renderer.md`, `docs/android.md`,
`docs/libretro.md`, `docs/companion-channel.md`, `docs/saves.md`, `docs/gamepad.md`, `docs/shortcuts.md`,
`tests/game/README.md`,
`tests/runner/README.md`, `tests/rbsurface/README.md`,
`tests/shortcuts/README.md`, `tests/speed/README.md`,
`tests/harness/README.md`, `tests/android-ui/README.md`. `docs/vulkan.md` is
history.
