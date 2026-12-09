# A native Rust host for the Ruby/WASI reactor — second feasibility spike

Status: **experiment, one bounded work round; not wired into the app.**
Nothing outside this directory changes: no `crates/`, no Android, no APK, no
product or CI configuration. It reuses the guest fixture of
[`../wasm-state`](../wasm-state/README.md) — the same pinned upstream CRuby 3.4
`wasm32-wasi` build, the same RGSS-shaped game, the same frame schedule — and
replaces the **host**, not the guest.

## Question

The first probes answered the state question with a JavaScript host
(`@ruby/wasm-wasi` + `@bjorn3/browser_wasi_shim` under Node). Node is not
available in an Android app, so the host has to be Rust. Two things had to be
shown before any product work:

1. Which WebAssembly runtime can host this module **in-process**, on
   `x86_64`/`arm64` Android, with WASI preview 1 from a library and a licence the
   repository accepts — and can it be chosen on capability rather than taste?
2. Does the frame seam survive when the host is a Rust binary? Concretely: boot
   the pinned reactor, drive the frame fixture one `rb-eval-string-protect` per
   frame, snapshot at a dialog frame and at a battle frame, and continue in a
   **fresh native process** with the same output as a one-process control.

Both are answered below, with the failing stages named where something is not
proven.

## Short answer

- **`wasmi` 2.0.5 + `wasmi_wasi` 2.0.5** is the runtime this probe implements: a
  pure-Rust interpreter with no JIT, WASI preview 1 from `wasi-common` (the same
  crate Wasmtime uses), MIT/Apache-2.0 + Apache-2.0 WITH LLVM-exception, and it
  cross-compiles for `aarch64-linux-android` and `x86_64-linux-android` with only
  `libc.so` and `libdl.so` in `DT_NEEDED`. See *The runtime decision*.
- **The frame seam survives the host change.** 12 frames driven from Rust, two
  cross-process restores, byte-identical to the one-process control — and
  byte-identical to the **Node host's** output for the same fixture. Ruby 3.4.1
  boots in the interpreter in ~1.3 s on this desktop.
- **The frame record crosses the canonical ABI, natively.** The JavaScript probe
  could only print the record (`FRAME {...}` on stdout) because its low-level ABI
  layer does not read the returned `rb-abi-value`. This host reads it with
  `rstring-ptr` + `cabi_post_rstring-ptr` and asserts the value is the same hash
  the guest printed — the frame result path is no longer a probe artefact.
- **No WASI shim.** All 35 `wasi_snapshot_preview1` imports come from
  `wasi-common`; the 21 `rb-js-abi-host` imports of the `js` extension are
  linked as stubs that trap and record the call, and the fixture never reaches
  one (`js-bridge calls []`).
- **Android: compiles, not run.** Both ABIs build and link; nothing was
  installed, pushed or executed (the assignment forbade adb and the emulator).
  "Builds for arm64/x86_64 Android" and "runs on Android" are separate rows in
  *Evidence*.
- **Three real failures were found and are recorded** (NUL-terminated
  `ruby-init` argv, `reflect-get`'s core signature, `wasi-common`'s default
  features pulling Wasmtime). They are the kind of thing that costs a day in a
  product port, and each is now a comment at the place it matters.

## What runs

| piece | version | licence |
| --- | --- | --- |
| Ruby (`ruby+stdlib.wasm`) | 3.4.1, `wasm32-wasi`, upstream `ruby/ruby.wasm` | Ruby licence / BSD-2-Clause |
| `wasmi` (runtime) | 2.0.5 | MIT OR Apache-2.0 |
| `wasmi_wasi` (WASI preview 1 for wasmi) | 2.0.5 | MIT OR Apache-2.0 |
| `wasi-common` + `wiggle` (via `wasmi_wasi`) | 36.0.24 | Apache-2.0 WITH LLVM-exception |
| `base64`, `serde`, `serde_json`, `sha2` | current | MIT/Apache-2.0 |
| guest fixture (`game/*.rb`) | [`../wasm-state`](../wasm-state/) — read, not copied | GPL-3.0-or-later |

