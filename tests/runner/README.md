# The script runner dump

The engine's script runner is `crates/susanoo-ruby/src/runner.rs` (it was
`runtime/mkxp-z/binding/ruby-bootstrap.cpp`'s `runRMXPScripts`, `runCustomScript`,
`runPostloadScripts` and `showExc`): decode `Scripts.rxdata`, run the sections,
the Reset loop, the preload/postload/custom scripts, the section names and the
backtrace. `baseline/` is the dump the C++ runner produced, taken while it was
still C++; the Rust runner reproduces it and every diff must stay empty.

    nix develop .#default --option builders '' -c tests/runner/check.sh
    nix develop .#default --option builders '' -c tests/runner/run.sh order /tmp/order.txt

`check.sh` exits non-zero on a changed dump *and* on every failed run (missing
`run_engine` example, fixture that does not build, crashed or early-exiting
engine, timeout, unreached sentinel) - a run that produced no dump never counts as a pass. Pass
`--update` to accept new dumps as baselines, and say why in the commit message.

## Layout

| file | what it is |
|---|---|
| `run.sh` | one case: builds the fixture game, runs the `run_engine` example headless, filters the log into the dump |
| `check.sh` | every case, `diff -u` against `baseline/<case>.txt` |
| `make.rb` | builds `Data/Scripts.rxdata` (and the `mkxp.json`/files a case asks for) |
| `cases/*.rb` | one case each, a `CASE` hash and the `# sentinel:` line (and `# expect-hang:` where a run must end in a box) |
| `baseline/*.txt` | the dumps the C++ runner produces (the two `bitmap*` cases were taken after the Bitmap wave, `docs/cpp-free.md`: they pin the engine's Bitmap behaviour, not the runner's) |

A case file sets `CASE`:

```ruby
CASE = {
  "sections" => [[id, name, source], ...],  # -> [id, name, deflate(source)]
  "entries"  => [[...], ...],               # extra rxdata entries, verbatim
  "files"    => {"path/in/game" => body},   # preload/custom scripts
  "mkxp"     => %({ "preloadScript": [...] })  # the game's own mkxp.json
}
```

`# sentinel: <line>` is the last marker the dump must contain; `# expect-hang:
yes` says the run is expected to end in a dialog that never answers (the C++
host's `EventThread::showMessageBox` did). No case declares it now: the box
belongs to the host application and never blocks the engine (see below), so a
case that raises must exit with status 0.

## What the dump is

Only what a script and the runner's own output can be made to say, one fact per
line: `RUNNER: <label> <value>` lines written by the fixture with
`System.puts`, the runner's `Debug()` backtrace line when a section raises, and
the beginning of the message box's text. Trailing whitespace is stripped (every
engine line ends in one - `Debug() <<` appends a space), lines with object
addresses or timings are not recorded.

Every case pins plain facts, not a full snapshot: a label changes only when the
runner's behaviour does.

## Facts the C++ runner established (and the report it was planned from did not)

* **`self` is `nil` inside a section** (`topSelf = Qnil` for RGSS1) and a
  `def` there still lands on `Object`, so a method from one section is visible in
  the next (`order`).
* **`__FILE__` is `"%03ld:%s" % [index_in_array, name]`**, the array index, not
  the section's own id, and `useScriptNames` (default true) decides it;
  `Section%03ld` when off (`order`, `names`, `names_off`).
* **`$RGSS_SCRIPTS` is the array `Marshal.load` returned**, set before the
  decoding loop, and the runner writes the decoded source into element `[3]` of
  each entry, leaving `[0]`, `[1]`, `[2]` and any tail element alone (`surface`).
* **Every string loaded from `Scripts.rxdata` is UTF-8**, not only `[3]`: the
  engine's own `Marshal.load` associates ASCII-8BIT strings with UTF-8 while
  loading (`force_utf8`, `crates/susanoo-ruby/src/filesystem.rs`). The fixture
  writes the names and the deflated sources as binary, so `surface.encodings`
  proves the override ran.
* **The Reset loop repeats while `$!` is that Reset**, not only once: a pass
  that raises nothing does not clear `$!`, so the whole list runs again and again
  until a `SystemExit` or another exception. `reset` therefore ends with `exit`,
  and records `$!` inside a later pass. Only the exact class `Reset` is caught
  (`rb_obj_class(exc) != exc[Reset]`); RGSS1 has `Reset < Exception` and no
  `RGSSReset`.
