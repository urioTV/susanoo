# Explicit frame yield from an RGSS-shaped loop in a Ruby Fiber

Status: **experiment, one bounded work round; not wired into the app.**
Everything here is inside `tests/experimental/wasm-state`: no `crates/`, no
Android, no host code, no product or CI change. It builds on the earlier
`README.md` probe in this directory (cross-process state without `Marshal`) and
uses the same pinned, downloaded-at-run-time upstream CRuby 3.4.1
(`wasm32-wasi`, `ruby/ruby.wasm`); nothing is vendored.

## Question

Can the engine's frame boundary be an **explicit yield made by the guest**
(`Graphics.update` implemented as `Fiber.yield`), inside an ordinary RGSS loop
that is not rewritten — so that the host simply steps the game once per frame
with `rb-eval-string-protect` — and can such a game be saved at the boundary of
a dialog frame and of a battle frame, restored into a **fresh process**, and
continue with the same frames, the same pending Ruby locals and the same
`rescue`/`ensure` behaviour as a one-process control?

## Short answer

- **Yes.** A guest-side `Fiber.yield` in `Graphics.update` returns control to the
  host at the `rb-eval-string-protect` boundary, with the game suspended several
  frames deep (`main` → `update` → `battle` → `Graphics.update`). No host
  unwind, no asyncify flag change, no rewrite of the game loop.
- **One host step = one frame.** Each step is a fresh, one-line program
  (`Susanoo.step([:C])`) handed to `rb-eval-string-protect`; the value passed to
  the eval is the input of the frame the guest runs next, delivered as the
  return value of `Fiber.yield`.
- **Two snapshots, two restores, byte-identical output.** Snapshot A is taken
  with a message window open at line 2 of 3; snapshot B inside battle round 2
  with a `begin/rescue/ensure` region and its locals live. Restoring each into a
  fresh process and running the remaining frames reproduces the one-process
  control run byte for byte — including an `Interrupt` raised *after* the second
  restore, which is caught by the `rescue` and passes through the `ensure` of the
  region that was created two processes earlier.
- **Pending locals really are the restored ones**, not re-derived: the frame
  record shows the battle local `round` going 1 → 2 in the second process, and
  the `rescue` message printed in the third process is
  `aborted in round 2` — a string built from that restored local.
- **Bonus, host-owned resource identity:** the guest holds only integer resource
  ids that the *host* assigned and pinned to content hashes; the host manifest
  travels in the snapshot metadata and is re-resolved on restore. A changed
  resource makes the restore be refused.
- **Bonus, nested fiber:** a second Ruby fiber suspended in the same snapshot is
  restored too, but a frame yield made *inside* a nested fiber never reaches the
  host. See *Nested fiber* below — that is the one sharp edge found.

What this does **not** show: any integration with Susanoo (the "engine" below is
a Ruby stand-in, the frame result travels over stdout, there is no renderer), and
no device/emulator run.

## The seam

Three guest files, one host script:

| piece | who owns it | role |
| --- | --- | --- |
| `game/engine_stub.rb` | stand-in for Rust (`susanoo-app`/`susanoo-ruby`) | `Graphics.update` = `Fiber.yield`; input module; resource ids; the driver the host calls |
| `game/rgss_game.rb` | the game | ordinary RGSS main loop, message window, battle with `rescue`/`ensure` |
| `game/rgss_cutscene.rb` | the game | the nested-fiber fixture |
| `frame_yield.mjs`, `nested_fiber.mjs` | the host | boot, one eval per frame, snapshot/restore, manifest checks |
| `ruby_abi.mjs` | the host | the canonical-ABI `rb-eval-string-protect` call and memory copy |

The whole frame-boundary mechanism is four lines:

```ruby
# game/engine_stub.rb:38
def update
  @frame += 1
  record = Frame.record          # the engine's frame result for this boundary
  Frame.emit(record)             # probe: printed; product: read by the host
  @pending = Fiber.yield(record) # <- the suspension, created by the guest
  @pending = [] unless @pending.is_a?(Array)
end
```

and the game keeps the textbook loop (`game/rgss_game.rb:83`):

```ruby
def main
  loop do
    Graphics.update   # frame: yields to the host, comes back with input
    Input.update
    update
    break if $scene != self
  end
end
```

The host's frame step is the entire "frontend" (`ruby_abi.mjs:stepSource`):

```js
// one fresh program per frame, through rb-eval-string-protect
`Susanoo.step([${keys.map((k) => `:${k}`).join(", ")}])`
```

