# Scene records driven by a real Ruby/WASI guest, across a process boundary

Status: **experiment, one bounded work round; not wired into the app.**
Everything here is inside `tests/experimental/wasm-rgss` (plus one factored-out
helper in `../wasm-scene`). No `crates/`, no Android, no host code, no product or
CI change.

## Question

The two sibling probes answer their own halves of this:

* `../wasm-scene` — the RGSS scene record (`susanoo_scene::object::Object`, the
  real `Sprite`) builds for `wasm32-unknown-unknown` and describes the same
  quads there as natively, **from a fixed list of hard-coded cases**.
* `../wasm-state` (`FRAMES.md`) — a real CRuby 3.4.1 on `wasm32-wasi`, whose
  `Graphics.update` is a guest-side `Fiber.yield`, can be stepped one frame per
  `rb-eval-string-protect`, snapshotted at a mid-dialog frame and restored in a
  **fresh process**, reproducing a one-process control byte for byte.

This probe joins them: can the *real* quad data for frames that a *real Ruby
guest* produced still match the control after that guest has been restored in a
separate process — with the guest holding only checked numeric ids, and with a
fresh scene-module instance on the other side?

## Short answer

* **Yes.** Twelve frames, one host step each, from an unmodified RGSS-shaped
  loop (`Graphics.update` = `Fiber.yield`). At every boundary the guest hands
  over one JSON record: the frame number, the input, and every sprite as an
  integer id plus **only the properties that changed**. The host validates the
  ids against its own resource manifest, encodes the record into a checked
  binary description and runs it through the wasm32 build of `susanoo-scene`.
* Snapshot at frame 5 (dialog open at its last line), restore in a **fresh
  process**, seed a **fresh** wasm scene module from the snapshot's host-owned
  scene state, run frames 6..12: the item text is byte-identical to the control.
* **Only deltas cross the boundary, and they still describe the whole frame.**
  Frame 6's description carries one property for the window sprite (`opacity`),
  none for the face and two for the hero — yet its quad has x=80, y=300, which
  the host re-applied from the snapshot, not from the frame. A restore that lost
  the retained state cannot pass.
* **A stable Ruby alias keeps mutating the same sprite.** `@alias = @hero` in
  the game; every update writes `x` **through the alias** and `y` through the
  primary name. Both names resolve to one host id (3) in every frame, before and
  after the restore, and the mutation arrives every frame as an `X` delta on
  that id — hero x runs 200, 204, …, 216 (frame 5, snapshotted), then 220, …,
  244 (frame 12, two processes later).
* **Fail closed.** An unknown resource id (host), an unknown property id (the
  wasm module itself, status 9) and a changed asset on disk are all refused,
  each with a `HOST-REFUSED` line. Nothing is drawn for a refused description.
* **Native/wasm parity on guest-produced data.** The native build replays the
  *same description files* the control process produced and prints the same
  text, so the parity claim is not limited to the fixed cases in `../wasm-scene`.

What this does **not** show: any product integration (no renderer, no GPU, no
real PNG decoding, no Android/device run), anything but `Sprite`, or a
multi-fiber/multi-process chain longer than save → resume.

## The pipeline

```
 Ruby guest (CRuby 3.4.1, wasm32-wasi)                host (Node)                        wasm32 module
 ─────────────────────────────────────                ─────────────                      ─────────────
 Graphics.update                                     rb-eval-string-protect
   puts "SUSANOO_FRAME {json}"  ─── stdout ─────────▶ parse one record
   Fiber.yield(record)          ◀── step returns ───  validate ids against the
                                                        resource manifest
                                                       encode description ─── bytes ──▶ scene_alloc/scene_frame
                                                                                        decode (checked)
                                                                                        apply deltas to the
                                                                                          retained record
                                                                                        describe() → items
                              ◀── item text (bits) ─── scene_out_ptr/len ◀───────────────
```

The pieces:

| piece | who owns it | role |
| --- | --- | --- |
| `game/engine_stub.rb` | stand-in for `susanoo-app`/`susanoo-ruby` | `Graphics.update` = `Fiber.yield`; `Sprite` facade with property ids; host-assigned sprite ids by object identity; resource ids |
| `game/scene_dialog.rb` | the game | ordinary RGSS loop, a 4-line dialog, a bush/mirror toggle, and `@alias = @hero` |
| `host/rgss_frame.mjs` | the host | one process per mode: boot, step, validate, encode, snapshot/restore, refusals |
| `host/scene_abi.mjs` | the host | the description encoder, the module wrapper and the linear-memory checks |
| `../wasm-state/ruby_abi.mjs` | the sibling experiment | `Sandbox` (boot, canonical-ABI eval, memory snapshot/restore) — copied at run time, never modified |
| `src/desc.rs` | the module | the checked wire format (cursor with bounds checks, ids, counts, trailer) |
| `src/lib.rs` | the module | the retained records, `scene_alloc`/`scene_frame`/`scene_out_ptr`/`scene_out_len`/`scene_sprite_count` |
| `src/main.rs` | native | replays description files for the native/wasm parity check |
| `susanoo_wasm_scene_probe::host` (`../wasm-scene/src/lib.rs`) | the sibling experiment | the factored-out `sprite()`/`format_item()` the probe's oracle also uses, so both harnesses run the *same* arithmetic and print the *same* text |

