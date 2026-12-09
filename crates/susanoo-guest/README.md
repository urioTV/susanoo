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
standard library at `/usr`. Shader, filesystem and Ruby application state are
not interchangeable: a usable save state must preserve both guest memory and
state held by the native renderer and WASI adapter.

## Smoke test

See `tests/experimental/wasm-wasmtime/check-engine.sh`. It takes the trusted
`.cwasm` made by the Wasmtime probe and the `usr` directory of the pinned Ruby
archive (under `target/wasm-guest/sysroot`). The test runs generated game script
packs through the full engine without opening a desktop window.

This path is not yet a replacement for the shipped native runtime. Packaging,
companion routing, several platform services, and the complete state serializer
are still in development.