Why this avoids the blocker recorded in `README.md`: that blocker is a
**host-initiated** `asyncify_start_unwind` inside a WASI import
(`--pass-arg=asyncify-ignore-imports` saves no frame there). Here the host never
unwinds a guest stack. It *enters* the guest with an ordinary eval; the guest
suspends its own fiber; the eval returns with the wasm stack empty and
`asyncify_state == 0` (recorded in every snapshot manifest). Memory-only
snapshotting is therefore valid at this point, exactly as in the earlier probe.

The input channel is the resume value, so no host callback is needed at the
boundary — the host writes the frame's input when it starts the frame, and reads
the frame's result from the boundary. (In the probe the result is printed as
`FRAME {...}` because the low-level ABI's return value is an `rb-abi-value`
handle the host cannot read without more glue; a real port reads it through its
own host API.)

## Reproduce

```sh
tests/experimental/wasm-state/run-frames.sh
```

- Shares `$SPIKE_ROOT` (default `/tmp/susanoo-wasm-state`), `bootstrap.sh` and
  the cached 30 MB upstream `ruby+stdlib.wasm` with `run.sh`; the first run needs
  network, later runs take ~3 s on the desktop host.
- Artefacts in `$SPIKE_ROOT/out-frames`: `frames-a.{mem,json}`,
  `frames-b.{mem,json}`, `nested-a.{mem,json}`, per-process stdout/logs.
- Fixture resources are created under `$SPIKE_ROOT/fixtures` (placeholder bytes,
  RGSS-shaped keys). Nothing is written into the repository.

## What the probe does

Twelve frames, one host step each. `keys` is what the host hands the fiber for
the frame it runs; the guest's `Input.trigger?` reads it.

| step | keys | what happens |
| --- | --- | --- |
| 1 | `[]` | boot; the loop reaches frame 1 |
| 2 | `none` | idle |
| 3 | `C` | message window opens (line 0) |
| 4 | `C` | line 1 |
| 5 | `C` | line 2 → **snapshot A**: dialog open, one line left |
| 6 | `C` | last line: window closes |
| 7 | `B` | battle round 1 (`hp` 60 → 45) |
| 8 | `none` | battle round 2 (`hp` 25) → **snapshot B**, locals `round`/`log` live |
| 9 | `ABORT` | `raise Interrupt` → `rescue` + `ensure` of the pre-snapshot region |
| 10 | `none` | back in the main loop |
| 11 | `C` | dialog again |
| 12 | `C` | line 1 (end) |

Processes (each a separate `node`, sharing only the memory image and the host
manifest):

1. `control` — steps 1..12 in one process (the reference).
2. `save1` — steps 1..5, snapshot `frames-a`.
3. `resume2` — restore `frames-a` in a fresh process, `GC.start`, steps 6..8,
   snapshot `frames-b`.
4. `resume3` — restore `frames-b` in a fresh process, `GC.start`, steps 9..12.
5. `restore-stale` — a fresh process that refuses `frames-a` after a pinned
   resource changed.

`stage1.out + stage2.out + stage3.out` must equal `control.out` (`run-frames.sh`
diffs them), and each process additionally asserts, per frame, that

- exactly one boundary was produced per step, numbered `frame == step`;
- the keys in the record are the keys the host sent for that frame;
- the record's non-empty Ruby backtrace names the suspended RGSS frames;
- the game state equals the expected state for that boundary (`hp`,
  `dialog`/`dialog_index`, `battle_round`, `battle_log`, `shown`);
- the resource ids the guest still holds are the ones the snapshot recorded.

## Evidence

The `control` frame table (`$SPIKE_ROOT/out-frames/control.out`), trimmed to the
fields above; the full records also carry `"fiber"` and `"stack"`:

```
frame  keys       hp  dialog  round  stack (innermost first, game frames only)
1      []         60  closed/0  0    Graphics.update <- block in Scene_Map#main
2      ["none"]   60  closed/0  0    Graphics.update <- block in Scene_Map#main
3      ["C"]      60  open/0    0    Graphics.update <- block in Scene_Map#main
4      ["C"]      60  open/1    0    Graphics.update <- block in Scene_Map#main
5      ["C"]      60  open/2    0    Graphics.update <- block in Scene_Map#main   <- snapshot A
6      ["C"]      60  closed/3  0    Graphics.update <- block in Scene_Map#main
7      ["B"]      45  closed/3  1    Graphics.update <- Scene_Map#battle <- Scene_Map#update
8      ["none"]   25  closed/3  2    Graphics.update <- Scene_Map#battle <- Scene_Map#update  <- snapshot B
9      ["ABORT"]  25  closed/3  2    Graphics.update <- block in Scene_Map#main
10     ["none"]   25  closed/3  2    Graphics.update <- block in Scene_Map#main
11     ["C"]      25  open/0    2    Graphics.update <- block in Scene_Map#main
12     ["C"]      25  open/1    2    Graphics.update <- block in Scene_Map#main
```