## The description (why the ids are checked)

Little-endian, a header, one record per sprite, a trailer:

```
header:  u32 "SFRM", u32 version=1, u32 frame (0 = seed), u32 rgss_version,
         u32 sprite_count (1..=64), f64 geometry[6]
sprite:  i32 id (1..=4096), u32 prop_count (<=96), (i32 prop, f64 value)*,
         i32 resource_id (>=1), i32 bitmap_w/h (1..=8192), i32 src_rect[4],
         f64 color[4], f64 tone[4], u32 pattern, i32 smooth[2],
         u32 flash, f32 flash_color[4], u32 flash_hides
trailer: u32 "SEND" exactly at the end
```

Checked, and each check has a stable status word:

| status | refusal |
| --- | --- |
| 1 | description longer than 64 KiB |
| 2 | truncated (offset, need, left) |
| 3 / 4 | bad magic / bad trailer |
| 5 | unsupported version |
| 6 | bytes after the trailer |
| 7 | a count outside its range (also `rgss_version`) |
| 8 | an id outside its range (sprite, duplicate sprite, resource, bitmap size) |
| 9 | a **property id the scene record does not know** — `Object::set` would drop it silently |
| 10 | a `0`/`1` flag that is neither |
| 11 | the pointer/length pair is outside the module's linear memory |
| 12 | a panic caught at the boundary (wasm32 aborts → the host sees a trap) |

`scene_frame(ptr, len)` checks `ptr + len` against
`core::arch::wasm32::memory_size(0)`, and the host checks both the range it
writes into and the `scene_out_ptr`/`scene_out_len` range it reads back against
`memory.buffer.byteLength`. Neither side trusts the other's offset.

`frame == 0` is a **seed**: create the sprites and apply their properties,
describe nothing. A restore uses it to rebuild the host-owned scene state.

## Reproduce

```sh
tests/experimental/wasm-rgss/check.sh
```

* One `nix develop` inside the `../wasm-scene/toolchain` flake (Rust 1.99.1 with
  `wasm32-unknown-unknown` plus Node 22), reusing `../wasm-state/bootstrap.sh`
  for the pinned upstream `ruby+stdlib.wasm` and the JS glue (cached under
  `$SPIKE_ROOT`, default `/tmp/susanoo-wasm-state`; the first run needs network).
* Runs the cargo gates (fmt, clippy `-D warnings`, 17 tests), builds the wasm32
  module and the native binary, then four separate `node` processes.
* Artefacts: `$SPIKE_ROOT/out-rgss` (`rgss-a.mem`/`.json`, `quads-*.txt`,
  `desc-*.bin`, per-mode stdout/logs, `refusals.out`), fixtures in
  `$SPIKE_ROOT/rgss-fixtures`. Nothing is written into the repository.
* Runtime: a few seconds once cached.

## The frames

`control` — 12 host steps, one frame each. `deltas=[…]` is how many properties
each sprite's description carried, `items` how many quads the module described.

```
FRAME 01 keys=[]            hero=(200,160) dialog=closed    sprites=[1,2,3] deltas=[3,3,5] items=3 op=255
FRAME 02 keys=["C"]         hero=(204,162) dialog=open/0    sprites=[1,2,3] deltas=[1,0,2] items=3 op=252
FRAME 03 keys=["C"]         hero=(208,164) dialog=open/1    sprites=[1,2,3] deltas=[1,0,2] items=3 op=249
FRAME 04 keys=["C"]         hero=(212,166) dialog=open/2    sprites=[1,2,3] deltas=[1,0,2] items=3 op=246
FRAME 05 keys=["C"]         hero=(216,168) dialog=open/3    sprites=[1,2,3] deltas=[1,0,2] items=3 op=243  <- snapshot A
FRAME 06 keys=["C"]         hero=(220,170) dialog=closed    sprites=[1,2,3] deltas=[1,0,2] items=3 op=240
FRAME 07 keys=["B"]         hero=(224,172) dialog=closed    sprites=[1,2,3] deltas=[1,0,4] items=3 op=237
FRAME 08 keys=["M"]         hero=(228,174) dialog=closed    sprites=[1,2,3] deltas=[1,1,2] items=3 op=234
FRAME 09 keys=["none"]      hero=(232,176) dialog=closed    sprites=[1,2,3] deltas=[1,0,2] items=3 op=231
FRAME 10 keys=["C"]         hero=(236,178) dialog=open/0    sprites=[1,2,3] deltas=[1,0,2] items=3 op=228
FRAME 11 keys=["none"]      hero=(240,180) dialog=open/0    sprites=[1,2,3] deltas=[1,0,2] items=3 op=225
FRAME 12 keys=["none"]      hero=(244,182) dialog=open/0    sprites=[1,2,3] deltas=[1,0,2] items=3 op=222
```

