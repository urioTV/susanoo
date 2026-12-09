# Cross-process Susanoo state from sandboxed Ruby — feasibility spike

Status: **experiment, one bounded work round; not wired into the app.**
Nothing outside this directory changes: no `crates/`, no Android, no host code.

## Question

Can a real Ruby/WASI program be stopped at an explicit host call, have its state
exported, be resumed in a **clean process** and produce the same next outputs —
without `Marshal` and without a native process dump?

## Short answer

- **Yes, at the host↔Ruby call boundary.** A real CRuby 3.4.1
  (`wasm32-wasi`, upstream ruby/ruby.wasm) keeps running after its whole linear
  memory is copied out, restored into a brand-new WebAssembly instance in a
  fresh process, and the program continues: a live `Fiber` continuation, object
  graph, globals and a post-restore `GC.start` all survive. Two
  snapshot/restore cycles reproduce a single-process control run byte for byte.
- **No, mid-stack inside a WASI host call, with the prebuilt upstream binary.**
  The binary is asyncified with `--pass-arg=asyncify-ignore-imports`, so a
  host-initiated `asyncify_start_unwind` made from inside `fd_write` finds no
  unwind check after the imported call, saves no stack frame and traps
  (`RuntimeError: unreachable`). See *Blocker* below.
- `Fiber.yield` is not a host-visible pause *by itself*: when a fiber yields
  while a host call is in flight, the module unwinds and rewinds internally
  inside the `rb-eval-string-protect` call. A yield the host itself asks for by
  resuming a guest fiber does return to the host — that is the separate, proven
  seam in **[`FRAMES.md`](FRAMES.md)**: an RGSS-shaped loop with
  `Graphics.update` = `Fiber.yield`, stepped once per frame by the host, saved
  and restored across processes.

## What runs

| piece | version | licence |
| --- | --- | --- |
| Ruby (`ruby+stdlib.wasm`) | 3.4.1, `wasm32-wasi`, from upstream `ruby/ruby.wasm` | Ruby licence / BSD-2-Clause |
| JS ABI glue | `@ruby/wasm-wasi@2.10.1` | MIT |
| WASI shim | `@bjorn3/browser_wasi_shim@0.4.2` | MIT OR Apache-2.0 |

The wasm binary is **downloaded at run time** into `/tmp/susanoo-wasm-state`
and is never committed. No mkxp-z Android-fork code and no Lidor/white-axe code
is used; the pinned binary is the upstream CRuby WASI build.

## Reproduce

```sh
tests/experimental/wasm-state/run.sh        # this probe: cross-process state
tests/experimental/wasm-state/run-frames.sh # FRAMES.md: frame yield per eval
```

- Both share `bootstrap.sh` and one cache, so the download happens once.
- Needs network for `npm pack` / `npm install` (about 30 MB, cached under
  `$SPIKE_ROOT`, default `/tmp/susanoo-wasm-state`).
- Uses `nix shell nixpkgs#nodejs --option builders ''` if `node` is not on PATH.
- Runtime after the download: a few seconds on the desktop host (both probes).
- Artefacts: `/tmp/susanoo-wasm-state/out/` (`snapshot-*.mem`, `snapshot-*.json`,
  per-mode stdout, `midstack.log`) and `/tmp/susanoo-wasm-state/out-frames/`
  (`frames-*.mem`, `nested-*.mem`, per-mode stdout).

## What the probe does

Four **separate Node processes**, sharing only a raw memory image on disk:

