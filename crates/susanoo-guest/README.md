# Susanoo as a WASI reactor

`./crates/susanoo-guest/build-guest.sh` builds `target/wasm-guest/out/susanoo.wasm`.
The script enters its pinned Nix toolchain when needed and verifies the hashes
of the CRuby archive, WASI SDK and extension sources it downloads. It links the
shared Rust engine and the upstream WASI build of CRuby 3.4.1. Ruby's Zlib,
Digest and JSON extensions are statically registered because this archive does
not include them. Asyncify is applied before optimization, so CRuby can unwind
and rewind across fiber switches and its protected Ruby calls.

## Host boundary

The module exports `_initialize`, `susanoo_guest_boot` and `susanoo_guest_step`.
At a frame boundary, Ruby transfers back to the host's calling fiber, even if a
game-created fiber is the one calling `Graphics.update`. The Rust guest also
accepts input and exposes the output of the 48 kHz mixer. GPU imports pass
checked wasm32 offsets or scalars to the host; they never pass a native pointer.
The host uses the same wgpu renderer as the native engine, not a second copy of
the RGSS drawing implementation. Tilemap atlas commands use the little-endian
codec in `susanoo-app/src/atlas_codec.rs`.

The development host uses Wasmtime and WASI Preview 1. The game folder is
mounted read-only at `/game`, separate data at `/data`, and the pinned Ruby
standard library at `/usr`. The experimental checkpoint captures linear memory, the guest monotonic
clock, native bitmap/texture contents and the composed frame. It verifies an
idle Asyncify state and the root stack pointer. It refuses to save while a
non-preopened WASI descriptor is live or after descriptors were renumbered;
reopening persistent descriptors is not implemented.

## Smoke test

See `tests/experimental/wasm-wasmtime/check-engine.sh`. It takes the trusted
`.cwasm` made by the Wasmtime probe and the `usr` directory of the pinned Ruby
archive (under `target/wasm-guest/sysroot`). The test runs generated game script
packs through the full engine without opening a desktop window.

`tests/experimental/wasm-wasmtime/check-state.sh` compares a 13-frame control
against a 5+3+5 run in three processes. It checks the final Vulkan image,
every mixed audio sample and rejection of an open file descriptor.

`check-longrun.sh` runs 4200 frames with a per-frame host preload hook, and
`check-pokedaisy.sh <cwasm> <ruby-usr> <pokedaisy_companion.rb>` plays the
PokeDaisy fixture (field, menu, battle, companion, ordinary save) with the real
preload. A host preload must hook frames through
`Graphics.__susanoo_after_update { ... }`, not by aliasing `Graphics.update`:
on CRuby/WASI, suspending the game's fiber at the frame boundary under a Ruby
wrapper method leaks about 80 bytes of machine stack per frame, and the game
ends with `SystemStackError` after roughly 3800 frames.

This path is not yet a replacement for the shipped native runtime. JNI,
platform parity and the public libretro save-state ABI are still in development.
