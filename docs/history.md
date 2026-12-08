# History

Susanoo was developed in a private repository before its first public release,
**0.1.0**; that history is not published. Comments, documents and test scripts
still cite commits from it by hash (for example "the legacy renderer at
`c68799d`"): read those as labels for a past state of the tree — they cannot be
checked out here. `CHANGELOG.md` records the releases.


## Historical record

Everything below is the record of how the application got here. It is kept
because the rationale is in it. It describes earlier states, not the current
application: the desktop application and its egui interface, the NativeActivity
shell (`android/app`, `MainActivity`), the `build-apk.sh` packaging and the
`apps/desktop` binary were removed by the engine-only, Android-only cutover, and
the commands and results below refer to them.

### The rewrite, step by step

**This was an AI-assisted rewrite.** Coding agents helped trace upstream
behavior, implement ports, write tests, and review changes. We gave agents
bounded assignments: one subsystem to port or one compatibility question to
investigate, with independent reviews where useful. Agent reports were leads,
not proof: we checked the code, logs, and test artifacts before accepting the
results. The project maintainer set the goals and tested builds on real
hardware. The public mkxp-z sources are the reference; no other player's runtime,
data or assets were used.

1. **Define what must stay compatible.** Games depend on more than method
   names: they depend on Ruby exceptions, object identity, garbage collection,
   disposal, file lookup, save serialization, input timing, and draw order.
   We used upstream source and the running engine to distinguish intentional
   behavior from accidents introduced by the port. Rewriting in Rust was not
   a reason to silently change what a game could observe.
2. **Replace one part at a time behind a temporary boundary.** We kept a
   working hybrid during the migration: Rust took over services such as
   audio, file access, and rendering while C++ still hosted the pieces that
   needed them. Temporary C-compatible function tables let us switch
   consumers incrementally. Their layouts were tested; new fields were
   appended until the last consumer could be removed. The renderer moved to
   wgpu separately from the final removal of the C++ engine.
3. **Move ownership before deleting the old implementation.** We moved the
   state and lifetime rules for Ruby-visible values and scene objects into
   Rust before removing their C++ facades. Scene objects produce draw plans;
   the renderer executes them without owning game objects. The script runner,
   event and frame loops, and Ruby VM lifecycle moved last. Ruby exceptions
   are caught at the Ruby boundary rather than allowed to jump across Rust
   frames; reset and termination are passed explicitly through Rust.
4. **Check behavior at several levels.** Rust tests cover state and edge
   cases. [Ruby API surface tests](../tests/rbsurface/) check what scripts can
   see; [runner tests](../tests/runner/) exercise script execution and failures.
   [Synthetic XP and VX/Ace games](../tests/game/) exercise the engine end to end,
   and [reference images](../tests/golden/) check rendering against a baseline.
   We also ran games on Android and used real gameplay to find gaps in the
   fixtures. A green fixture suite was never a blanket compatibility claim.
5. **Turn real failures into regressions.** Infinite Fusion exposed a gap:
   it draws its map with Ruby sprites and assigns `Sprite#src_rect`. Our
   tests mutated that rectangle in place but never assigned a new one. When
   the setter silently did nothing, each tile drew most of the source image.
   We added both an assignment test and a rendering fixture that reproduces
   the game's packed-tileset path.
6. **Remove the boundary and check the shipped binaries.** Once Rust owned
   the full lifecycle, we removed the C++ engine, the Meson build, the dynamic
   `libmkxp-z.so` load, and the temporary C ABI. We inspected the Android APKs
   and native dependencies to confirm the old engine was no longer shipped.
   **CRuby 3.1 was not rewritten**: Susanoo still embeds mkxp-z's CRuby fork
   and runs the original Ruby game scripts.

The [migration log](cpp-free.md) records the sequence and trade-offs;
[the current engine guide](rust-engine.md) describes the resulting
architecture, and [the Ruby bindings notes](ruby-bindings.md) cover the
script-facing boundary in more detail.

### The egui desktop application (removed)

The build needs mkxp-z's Ruby once (`crates/susanoo-ruby` reads its headers
and `RbConfig`; the `rust` devshell points `RUBY` at it):

```bash
nix develop
./runtime/ruby-host/build.sh all   # once: mkxp-z's Ruby with static extensions
cargo build
./target/debug/susanoo             # no arguments: opens the library
```

First run: press **Scan** (searches `~/Games`, `~/Documents/Games`,
`~/Downloads`, `~`) or **Add folder**.

The sort menu offers title order, recently played, and *Manual order*. In
manual order each game has move buttons (◀ ▶ on a grid card, ▲ ▼ on a list
row); the order is saved at once and a rescan keeps it.

Picking a game runs it: the same window is handed to the engine, which loads
in-process, and the start-up screen is drawn until its first frame. Susanoo
writes its engine settings to `$XDG_DATA_HOME/susanoo/runs/<id>/` and passes
them to the engine, so a game folder is never modified. When a game ends
Susanoo restarts itself to show the library again, because the engine runs once
per process; the library file and settings stay in place.

CLI (no GUI):

```bash
./target/debug/susanoo scan ~/Games        # list games
./target/debug/susanoo add ~/Games         # add to library
./target/debug/susanoo list
```

`SUSANOO_PLATFORM=mobile` draws the phone library on a desktop build, which is
how its layout is checked without an emulator.