1. `snapshot1` — boot Ruby, run stage 1 (build an object, a global array, a
   `Fiber` that has yielded once), then *return to the host* at the
   `rb-eval-string-protect` boundary and copy the whole linear memory
   (1113 pages / 69.5 MiB after Ruby's boot).
2. `resume2` — a fresh process: compile the same wasm, instantiate it, run the
   reactor's `_initialize` as usual, grow memory to the snapshot size, copy the
   bytes over it, then call the same canonical-ABI export with **new Ruby
   source** for stage 2. Stage 2 forces `GC.start`, resumes the fiber
   (`fib=5`), appends to the global array and mutates the object; then the
   process snapshots again.
3. `resume3` — a fresh process restoring the second snapshot: `GC.start`,
   resume the same fiber again (`fib=7`), print the accumulated state.
4. `control` — stages 1, 2 and 3 in one process.

`stage1.out + stage2.out + stage3.out` must equal `control.out`; `run.sh`
checks it with `diff`.

The only state exported is **guest linear memory** plus a stamp (wasm SHA-256,
page count, Ruby version, module import/export counts). No Ruby object is
serialised; the Ruby source of later stages is ordinary new source, not a
continuation encoded by the harness.

## What is *not* in the snapshot, and why that is enough here

The module has exactly three mutable globals — the wasm stack pointer
(`i32.const 16777216`, stack-first layout), the asyncify state and the asyncify
data pointer — and **none of them is exported**. At a host-boundary stop the
wasm stack is empty (the stack pointer is back at its entry value) and the
asyncify state is `0`, so a fresh instantiation reproduces them exactly. The
single funcref table (8776 entries, min == max, one active element segment) is
static: the module contains no `table.set`, `table.grow`, `elem.drop`,
`memory.init` or `data.drop`. That is why memory-only snapshotting works for
*this* boundary, and it is exactly why a mid-stack snapshot could not: it would
have to restore the stack pointer and the asyncify state/data as well.

Host state that is deliberately not covered: the WASI fd table (only stdout and
stderr are used here), the JS-side `rb-abi-value` registries (unused by this
program), clocks and `random_get`.

Re-check the static facts with the pinned binary from `$SPIKE_ROOT`:

```sh
nix shell nixpkgs#wasm-tools --option builders '' -c bash -c '
  wasm-tools objdump "$RUBY_WASM" | head -20          # 3 globals, 1 table, 1 memory
  wasm-tools print "$RUBY_WASM" > /tmp/ruby.wat
  grep -n "(global " /tmp/ruby.wat                    # stack ptr, asyncify state/data
  grep -n "(table " /tmp/ruby.wat                     # 8776 8776 funcref: cannot grow
  grep -c "table.set\|table.grow\|elem.drop\|memory.init\|data.drop" /tmp/ruby.wat  # 0
'
```

## Blocker: pausing mid-stack at a WASI host call

`midstack.mjs` (run by `run.sh`) triggers `asyncify_start_unwind` from inside
`fd_write` and observes:

```
[host] asyncify_state=1
[probe] trap: RuntimeError: unreachable
[probe] asyncify saved stack bytes=0
```

with the build flag quoted from the `RbConfig` blob embedded in the module:

```
wasmoptflags=-O3 -g --pass-arg=asyncify-ignore-imports
```

With that flag Binaryen inserts no "unwinding?" check after calls to imported
host functions, so the guest keeps executing in the UNWINDING state until an
instrumented function entry hits asyncify's `unreachable` trap; no frame is
ever saved. The same applies to `Fiber.yield`: the module's `RB_WASM_LIB_RT`
loop calls `asyncify_stop_unwind` / `asyncify_start_rewind` itself and the host
never sees a suspended stack.

Unblocking mid-stack suspension would need a CRuby 3.4 `wasm32-wasi` build whose
Asyncify instruments imported calls (drop `asyncify-ignore-imports`), plus
explicit restore of the stack pointer and asyncify globals. That is a separate,
larger project (wasi-sdk 22 + binaryen + a full Ruby build) and was **not**
attempted inside this timebox.

## Limitations

- Not integrated with Susanoo: no RGSS class, no renderer, no android code is
  exercised. It is a pure host-side probe of Ruby/VM state.
- Snapshot images are **not bit-reproducible between runs** (Ruby's random hash
  seed and allocation/GC timing differ): two runs of the same stage produce
  different memory SHA-256 with identical output. Snapshots therefore need a
  compatibility stamp (wasm hash + Ruby version + page count), and cannot be
  content-addressed or deduplicated by hash.
- Whole-memory copy, 69.5 MiB per snapshot for a bare VM; no dirty-page or
  incremental scheme, no compression was attempted. Restore (memory copy +
  compile) took ~0.3 s inside an already warm JS runtime; module compilation is
  not included.
- Only stdout/stderr WASI descriptors were exercised. Files, preopens, paths,
  clocks, `random_get` and the JS ABI resource registries are host state and
  would each need an explicit restore policy.
- Only a single suspended `Fiber` was exercised (plus nested `deep`/`deep2`
  calls in the *current* stage). Fibers suspended inside another fiber switch,
  `setjmp` unwinds, GC stack-scan unwinds and threads (none exist on
  `wasm32-wasi`) were not tested.
- Only "same next outputs" is checked — no timing, save-file, or golden-image
  claims.
- Not tested on the emulator or a device: host-only by assignment.

## Recommendation: next integration seam for Susanoo

Take the boundary this spike proves — the host↔Ruby return between engine
frames, when the Ruby stack is quiescent — and make the **host** own everything
that is not in Ruby's linear memory:

1. **Host-owned resource identities.** Every RGSS-visible resource (bitmap,
   font, tileset atlas, audio source, file handle, viewport snapshot) must have
   a stable host-side identity: a resource id plus its descriptor (game-relative
   path, resource generation/epoch, RGSS version, font descriptor, atlas
   version), never a GPU/Vulkan handle and never a JS or Rust pointer. Guest
   memory then holds only those ids; the renderer resolves ids to device
   objects each frame. On restore the host re-resolves every id: reuse if the
   descriptor still matches, otherwise rebuild (reload from the game folder into
   Susanoo's data dir, re-upload the texture, reopen the audio).
2. **Snapshot manifest.** `{format_version, engine_build, wasm_sha256,
   ruby_version, rgss_version, mem_pages, resource_table (id -> descriptor),
   clock/random policy}`. Refuse to restore a snapshot whose engine or wasm
   hash differs. Never treat a snapshot as trusted input.
3. **Restore order.** create instance and host surfaces → restore guest memory
   → reconcile the resource table (rebuild what is missing) → resume the guest
   through `rb-eval-string-protect`/`rb-funcallv-protect` and continue the frame
   sequencer. The guest must never observe a stale host id.
4. **Seam rule.** Snapshot only between frames, never inside a Ruby callback
   into the host — the same rule as the project's existing "never let Rust call
   back into a frame that may raise". Mid-frame suspension is the separate,
   larger project described above; it should not gate this seam.
5. **Determinism after restore.** Do not rely on bit-identical memory; re-seed
   clocks/random explicitly and verify behaviour with the existing golden
   scenes.
6. **Size/format work later.** 70 MiB per bare VM is the baseline; zero-page
   elision and compression are the obvious next steps, but only once the
   resource table and manifest exist.

## Follow-up: the frame seam, proven end to end in `FRAMES.md`

This probe only shows *state* survives. The next spike in this directory takes
the boundary above and makes it the engine's frame boundary: `Graphics.update`
implemented as a guest-side `Fiber.yield` inside an unmodified RGSS loop, one
host `rb-eval-string-protect` step per frame, snapshots taken at a dialog frame
and at a battle frame, restored in fresh processes with the host-owned resource
table and manifest, plus a nested-fiber probe. See **[`FRAMES.md`](FRAMES.md)**
and run `tests/experimental/wasm-state/run-frames.sh`.