The suspended stack is real and named: `game/engine_stub.rb:40:in 'Graphics.update'`
under `game/rgss_game.rb:117:in 'Scene_Map#battle'` under
`game/rgss_game.rb:96:in 'Scene_Map#update'` under
`game/rgss_game.rb:85:in 'block in Scene_Map#main'` under `Kernel#loop`.

Frame 9's `shown` — produced in `resume3`, i.e. two processes after the
`begin`/`rescue`/`ensure` region was entered, and after a `GC.start`:

```
["dialog_closed",
 "rescue:aborted in round 2",
 "ensure:battle(round1,round2)hp=25",
 "battle_returned"]
```

`aborted in round 2` is built by `rgss_game.rb:119` from the local `round` that
was suspended at frame 8 in the second process; `log.join(',')` in the `ensure`
uses the other suspended local.

Snapshot sizes and the boundary state (from `frames-a.json` / `frames-b.json`):

```
memPages 1114  (= 73 007 104 bytes, 69.6 MiB)  asyncifyState 0  formatVersion 1
```

## Bonus: host-owned resource ids and a manifest in the host process

- The host scans the fixture directory, sorts the game-relative keys, assigns
  `1..n`, and pins each id to `{kind, bytes, sha256, generation}`. It hands the
  guest only the `key → id` table at boot (`SUSANOO_RESOURCE_TABLE`); the guest's
  `Bitmap.new("Graphics/Windowskin")` resolves to an integer and stores nothing
  else. An unknown key raises, so the manifest is authoritative.
- The full resource table is written into the snapshot metadata, next to
  `{format_version, wasm sha256, Ruby version, page count, mem sha256, asyncify
  state, step, suspend description}`.
- On restore the fresh process re-resolves every id against the files on disk
  before touching guest memory, and asserts that the ids the restored guest still
  holds are the ones recorded. Log excerpt (`frame_yield-resume2.log`):

```
[host] resource id 1 -> Audio/BGM/Field (ogg, 21 B, sha256=9571c9e24663..., generation 1)
[host] resource id 2 -> Graphics/Tilesets/Field (png, 25 B, sha256=da3f8a06c625..., generation 1)
[host] resource id 3 -> Graphics/Windowskin (png, 22 B, sha256=461f74e483c1..., generation 1)
[host] restore frames-a: 73007104 bytes into a fresh instance
```

- Negative test (`restore-stale`), snapshot unchanged but one fixture byte
  changed:

```
HOST-REFUSED refusing to restore: id 1 (Audio/BGM/Field): sha256 changed
```

The guest held ids 2 and 3; id 1 is in the manifest but unused, which is the
point — the id space belongs to the host, not to first-seen order in the guest.
The bytes in the fixtures are placeholders: this proves the *identity scheme*,
not that a real bitmap, tileset atlas or audio source can be re-created.

## Bonus: nested fiber — does an automatic render yield reach the host?

No. `Fiber.yield` returns to *whichever fiber resumed the current one*, so a
frame yield made inside a fiber that the guest itself resumed never becomes a
host boundary.

`game/rgss_cutscene.rb` runs the ordinary loop on the host's fiber **and** a
4-round cutscene on a second fiber that `Scene_Map#update` resumes. Both call
`Graphics.update`. Six host steps, ten guest frames:

```
HOST-VIEW step=1 frame=1  step=2 frame=3  step=3 frame=5
HOST-VIEW step=4 frame=7  step=5 frame=9  step=6 frame=10
guest frames: 1..10, of which 2, 4, 6, 8 have "fiber": "nested"
```

The cutscene's frames ran (its log advances `round1 → resumed4 → done`) but the
host only ever got boundaries 1, 3, 5, 7, 9, 10. Frames 2, 4, 6, 8 were made
while the host was still inside step *k* and were coalesced into the next outer
boundary. In a product that rendered inside `Graphics.update` they would be
dropped silently; at minimum they are invisible to the frame sequencer, so
presentation, frame pacing and "one snapshot per boundary" all depend on the
yielding fiber being the one the host resumed.

