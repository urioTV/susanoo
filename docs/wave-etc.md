# Wave: `Color`, `Tone`, `Rect` become the host's objects (`etc/etc.{h,cpp}` die)

Part of `docs/cpp-free.md` (end state: no `.cpp` in the engine). Read that file's
rules first. This wave is the `Table` move done again for the three remaining
value types — read how `Table` went before starting:

- `git show 07635e8` — `Table::modified` replaced by a revision the tilemaps read;
- `git show 3a40995` — a Ruby `Table`'s private data became the host handle
  (`MkxpzHostTable`, `susanoo_scene::Table`), `etc/table.{h,cpp}` deleted, the
  Marshal form moved beside the other value types in `binding/value-types.cpp`;
- `git show ae8d04f 83442d2` — `Tone::valueChanged` and `Rect::valueChanged`
  are already gone (a viewport compares its rect at composite time).

## Where things are

- `src/etc/etc.h` / `etc.cpp` (297 + 705 lines): `Color`, `Tone`, `Rect` are
  facades over `MkxpzHostEtc` (`src/susanoo-host-etc.h`,
  `crates/susanoo-app/src/etc_host.rs`). Each keeps a *copy* of the host's state
  in public fields (`red..alpha`, `norm`; `x..height`) because C++ reads them.
- C++ readers (about 245 references): every element `draw` in
  `binding/scene-ruby.cpp` (sprite/plane/viewport/window/tilemap frames copy
  `color`/`tone`/`rect` fields into the frame struct), `display/bitmap.cpp`
  (fill colours, text colour), `display/font.cpp` (font colour, out colour and
  two **static** default colours built before the host table is installed),
  `binding/bitmap-binding.cpp`, `binding/font-binding.cpp`.
- `EtcTemps` (26 references): default objects embedded in each element, which
  `initDynAttribs` replaces with heap objects for Ruby.
- `binding/value-types.cpp`: typed data, allocators and `MkxpzEngineRuby`
  (calls by which `crates/susanoo-ruby/src/etc.rs` reaches the objects).
  *(Since 2026-11-21 these are Rust's too: `crates/susanoo-ruby/src/typed.rs`
  and `values.rs`, the host's `values_host.rs`, and `MkxpzEngineRuby` is down
  to the RGSS version and the exceptions — see `docs/cpp-free.md`.)*
- `src/etc/rect-layout.h` + `tests/etc-rect-mirrors.cpp`: a cross-unit layout
  check of `Rect`. Both go when `Rect` is no longer a C++ struct.

## Target

- A Ruby `Color`/`Tone`/`Rect`'s private data is the host object itself (as
  `Table`). C++ holds `void *`-like opaque handles (`struct Color;` forward
  declarations are fine) and reads values through `MkxpzHostEtc`
  (`colorState`, `toneState`, `rectState`) at the point of use — typically
  where a frame struct is filled.
- Statics created before the host is installed (font defaults) become lazily
  created on first use; behaviour must not change.
- `etc/etc.{h,cpp}`, `rect-layout.h`, `tests/etc-rect-mirrors.cpp` and the
  meson test entry are deleted. `BlendType`, `InterpolationMethod`,
  `SpecialScale` move to whichever header already serves their users.
- Table entries in `susanoo-host*.h` whose last caller is gone are deleted with
  it; layout tests in `crates/*` follow.

## Rules

- One commit per coherent step, each building and referee-clean:
  `nix develop .#default --option builders "" -c bash -c "./runtime/build.sh build >/dev/null 2>&1 && echo ENG-OK && tests/rbsurface/check.sh 2>&1 | tail -1"`
  → `ENG-OK` and `the Ruby surface is unchanged (1035 lines)`.
- Rust gates on Rust changes (`nix develop .#rust --option builders ""`):
  `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo nextest run --workspace`.
- No C++ `throw` unwinds through a Rust frame; `susanoo-ruby` must not depend
  on `susanoo-app` (trait seam, as `FontRegistry`).
- Never an emulator, adb, a device or `nh`; the lead verifies the 16 goldens
  on the emulator after the merge. Long jobs detached
  (`setsid nohup … & disown`), polled with `sleep ≤ 90`.
- Report per commit: what moved, files deleted with line counts, the referee
  line verbatim, gate numbers, `find runtime/mkxp-z -name '*.cpp' | wc -l`.