`App::render(&mut self, root: &mut egui::Ui)` takes **only a root `Ui`**. The
whole interface is therefore runnable without a window:

```rust
let output = ctx.run_ui(raw_input, |ui| app.render(ui));
```

Two tests in `crates/susanoo-ui/src/app.rs` do exactly that and assert the
render produced shapes. It is the only practical way to verify a GUI in CI
without a display server.

Gotcha: `FullOutput::textures_delta` must be cleared explicitly
(`textures_delta.clear()`) before dropping, otherwise epaint panics.

#### Theme

Everything visual lives in `crates/susanoo-ui/src/theme.rs`:

- **Font**: Terminus (TTF build), a real bitmap font, used only at its design
  sizes (12 / 16 / 24 / 32 px). Licence OFL-1.1, see
  `crates/susanoo-ui/assets/fonts/COPYING`.
- **No rounded corners**, 2 px borders, solid offset shadows — no blur.
- **Icons and textures** use nearest-neighbour filtering so pixel art stays
  sharp.
- **Cover placeholders** are a two-tone checkerboard tinted by a hue derived
  from the game id, so a library without icons still reads as designed.
- **The phone library** (`crates/susanoo-ui/src/mobile.rs`) keeps a calm
  header with section tabs and MENU, a large search, and cards with a cover,
  a two-line title, real metadata and an explicit PLAY; rare actions live in
  the MENU sheet and messages appear as a short notice, not a status bar.
- **Covers** can be PNG, JPEG, BMP or WebP (decoded in pure Rust); each is
  cached once as a 512 px PNG.

### The NativeActivity Android build (removed)

One APK and one launcher icon: `MainActivity` (a `NativeActivity`) draws the
egui library, then hands the window to the embedded engine and keeps drawing
the on-screen pad into its frames. A short-lived, private `:restart` activity
returns to the library in a clean process after a game ends; it has no launcher
icon and loads no engine. Both `arm64-v8a` (phones) and `x86_64` (the emulator)
are built from the same sources.

```sh
SERIAL=emulator-5554 ./android/build-apk.sh --install   # build, install, launch
```

Full pipeline, the Android-specific patches to mkxp-z and a troubleshooting
table: **[android.md](android.md)**.

### The earlier devshell list

```bash
nix develop            # default = rust + android + tools
nix develop .#rust     # engine/core development, no Android SDK
nix develop .#android  # NDK + SDK + JDK + Gradle
nix develop .#tools    # formatting, git, diagnostics
nix develop .#ci       # minimal, for CI
nix develop .#emulator # emulator + API 35 x86_64 image
```

With direnv: `direnv allow` (`.envrc` loads `default`).

#### Shell commands

| Command | Action |
|---|---|
| `rs-test` | `cargo nextest run --workspace` |
| `rs-lint` | `cargo clippy --workspace --all-targets -- -D warnings` |
| `rs-fmt` / `rs-fmt-check` | format / verify formatting |
| `rs-deny` | licence and advisory audit |
| `android-ndk-info` | NDK / SDK / JDK / cargo-ndk |
| `android-targets` | `cargo ndk -t arm64-v8a build --release` |
| `android-devices` | `adb devices -l` |
| `fmt-all` | alejandra + cargo fmt + taplo |
| `check` | flake + formatting + clippy + tests |

### Verification of the earlier application

Everything below passes on `x86_64-linux` (NixOS host):

| Check | Result |
|---|---|
| `nix flake check --no-build` | 5 profiles (`default`, `rust`, `android`, `tools`, `ci`) |
| `cargo nextest run --workspace` | 1 271 tests, 4 skipped; Bitmap GPU contract also run explicitly |
| `cargo clippy --workspace --all-targets -- -D warnings` | clean |
| `cargo fmt --check` | clean |
| `alejandra --check` / `deadnix --fail` | clean |
| `cargo deny check` | advisories / bans / licences / sources ok |
| test games on the emulator | RGSS1 29/29, RGSS3 3/3 (`tests/game`) |
| golden frames on the emulator | 16 scenes, 0 differing pixels (`tests/golden`) |
| Infinite Fusion, emulator | startup animation, main menu and intro (2026-11-17) |
| Infinite Fusion, arm64 phone | library, start, intro, gameplay (Milestone 1) |
| Window on Wayland / Android | launched and confirmed by screenshot |

#### Known limitations

- `statix` is deliberately absent: rules W10/W20 conflict with idiomatic Nix
  module style and `numtide/devshell`'s `devshell.startup.<id>.text`.
- The `default` profile builds Android SDK + NDK on first entry (several GB).
  For core work use `nix develop .#rust`.
- `cargo-apk` is not included; `android/build-apk.sh` assembles the APK with
  `aapt2`, `d8`, `zipalign` and `apksigner` directly (no Gradle).
- A game whose text is neither UTF-8, UTF-16/32 nor recognisable by the
  detector (chardetng) can still have mangled titles; a `Game.ini` in a single
  byte code page is decoded in that page.

### The Terminus font (removed with `susanoo-ui`)

The earlier egui interface shipped the Terminus bitmap font (`crates/susanoo-ui/assets/fonts/`, OFL-1.1, see its `COPYING`). It went with `susanoo-ui` and is not in the Android-only tree. Its row was in the third-party table.
