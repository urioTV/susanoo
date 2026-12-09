# wasm32 feasibility probe for `susanoo-scene`

An experiment, not a product. It answers one question: does the RGSS scene
boundary (`susanoo-scene`) build for `wasm32-unknown-unknown` and produce the
same quads there as on the host? It says nothing about Ruby, continuations or
the engine's C++ facades.

## What it does

- `src/lib.rs` drives the real scene record: `susanoo_scene::object::Object`
  of kind Sprite, its properties set by raw id, its geometry pushed the way the
  engine pushes it, and one frame resolved from the host side (`Resolved`,
  `flashable::Face`). It prints every quad's fields as exact f32 bit patterns.
- `src/main.rs`: native binary printing that oracle.
- `tests/oracle.rs`: native test against `oracle/expected.txt`.
- `src/lib.rs` (`wasm32` only): `probe_run` / `probe_ptr` exports.
- `src/lib.rs`, `host` module: the sprite-record construction and the item text,
  factored out so `../wasm-rgss` (a live Ruby/WASI guest across a process
  boundary) drives the same records and prints the same text instead of copying
  either.
- `run-wasm.mjs`: Node loads the `.wasm` (no imports allowed), prints the oracle.
- `check.sh`: fmt, clippy, test, wasm32 build, native and wasm runs, `cmp`.

## Toolchain

`toolchain/flake.nix` (with its own `flake.lock`, a copy of the root lock) is
a standalone flake: Rust 1.99.1 from rust-overlay with the
`wasm32-unknown-unknown` target, plus Node 22. It is not wired into the root
flake, which stays untouched. Run it through `check.sh`:

    tests/experimental/wasm-scene/check.sh

Artefacts go to `$WASM_PROBE_TARGET` (default `/tmp/susanoo-wasm-scene-target`).
The fixture has its own `Cargo.lock` and `[workspace]`, so the shared root
`Cargo.lock` is not touched.

## Limits

- Only pure arithmetic is compared. Rotation and wave (`sin`) paths are not
  exercised: libm results may differ between glibc and the wasm build, which
  is a separate question.
- Panics abort on wasm32-unknown-unknown; there is no unwind check.
- No Android target, no `wasm32-unknown-emscripten`, no browser run.