The wasm binary is **downloaded at run time** into `$SPIKE_ROOT` (default
`/tmp/susanoo-wasm-state`, the JavaScript probes' cache) with `curl`, checked
against a pinned sha256, and never committed. No Node is needed anywhere: no
`npm`, no `node_modules`, no JavaScript engine in the loop.

## The runtime decision

The requirements, in the order they can disqualify a candidate:

- **WASM features the pinned module uses.** From its `target_features` custom
  section: `mutable-globals`, `nontrapping-fptoint`, `bulk-memory`, `sign-ext`,
  `reference-types`, `multivalue`. No SIMD, no threads, no memory64, no
  function-references, no exception handling. Every candidate below supports
  that set.
- **WASI preview 1**, because the module imports 35 `wasi_snapshot_preview1`
  functions. A library must supply them; a hand-written shim is not acceptable.
- **In-process, no external process, no Node.** An Android app cannot start a
  helper runtime binary.
- **`x86_64` and `arm64` Android.**
- **Licence** against the repository's [`deny.toml`](../../../deny.toml)
  allow-list.

| candidate | features | WASI p1 | Android arm64/x86_64 | in-process | licence | verdict |
| --- | --- | --- | --- | --- | --- | --- |
| **`wasmi` 2.0.5** (interpreter, no JIT) | reference-types ≥ 0.24, multivalue, bulk-memory, sign-ext, nontrapping-fptoint | `wasmi_wasi` → `wasi-common` | **built here** for both triples, `libc`+`libdl` only | yes, plain Rust | MIT/Apache-2.0 | **chosen** |
| **Wasmtime 36** (Cranelift JIT) | complete | `wasmtime-wasi` preview1 (`WasiP1Ctx`) — same `wasi-common` | not built here; Wasmtime does not list Android as a supported target, and the JIT needs executable memory mappings | yes, but the JIT maps code pages `RW`→`RX` | Apache-2.0 WITH LLVM-exception | not chosen (risk, not a capability gap) |
| **Wasmtime AOT** (`wasmtime compile` → `.cwasm`) | complete | as above | as above — precompiled output is still machine code loaded by the JIT engine, so it removes *start-up compilation*, not executable memory | yes | as above | does not change the Android question |
| **Wasmtime + `pulley`** (its portable interpreter backend) | complete | as above | should build anywhere Wasmtime does; **untested** | yes | as above | the fallback if `wasmi` proves too slow and Wasmtime's JIT is unacceptable on Android |

Why `wasmi` and not Wasmtime, stated honestly: Wasmtime is **faster** (Cranelift
compiles the module and runs it near-native; `wasmi` interprets). It was not
rejected on features, WASI or licence. It was rejected on *predicted* Android
integration risk that this round could not settle: Wasmtime is not an official
Android target, and its execution model needs executable page mappings, which
Android app sandboxes make awkward even when `mprotect` is permitted. A probe
that cannot run the artifact on the device cannot tell "compiles" from "works", so
the interpreter — which needs no executable memory at all and whose
cross-compile is a plain `cargo build` — is the one this slice committed to. The
cost of that decision is measured below and is real (~3× boot time vs V8).

**What would change the answer:** a per-frame budget from a real game. If the
interpreter misses it, the next slice should build the same host on Wasmtime 36
and measure both on the emulator; the host code is almost all ABI and WASI, and
`wasmi`/Wasmtime differ mainly in instantiation and memory access, so the switch
is a crate swap worth a day, not an architecture change. Conversely `wasmi` stays
the only candidate if the JIT's executable memory turns out to be a problem on
the device.

## What the native host is

`src/host.rs` is the Rust stand-in for `@ruby/wasm-wasi`'s JavaScript glue:
instantiate the module, link imports, boot CRuby, hand it one program per frame,
copy memory for a snapshot.

| the guest exports | the host calls it for |
| --- | --- |
| `_initialize` | the reactor's constructor (runs `wasi_vfs` setup) |
| `ruby-init: func(args: list<string>) -> ()` | boot CRuby (the `vm.initialize` equivalent) |
| `rb-eval-string-protect: func(str: string) -> tuple<handle<rb-abi-value>, s32>` | one host step = one frame; `s32` is Ruby's `TAG_*` state (`6` = raise) |
| `rstring-ptr` + `cabi_post_rstring-ptr` | read the eval's return value back as a string (the frame record) |
| `cabi_realloc` | argument buffers, canonical-ABI style |
| `canonical_abi_drop_rb-abi-value`, `asyncify_get_state` | release the returned handle; record the asyncify state in the snapshot |

| the guest imports | the host supplies |
| --- | --- |
| `wasi_snapshot_preview1` (35 functions) | `wasmi_wasi::add_to_linker` → `wasi-common`, with `fd_write` on fd 1/2 captured into one buffer |
| `canonical_abi::resource_{new,get}_rb-abi-value`, `resource_drop_js-abi-value` | a small host-side table (never used by this fixture) |
| `rb-js-abi-host` (21 functions, the `js` extension) | **stubs that trap and record the call** — the JS bridge needs a JavaScript engine, which a native runtime deliberately has none of |

The stubs are the honest statement of a limitation, not a hiding place: the
module imports them unconditionally, so a host that cannot provide them can
still instantiate it, and the trap names the import if a game ever calls
`require "js"`.

### Three things the JavaScript glue did that a native host must do too

1. **`ruby-init` arguments are NUL-terminated.** `@ruby/wasm-wasi` appends the
   `\0` (`args.map((arg) => arg + "\0")`); the raw `ruby-init` builds a C `argv`.
   Without it the run fails with `ruby.wasm: unknown encoding name - UTF-8` and
   Ruby state `6`, i.e. a boot failure that looks like a broken build. The first
   symptom was an empty message, because Ruby's stdout is not line-buffered until
   the guest's own boot file sets `STDOUT.sync`, so the probe's wrapper flushes
   explicitly.
2. **`reflect-get`'s core signature is 4 parameters, not 3.** The WIT name
   (`target`, `property-key string`) suggests three; the variant return is passed
   through a return pointer, so the core import is `(i32, i32, i32, i32) -> ()`.
   `wasmi`'s typed linker refuses the mismatch at instantiation, which makes the
   import table self-checking — a good reason to link with types rather than
   by hand.
3. **`wasi-common`'s default features pull Wasmtime.** `wasi-common`'s default is
   `["trace_log", "wasmtime", "sync"]`, and `wiggle`'s default enables
   `wasmtime` too. Keeping only the interpreter is two `default-features = false`
   lines; without them the build links Wasmtime's custom-VM symbols and fails
   (`undefined symbol: wasmtime_longjmp`). Anyone building this later should not
   "simplify" those lines away.

## Results (desktop host, one process per mode)

| mode | what it proves |
| --- | --- |
| `probe` | boot: `ruby=3.4.1 platform=wasm32-wasi os=wasi`, 59 imports / 25 exports, `js-bridge calls []`, 1.3 s including module compilation |
| `control` | 12 host steps = 12 frames, every boundary checked (frame number, delivered keys, non-empty Ruby backtrace naming the suspended RGSS frames, `hp`/`dialog`/`battle_round`/`shown`/resource ids), and each record read over the canonical ABI equals the printed one |
| `save1` | steps 1–5, then snapshot `frames-a` (dialog open at line 2 of 3) |
| `resume2` | restore `frames-a` in a fresh process, `GC.start` (which has to scan the restored fiber stack and its rescue/ensure tags), steps 6–8, snapshot `frames-b` (battle round 2, `begin`/`rescue`/`ensure` live) |
| `resume3` | restore `frames-b` in a fresh process, `GC.start`, steps 9–12, including the `Interrupt` raised *after* the second restore and caught by the `rescue` of the region entered two processes earlier |
| `stale` | same snapshot, one pinned fixture byte changed: the host refuses before touching guest memory |

`stage1.out + stage2.out + stage3.out` is byte-identical to `control.out`
(`run.sh` diffs them), and `control.out` is byte-identical to the **Node host's**
`control.out` for the same fixture — two different hosts, same guest, same bytes.

Snapshot shape (both snapshots): `formatVersion 1`, 1114 memory pages =
73 007 104 bytes, `asyncifyState 0` (the boundary leaves the wasm stack empty, so
memory-only snapshots stay valid across hosts), `rubyVersion "3.4.1"`, the
resource manifest, and `resourceIdsHeldByGuest [2, 3]`.

Timing on this desktop (same fixture, three runs each, wall clock including
module load and Ruby boot):

| host | control (boot + 12 frames) |
| --- | --- |
| Node + V8 (JIT), `../wasm-state/frame_yield.mjs` | 0.45 s, 0.48 s, 0.60 s |
| **this host, `wasmi` (interpreter)** | 1.42 s, 1.43 s, 1.46 s |

That is ~3× the boot cost, and it says nothing about a real game's per-frame
cost: the fixture is twelve tiny evals. It is the number that decides whether the
interpreter is enough, so it should be the first thing a product slice measures.

## Android: compile, not runtime

`./android-cross.sh --release` cross-compiles the probe with the NDK (API 21):

```
aarch64-linux-android  Machine: AArch64    NEEDED libc.so, libdl.so   5 638 896 B
x86_64-linux-android   Machine: X86-64     NEEDED libc.so, libdl.so   5 446 944 B
```

That distinguishes two claims that are easy to conflate:

- **compiles and links for both Android ABIs** — proven, reproducible with the
  script above;
- **runs on Android** — **not checked**. This assignment forbade adb, the
  emulator and pushing, so no artifact of this probe was installed or executed
  anywhere. The runtime questions that remain open on a device are exactly the
  ones a compile cannot answer: interpreter speed on an ARM core, the 73 MiB guest
  memory plus snapshot on a device with a smaller heap budget, and wasm module
  compilation at start-up from an APK asset.

The absence of executable-memory needs is structural (an interpreter does not
map code pages), not measured on the device.

## If WASM replaced native execution

The end state under discussion is not "a second backend next to the native
engine" but a migration: after it, the game runs in the WebAssembly guest and the
native Ruby engine is gone. This probe deliberately has the shape that makes
that possible, and the points below are where a port could still end up
duplicating work or blocking the cutover.

**What stays single (and must, or the migration duplicates itself):**

- **One implementation of every RGSS class.** The classes stay Ruby — in this
  probe `Bitmap`, `Window_Message`, `Scene_Map` live in the guest fixture. The
  Rust host knows only *records* (what to draw) and *resource ids* (what to load),
  which is the boundary `docs/rust-engine.md` already draws for the native port.
  Nothing here re-implements an RGSS class in Rust.
- **One frame boundary.** `Graphics.update` is a guest-side `Fiber.yield`; the
  host's `rb-eval-string-protect` resumes it. That is the same shape as the
  product's frame sequencer, so the migration changes *who executes the loop*,
  not how the frontend talks to it.
- **One save path.** A snapshot is guest linear memory plus a host manifest
  (format version, wasm hash, Ruby version, page count, asyncify state, resource
  descriptors). It is plain Rust and travels with the snapshot; it does not
  depend on the JS host.

**Approaches that would force duplication or block the cutover — avoid them:**

1. **Keeping native execution as a permanent optional backend.** Two Rubies, two
   host surfaces, two answers to "can this be saved mid-frame". If WASM is the
   destination, the cutover commit should replace the native path, not add a
   switch; a temporary switch during development is fine, a permanent one is not.
2. **Porting the RGSS classes to Rust "for performance" while the WASM path runs
   the Ruby ones.** That is the same class written twice, diverging from the first
   day. Speed has to come from the runtime (Wasmtime/pulley), not from a second
   implementation.
3. **Depending on the `js` extension.** `rb-js-abi-host` is a JavaScript engine
   behind 21 imports. A product that needs it needs Node or a JS engine in the
   APK; that both blocks the Android cutover and duplicates the host. The stubs in
   `src/host.rs` are the boundary: they trap with the import's name.
4. **A host-side continuation/save format tied to the host language.** The
   snapshot has to be a documented byte format from the start (it already carries
   `formatVersion`), or a future host cannot read an old save.

**Blockers that would prevent the cutover, carried over from the sibling probe:**

- **A host call cannot suspend inside a WASI import.** The pinned module is
  asyncified with `--pass-arg=asyncify-ignore-imports`, so a host-initiated unwind
  inside `fd_write` (or any import) saves no frame and traps. Consequence for the
  product: rendering, audio, input and file access must be **data at the frame
  boundary**, never a callback into the engine mid-frame — which is the same rule
  the native port already has ("never let Rust call back into a frame that may
  raise"). Lifting it would need a Ruby build with imported calls instrumented and
  explicit stack-pointer/asyncify restore: a separate, larger project.
- **No ambient filesystem.** WASI has no `chdir`/ambient paths; the game folder
  must be exposed deliberately. This probe's answer — host-assigned resource ids
  with content hashes, re-resolved on restore — is also the answer to "never write
  into a game folder".
- **Interpreter speed and VM memory.** ~3× boot cost vs a JIT and 73 MiB of bare
  VM linear memory (plus 73 MiB per snapshot, uncompressed, whole-memory). Both
  need a device measurement before the migration is committed to; neither is
  affected by anything in this probe's host code.
- **No native extensions.** Any C/C++ library the engine needs today either
  becomes Ruby, becomes a host call at the boundary, or blocks the cutover.

## Reproduce

```sh
tests/experimental/wasm-rust-host/run.sh          # the whole probe
tests/experimental/wasm-rust-host/run.sh --quick  # build + one control run
tests/experimental/wasm-rust-host/android-cross.sh --release   # compile check
```

- `run.sh` re-enters `nix develop .#rust` when the shell has no devshell cargo or
  C compiler; it needs network only the first time (30 MB pinned tarball). It
  never starts Node.
- Artefacts: `$SPIKE_ROOT/out-rust/` — `control.out`, `stage{1,2,3}.out`,
  `chain.out`, `frames-a.{mem,json}`, `frames-b.{mem,json}`, `stale.out`, and a
  per-mode `host-<mode>.log` on stderr.
- `$SPIKE_ROOT/fixtures/` holds the placeholder resources (same keys, bytes and
  layout as the JavaScript probe's), so both hosts can be compared on one
  directory. Nothing is written into the repository.
- Gates used for this commit: `cargo fmt --all --check`,
  `cargo clippy --all-targets -- -D warnings`, and `cargo deny --config
  ../../../deny.toml check` (advisories/bans/licenses/sources all ok).

## Files

- `src/host.rs` — the guest: `wasmi` engine and linker, WASI from
  `wasi-common`, stdout capture, the canonical-ABI calls, snapshot/restore.
- `src/manifest.rs` — the resource manifest: scanning, content pins, re-resolve.
- `src/frames.rs` — the schedule and the per-boundary expectations (ported from
  `../wasm-state/frame_yield.mjs`, so both hosts assert the same state).
- `src/main.rs` — the modes (`probe`, `debug`, `control`, `save1`, `resume2`,
  `resume3`, `stale`).
- `run.sh` — build, run every mode in its own process, diff, cross-check Node's
  output when it is already there.
- `android-cross.sh` — NDK cross-compile for `aarch64` and `x86_64`.
- `game/` — **not here**: the guest Ruby is `../wasm-state/game/*.rb`, read in
  place, so the fixture cannot drift between the two probes.

## Limits / not proven

- **Not on Android at runtime** (see *Android: compile, not runtime*), and not on
  an emulator: no adb, no push, no install.
- **No product code.** No RGSS class, no renderer, no scene records, no device
  object, no audio. The "engine" is the Ruby stand-in, and the frame record is a
  Ruby hash.
- **The `js` extension is stubbed, not implemented.** Any game code that touches
  `JS.*` traps; that is the honest state of a native host today.
- **Timing is boot-dominated and desktop-only.** Twelve tiny evals do not model a
  frame; no frame budget, no GC pause measurement, no ARM core.
- **Snapshots are not bit-reproducible** (Ruby's hash seed and GC timing differ
  between runs; two runs of one stage differ in `memSha256` while the output is
  identical). They are stamped, not content-addressed.
- **Whole-memory snapshots only**: 73 007 104 bytes, uncompressed, no dirty pages,
  no compression attempt.
- **Only stdout/stderr WASI descriptors are used.** Files, preopens, clocks,
  `random_get` and the WASI fd table are host state with no restore policy here —
  the guest's stdlib comes from the packed `wasi_vfs`, not from the host.
- **One suspended `Fiber`, no nested fibers** (the nested-fiber and cutscene
  fixtures stayed in the JavaScript probe), no threads (none exist on
  `wasm32-wasi`), no `Marshal`, no matrix of Ruby versions.
- **`wasmi` was not compared against Wasmtime by building both.** The Wasmtime
  row of the runtime table is a licence/feature/WASI assessment plus the
  Android-integration risk above, not a measurement. The only JIT-class data
  point here is Node's V8 (`../wasm-state`), which is not Wasmtime.