* **`processReset` reaches the host**: after a reset `Graphics.brightness` is
  255 and `frame_rate` 40 again, while the value a section wrote before is gone.
  `$RGSS_SCRIPTS` is the same object across the reset: the sources are decoded
  once.
* **Preloads run after every section is decoded, before section 0**, as a plain
  eval of the configured path, in the order `mkxp.json` lists them; they see
  `$RGSS_SCRIPTS` fully filled in and no section's methods (`preload`).
* **`customScript` replaces the runner**: no section, no preload, no
  `$RGSS_SCRIPTS`. RGSS1 has no `rgss_main` (it is RGSS3's), so a postload script
  has no caller there at all - `custom` records `defined?(rgss_main)` as `nil` and
  neither `custom.preload` nor `custom.postload` ever appears.
* **A raising section is a message box, and the box does not block**: `showExc`
  prints the backtrace line with `Debug()` and then asks for a message box. The
  engine has no dialog of its own any more: the host application shows it (on
  the phone, from `nativeTakeError`), and a headless host run logs its text once
  and ends the run cleanly. The box text is cut at 31 bytes
  (`MkxpzEvent::text` is `char[32]`), so only `Script '<name>' line <n>` is
  observable - that is an engine limitation, not a harness one, and it is
  recorded as it is. (The C++ host blocked on `msgBoxDone` and its desktop stub
  logged the text a second time; the baselines lost that duplicate line when the
  engine-only tree removed both.)
* **The box shows the section's name, not its `__FILE__`**: `showExc` looks the
  parsed file up in `btData.scriptNames`, keyed with the same `snprintf`'d fname,
  so a name with a colon in it (`解析: Broken`) still maps (`names_error`,
  `names_off_error` - the latter shows the name although the fname was
  `Section003`).

## The display classes' own referees

`sprites.rb`, `windows.rb` and `tilemap.rb` are not about the runner: they are
the waves that move a `Sprite`, a `Plane`, a `Window` or an RGSS1 `Tilemap`'s own
state and frame into Rust (`docs/cpp-free.md`, "What is left", step 2).
`dispose.rb` is the same wave's lifetime half: it draws nothing and records
`disposed?`, what a `Viewport#dispose` cascades to the elements it holds, a
child that left or changed its viewport, and — after a `Reset` — that
`Graphics.reset` disposes every live element (the host's registry). They draw
with `Graphics.snap_to_bitmap` and record the pixels, so a change in the picture
is a change in behaviour. `windows.rb` and `tilemap.rb` are RGSS1 only: the
fixture `run.sh` builds is an XP game (the VX dump does not finish on the headless
desktop yet). Their baselines were taken with the C++ facade still gathering the
frame, before the class moved; the RGSS3 window and tilemap are pinned by the
crates' unit tests instead.

## Deliberately not covered

The two `bitmap*` cases are not about the runner: they are the Bitmap port's own
referee (`docs/rust-engine.md`, *`Bitmap` — done*), so a change in the object —
its pixels, its text, its `Font`, its animation, its hires twin, its disposal —
shows up as a diff here. Their baselines were taken with the ported object, so
they are behaviour reference, not a before/after of the C++ (the Ruby surface
dump is the before/after for that).

Not because they are uninteresting, but because the C++ runner makes them
undefined behaviour or another module's business:

* an entry in `Scripts.rxdata` that is not an array - the decode loop skips it,
  the run loop then calls `rb_ary_entry(script, 3)` on it and dereferences
  `RSTRING_PTR(nil)`;
* a section name that is not a String (`[1] = nil`) - `RSTRING_PTR` on it;
* a frozen `$RGSS_SCRIPTS` or a frozen entry - `rb_ary_store` would raise
  through a C++ frame;
* RGSS2/RGSS3 (`{0000}` names, `.rvdata`/`.rvdata2`) - the runner is shared, but
  a VX dump does not finish on the headless desktop yet
  (`tests/rbsurface/README.md`);
* the F12 path (`rqResetFinish`, `Graphics.reset()` inside `update()`) and
  `rqTerm` in the middle of a section - `reset` covers a `Reset` raised by a
  script only;
* a section name over 511 bytes (`snprintf` truncates) and a source with a NUL
  (`rb_utf8_str_new_cstr` cuts it);
* preload/custom paths inside an RGSSAD archive or an RTP - that is the file
  system's test, not the runner's.

## Safety

`run.sh` builds its fixture inside its own `mktemp -d` and removes only that,
on every exit path; the fixture game, the engine's data directory
(`XDG_DATA_HOME`) and the raw log all live there, and the process is killed on
the way out. There is no option to point it at an existing game folder, and
nothing else in the tree is written.

The engine runs headless — no display server at all — with
`SUSANOO_RENDER=shadow`, so the renderer's device is what a `Bitmap`'s pixels
need; the Vulkan loader finds the host's driver through `LD_LIBRARY_PATH`, as
`rs-test-gpu` does.

The example binary is `target/debug/examples/run_engine`; build it with

    cargo build -p susanoo-app --example run_engine

`RUNNER_TIMEOUT` overrides the per-run limit (30 s, 10 s when a case declares
`# expect-hang:`), `RUNNER_KEEP_RAW=1` keeps the unfiltered log next to the dump
as `<dump>.raw`.

## The WASI guest host (`RUNNER_HOST=wasm`, default)

`run.sh` boots the fixture through the shared WASI guest (`run_guest`'s `run`
form: `Artifact`, `EngineConfig`, `Session`) and needs the guest bundle first:
`crates/susanoo-guest/build-artifacts.sh x86_64-unknown-linux-gnu`.
`RUNNER_HOST=native` keeps the native engine as the reference.

`check.sh` passes 16 of 16 on both hosts:

    nix develop .#default --option builders '' -c tests/runner/check.sh
    RUNNER_HOST=native nix develop .#default --option builders '' -c tests/runner/check.sh

Each host's dump is kept raw: `run.sh` writes the same lines it always did, and
`RUNNER_REPORT=<file>` makes `check.sh` (wasm) append the raw difference to a
file, so the normalised verdict and the raw facts can be read side by side.

### What differs on the guest, and why it is normalised

Only at the comparison (`guest_normalize` in `check.sh`, wasm host only). Each
rule names what it removes; the runner's own lines are still compared.

| difference | cause (proof) | rule |
|---|---|---|
| `from (eval at eval:12):1:in 'Kernel#eval'` and `…'Susanoo::Guest.__run_scripts'` below a raising section | the guest runs sections from a Fiber started by `TOPLEVEL_BINDING.eval` and reaches them through the stepper's method (`crates/susanoo-app/src/guest.rs`, `STEPPER`). Native calls the section from C with no such frames: its `showExc` backtrace is `[section, eval]`, the guest's is `[section, eval, __run_scripts, fiber eval]` (probe: `probe.bt`, `tests/runner/frames-probe.rb` experiment) | dropped |
| `caller(0).first` is the stepper's eval frame; native has no frames above the section (`caller(0) == []`) | the same | `nil` |
| section label `block in <main>` | a section evaluated from a block is labelled so: the **same Ruby 3.1 binary** prints `block in <main>` when `eval` is called from Ruby code, and `<main>` when called from C (`tests/runner/frames-probe.rb`) | `<main>` |
| `'name'` quoting and `Kernel#eval` owner | Ruby 3.4 quotes `'name'` and prints `Owner#name`; 3.1 prints `` `name' ``. Probed on both binaries (`tests/rbsurface/contract/ruby34.rb`) | `` `name' ``, owner dropped |
| box text `Script '…' line N: …` | the native event keeps 32 bytes (`MkxpzEvent::text`), so only 31 bytes of the message reach the log; the WASI host logs the whole text | cut to 31 bytes |

The backtrace line itself (`name:line:in 'label': message (Class)`) is captured
with either quote style: before 42e157f the filter only took the backtick form,
and the diagnostic of a raising section was dropped from the guest's dump.

### Scripts that raise

A section that raises ends the native run with status 0 after the box (the box
never blocks). The WASI guest hands the exception to its stepping host
(`Game::step` returns `Error: guest step: the script runner: <message>`), which
owns the UI and the exit status. That is the guest's contract, not a lost
diagnostic: a case declares `# wasm-error: <message>`, and on wasm `run.sh`
requires exit status 1 and that exact line, then compares the dump as usual.
`names_error` and `names_off_error` are the two cases.

### Writes

A guest's game folder is read-only (`/game`); the writable mount is `/data`
(`System.data_directory`). `bitmap` writes its screenshot under
`System.data_directory` and reads the size back from the PNG header: a `Bitmap`
loads names through the game's file system only, so a file in the save root
cannot be loaded back (the sandbox is not widened for this). `bitmap_hires`
ships its two images in the game folder (`files` in the case, written by
`make.rb` on the host) and writes its `to_file` probe under the save root.