`save` ran frames 1..5 in its own process; `resume` ran 6..12 in a fresh one and
printed the identical table. Sprite 3 is the hero: its `x` is written through
`@alias` every update, its id is 3 in every frame, and `alias_id == hero_id == 3`
is asserted per frame (a restore that lost the object or gave it a new id fails
the assert, not just the diff).

Frame 6, first frame after the restore, control and resumed (bit patterns):

```
frame 6 sprite 1 items=1
  item 0: op=0 target=[0, 0, 0] dst=[42a00000,43960000,42800000,42400000] … tint=[…,3f70f0f1] … texture=103 blend=1
frame 6 sprite 3 items=1
  item 0: op=0 target=[0, 0, 0] dst=[435c0000,432a0000,42800000,42400000] … texture=101 blend=1
```

`42a00000` is 80.0 and `43960000` is 300.0 — the window's x/y, which frame 6's
description (one property: opacity) does not carry. They come from the state the
host re-applied from the snapshot; that is what makes this a restore and not a
replay.

## The snapshot manifest (host-owned part)

`rgss-a.json` is the guest's memory image (`1114` pages, 73 007 104 bytes,
`asyncifyState 0`) plus everything the host owns:

```
step 5  suspend "frame fiber suspended at its frame-5 yield, dialog open at its last line"
formatVersion 1  memPages 1114  asyncifyState 0
retainedSceneRecords 3  spriteIds [1, 2, 3]  alias { aliasId 3, heroId 3 }
sceneState.order [1, 2, 3]
sceneState.sprites 1 -> props [[0,80],[1,300],[10,243]], resolved {texture 103, size [64,48], …}
                   2 -> props [[0,96],[1,308],[10,240]], resolved {texture 102, …}
                   3 -> props [[0,216],[1,168],[4,1],[5,1],[10,255]], resolved {texture 101, …}
resources: id -> {key, file, kind, bytes, sha256, texture, size, generation}
```

On restore the host re-resolves every resource id against the files on disk
before it touches guest memory, grows the instance to the snapshot's page count,
copies the image in, runs `GC.start` (so the suspended fiber's saved stack in
restored memory is scanned), seeds a **new** scene module from `sceneState`, and
only then continues.

## Fail-closed evidence

```
HOST-REFUSED unknown resource id: host refused: frame 1: unknown resource id 999 (sprite 1); the host never handed that id out
HOST-REFUSED unknown property id: scene module refused: error 9 unknown property id 999
HOST-REFUSED changed asset: host refused: refusing to restore: id 1 (Characters/Hero): sha256 changed
```

The second one is the interesting direction: the host's checked encoder produced
a valid frame and the *module* still receives an illegal property id (the
refusal test patches it after encoding). The scene record does not guess — it
refuses the frame and keeps its retained state untouched (unit-tested in
`src/desc.rs`).

## Limits / not proven

* **Not Susanoo's renderer.** The item text is the boundary's output, not a
  picture: no GPU, no texture upload, no `render.rs`, no deletion/atlas work.
* **Only `Sprite`.** Plane, Window, Tilemap and Viewport records, offscreen
  targets (`BEGIN_TARGET`/`SNAPSHOT`) and the tilemap `prepare`/`layers` path are
  not exercised — `../wasm-scene` covers a subset of Sprite's geometry only.
* **Placeholder assets.** The fixtures are text files hashed by the host; the
  bitmap size (64x48) is a descriptor the manifest *declares*. Nothing decodes a
  PNG or reloads a texture. The identity scheme is proven, not the re-creation.
* **No Android, emulator, device or CI run.** Host-only, by assignment.
* **One snapshot, one restore.** No chain of three processes, no second
  snapshot, no multi-fiber snapshot (the nested-fiber sharp edge is recorded in
  `../wasm-state/FRAMES.md` and untouched here).
* **Text is the guest→host channel** (`SUSANOO_FRAME {json}` on stdout), because
  the canonical-ABI return value is an `rb-abi-value` handle the host cannot read
  without more glue. The host→guest direction is real binary data in linear
  memory.
* **Deltas are per property, not per object.** A sprite that is never touched
  again sends no properties, and a seed rebuilds it from the manifest; a
  *missing* seed entry is a hard error, not a partial rebuild.
* **Determinism.** No clocks, randomness, `require` or filesystem reads exist in
  the guest, so the comparison is exact; snapshots themselves are still not
  bit-reproducible (Ruby's hash seed/GC timing), as in `../wasm-state`.
* **No timing.** Snapshot size (69.6 MiB of bare VM) and restore cost are not
  measured here either.

## Files

- `src/desc.rs` — the wire format, the cursor with bounds checks, 17 unit tests.
- `src/lib.rs` — retained records, deltas, the wasm exports and their checks.
- `src/main.rs` — native replay of description files (parity check).
- `game/engine_stub.rb` — frame yield, `Sprite` facade, host-owned ids.
- `game/scene_dialog.rb` — the dialog toy with the aliased hero.
- `host/scene_abi.mjs` — encoder, module wrapper, linear-memory checks.
- `host/rgss_frame.mjs` — the four modes, the manifest, the expectations.
- `check.sh` — gates, both builds, four processes, the three comparisons.