The snapshot `nested-a` is taken after step 2, when **two fibers are suspended**
in the same memory image (the outer one at its frame-3 yield, the cutscene at its
frame-2 yield). Restoring it in a fresh process, `GC.start`, and running steps
3..6 reproduces the control byte for byte, so `Fiber` stacks nested one inside
another are part of what a memory snapshot carries.

## Limits / not proven

- No Susanoo code: the "engine" is Ruby, there is no renderer, no scene records,
  no device. The frame result crosses to the host through stdout because the
  probe does not implement the canonical-ABI handle side; a real port needs that
  read path (or a host API on the same eval).
- Host-only: nothing was run on the emulator, a device, Android or in CI.
- Snapshot images are not bit-reproducible (Ruby's hash seed and GC timing
  differ); `memSha256` differs between runs with identical output, so snapshots
  need the manifest stamp and cannot be content-addressed.
- 69.6 MiB of bare VM per snapshot, whole-memory copy, no compression, no dirty
  pages, no compression time measured.
- Only stdout/stderr WASI descriptors are used. Files, preopens, clocks,
  `random_get` and the JS ABI registries are host state with no restore policy
  here. All guest code is `eval`'d from strings; nothing is `require`d from a
  WASI filesystem.
- Input is a simplified RGSS: the host's step value *is* the frame's key set;
  real `Input.trigger?` semantics (edge detection, repeat, gamepad axes) are not
  modelled.
- The probe never finishes the scene (`fiber_alive` stays true); scene changes,
  `SystemExit`/`Reset` values and error paths of a dying game are not tested.
- Nothing was measured about frame cost: each step is a separate
  `rb-eval-string-protect` call plus a global `$scene` read; the probe makes no
  timing claim.
- GC was exercised only as `GC.start` at the restore boundary; no compaction,
  no `ObjectSpace` walking.

## Blockers to check before porting the bindings

1. **Frame result path.** `Graphics.update` must hand the frame data to the host
   before it yields. Two shapes to verify against the real ABI: (a) the guest
   yields a record and the host reads it from the `rb-eval-string-protect`
   return value (needs `rb-abi-value` accessors or a return buffer in the
   binding); (b) the guest calls a host function that *returns before* the
   yield. Shape (b) is safe today; a host call that suspends is the recorded
   blocker.
2. **Ownership of the loop fiber.** The host must be the one that resumes the
   fiber the game loop runs on, and `Graphics.update` must not be reachable from
   a fiber the guest resumed (nested-fiber result above). The port needs a rule
   and a runtime check, or a frame counter that the host validates every step.
3. **Mid-frame host calls stay forbidden.** The `asyncify-ignore-imports` blocker
   in `README.md` is unchanged: any suspend inside a WASI import (file read,
   clock, audio, render callback) still traps.
4. **Resource identity end to end.** The manifest here pins content hashes for
   placeholder files. The port has to name GPU objects, audio sources, fonts and
   tileset atlases, reload them from the game folder into Susanoo's data
   directory, and handle a *missing* asset (refuse? rebuild? both are untested).
5. **Input plumbing.** The input of a frame arrives as the resume value. If the
   engine instead polls input from the host after the boundary, the semantics
   change and the "input belongs to the frame" invariant that the probe asserts
   is lost.
6. **Determinism after restore.** Nothing here re-seeds clocks, `Random` or the
   hash seed; goldens would have to be re-run per restore, or those sources
   made explicit.
7. **Snapshot size and format.** 69.6 MiB, uncompressed, whole memory. A
   production save needs dirty pages or compression, and a validated
   `formatVersion` (present but only ever `1`).

## Files

- `game/engine_stub.rb` — `Graphics.update` as `Fiber.yield`, `Input`, resource
  ids, `Susanoo.start/step`.
- `game/rgss_game.rb` — the RGSS-shaped game (dialog, battle, `rescue`/`ensure`).
- `game/rgss_cutscene.rb` — the nested-fiber fixture.
- `ruby_abi.mjs` — canonical-ABI eval, stdout capture, memory snapshot/restore.
- `frame_yield.mjs` — the 12-frame probe, the manifests, the checks.
- `nested_fiber.mjs` — the nested-fiber probe.
- `bootstrap.sh` — the shared download/cache bootstrap (also used by `run.sh`).
- `run-frames.sh` — runs everything above and diffs the results.
