# Susanoo as a WASI reactor

`./crates/susanoo-guest/build-guest.sh` builds `target/wasm-guest/out/susanoo.wasm`.
The script enters its pinned Nix toolchain when needed and verifies the hashes
of the CRuby archive, WASI SDK and extension sources it downloads. It links the
shared Rust engine and the upstream WASI build of CRuby 3.4.1. Ruby's Zlib,
Digest and JSON extensions are statically registered because this archive does
not include them. Asyncify is applied before optimization, so CRuby can unwind
and rewind across fiber switches and its protected Ruby calls.

`./crates/susanoo-guest/build-artifacts.sh <abi|triple>...` builds the guest once
and precompiles it (Wasmtime AOT) for each target, reusing an AOT whose inputs
(guest, host compiler, triple) are unchanged. It prints one line per target:
`<argument> <triple> <aot> <stdlib.tar.gz>`. The libretro core
(`crates/susanoo-libretro/build-android.sh`) and packaging both use it. Outputs
under `$GUEST_OUT`: `susanoo.wasm`, `stdlib.tar.gz` (shared by all targets) and
`aot/<triple>/susanoo.cwasm`.

## Host boundary

The module exports `_initialize`, `susanoo_guest_boot` and `susanoo_guest_step`.
At a frame boundary, Ruby transfers back to the host's calling fiber, even if a
game-created fiber is the one calling `Graphics.update`. The Rust guest also
accepts input and exposes the output of the 48 kHz mixer. GPU imports pass
checked wasm32 offsets or scalars to the host; they never pass a native pointer.
The host uses the same wgpu renderer as the native engine, not a second copy of
the RGSS drawing implementation. Tilemap atlas commands use the little-endian
codec in `susanoo-app/src/atlas_codec.rs`.

Where the picture goes is the host's choice. A frontend that pulls frames (the
libretro core, `examples/run_guest.rs`) reads the composed screen back once per
frame with `render::capture_screen_rgba`; the import's `frame_present` answers
`false` there and nothing is presented. A host with a platform surface (the
standalone Android application) gets the picture directly: `frame_present`
presents it through `render::present_guest_frame` and `main_surface`, from the
renderer's device to the `ANativeWindow`, with no CPU readback. Such a host
also owns the surface's lifetime, so it re-presents the last picture after a
new or resized surface with `wasm_host::gpu::repaint` (whether it is due:
`surface_renewed`) instead of stepping the guest for it. The surface probe must
finish before the guest's device opens (`docs/renderer.md`, *A WASI guest's
picture*).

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

`check-jumps.sh <wasm> <ruby-usr>` runs 600 frames of `break`, `throw` and
rescued exceptions out of blocks and fails if the guest's linear memory grows
by more than 16 MiB. The pinned ruby.wasm archive leaks the 24 KiB heap jump
buffer of every VM tag that `vm_exec_handle_exception` pops
(`ruby-vm-tag-jmpbuf.patch`; `build-guest.sh` links a patched `vm.c` in place
of the archive's): Infinite Fusion's map leaked ~250 KiB a frame and the guest
trapped in `dlmalloc` (or raised `NoMemoryError`) after a few minutes.

This path is not yet a replacement for the shipped native runtime. JNI,
platform parity and the public libretro save-state ABI are still in development.

## The Ruby the games expect

The guest runs CRuby 3.4; mkxp-z ships 3.1. `vm.rs` restores what games still
call (`File.exists?`, `Dir.exists?`, `FileTest.exists?`, `Fixnum`, `Bignum`,
`taint`), and the game's fiber is created through `TOPLEVEL_BINDING` so the
scripts RGSS1 evaluates as `nil.eval` behave as they did: their top-level
`def`s are public methods of `Object` (Infinite Fusion calls
`GenOneStyle#dispose` with an explicit receiver).

`setjmp_fix.c` carries upstream ruby/ruby 72fc9c7b15 into the pinned 3.4.1
archive: a Ruby exception rescued inside the game's fiber used to leave the C
stack pointer below the rescue frame, losing a few hundred bytes per exception
until `SystemStackError` (Essentials rescues constantly, so Infinite Fusion
died in seconds). `check-longrun.sh` rescues twice per frame for 4200 frames
and fails if the pointer moves by more than 1 KiB.
